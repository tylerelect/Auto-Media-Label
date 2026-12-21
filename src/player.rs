//! Explicit, read-only playback through the verified source and range bridge.
use crate::{
    config::Config,
    pipeline,
    process::MediaSandbox,
    safety,
    stream::Bridge,
    webdav::{self, Dav, Media},
};
use anyhow::{ensure, Context, Result};
use std::{
    path::Path,
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

pub fn resolve_ffplay(c: &Config) -> Result<std::path::PathBuf> {
    let player = Path::new(&c.ffmpeg).with_file_name("ffplay");
    safety::resolve_executable(player.to_str().context("Invalid FFplay path")?)
        .or_else(|_| safety::resolve_executable("ffplay"))
        .context("FFplay is required for video playback")
}

/// Launch the user's default app. An uncached remote source is downloaded only
/// after this explicit action, using the same protected cache as processing.
pub fn open_default(
    c: &Config,
    root: Option<&Path>,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
    progress: impl FnMut(f32),
) -> Result<()> {
    dav.verify(m, cancel)?;
    let cached = root
        .map(|root| webdav::existing_cached_input(root, m, cancel))
        .transpose()?
        .flatten();
    let path = if let Some((path, _)) = cached {
        path
    } else if !c.mounted_source.is_empty() {
        let original = webdav::mounted(c, m)?;
        let hash = safety::hash_file(&original, cancel)?;
        let (_, remote_hash) = dav.original_hashes(m, cancel, progress)?;
        ensure!(
            hash == remote_hash,
            "Mounted original differs from WebDAV original"
        );
        original
    } else {
        let root =
            root.context("Choose a verified output folder to cache remote media for playback")?;
        let _lock = safety::lock_configured_root(root, c)?;
        webdav::cached_input(c, root, dav, m, cancel, progress)?.0
    };
    dav.verify(m, cancel)?;
    safety::check_cancel(cancel)?;
    ensure!(path.is_absolute(), "Playback path must be absolute");
    // This function runs in the playback worker, never the egui thread.
    let status = std::process::Command::new("/usr/bin/open")
        .arg(&path)
        .status()
        .context("Open in default media player")?;
    ensure!(
        status.success(),
        "Default media player launch failed: {status}"
    );
    Ok(())
}

pub fn play(
    c: &Config,
    root: Option<&Path>,
    dav: &Dav,
    m: &Media,
    at: Option<(u64, bool)>,
    preview: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<()> {
    ensure!(!m.is_still(), "Video playback requires a video");
    dav.verify(m, cancel)?;
    let player = resolve_ffplay(c)?;
    let cached = root
        .map(|root| webdav::existing_cached_input(root, m, cancel))
        .transpose()?
        .flatten();
    let mounted = if cached.is_none() && !c.mounted_source.is_empty() && !preview {
        let original = webdav::mounted(c, m)?;
        let hash = safety::hash_file(&original, cancel)?;
        let (_, remote_hash) = dav.original_hashes(m, cancel, |_| {})?;
        ensure!(
            hash == remote_hash,
            "Mounted original differs from WebDAV original"
        );
        Some((original, hash))
    } else {
        None
    };
    let local = cached
        .as_ref()
        .map(|(path, _)| path.as_path())
        .or(mounted.as_ref().map(|(path, _)| path.as_path()));
    let bridge = if local.is_none() {
        Some(Bridge::start(dav, m, cancel.clone())?)
    } else {
        None
    };
    let input = match local {
        Some(path) => path.to_str().context("Non-UTF8 video path")?,
        None => bridge.as_ref().unwrap().url.as_str(),
    };
    let port = bridge.as_ref().map(|b| b.port);
    let mut args = vec![
        "-autoexit".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "error".into(),
        "-window_title".into(),
        "Media Label".into(),
        "-protocol_whitelist".into(),
        if port.is_some() {
            "http,tcp".into()
        } else {
            "file,pipe".into()
        },
        "-format_whitelist".into(),
        pipeline::STREAM_FORMATS.into(),
    ];
    if let Some((ms, video_relative)) = at {
        let meta = pipeline::probe_input(c, input, port, cancel)?;
        let seconds = seek_seconds(&meta, ms, video_relative)?;
        args.extend(["-ss".into(), format!("{seconds:.3}")]);
    }
    if preview {
        args.extend(["-t".into(), "10".into()]);
    }
    args.extend(["-i".into(), input.into()]);
    let sandbox = MediaSandbox {
        bridge_port: port,
        ..Default::default()
    };
    let output = sandbox.run_guarded(
        player.to_str().context("Non-UTF8 player path")?,
        &args,
        cancel,
        Duration::from_secs(86400),
        |_| {},
        || {
            if let Some(bridge) = &bridge {
                bridge.check()?;
            }
            Ok(())
        },
    )?;
    if let Some(bridge) = bridge {
        bridge.finish()?;
    }
    ensure!(
        output.stderr.trim().is_empty(),
        "Playback: {}",
        output.stderr
    );
    if let Some((path, hash)) = &cached {
        ensure!(
            safety::hash_artifact(path, cancel)? == *hash,
            "Cached original changed during playback"
        );
    }
    if let Some((path, hash)) = &mounted {
        ensure!(
            safety::hash_file(path, cancel)? == *hash,
            "Mounted original changed during playback"
        );
    }
    dav.verify(m, cancel)?;
    Ok(())
}

fn seek_seconds(meta: &serde_json::Value, ms: u64, video_relative: bool) -> Result<f64> {
    let number = |v: &serde_json::Value| {
        v.as_f64()
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|n| n.is_finite())
    };
    let mut seconds = ms as f64 / 1000.;
    if video_relative {
        let video = meta["streams"]
            .as_array()
            .and_then(|s| s.iter().find(|v| v["codec_type"] == "video"))
            .context("Video stream missing")?;
        seconds += number(&video["start_time"]).context("Video origin unavailable")?
            - number(&meta["format"]["start_time"]).context("Container origin unavailable")?;
    }
    let duration = number(&meta["format"]["duration"]).context("Playback duration unavailable")?;
    ensure!(
        (0. ..duration).contains(&seconds),
        "Evidence timestamp outside the media timeline"
    );
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seek_uses_video_origin_and_checks_range() {
        let meta = serde_json::json!({"format":{"start_time":"1.0","duration":"10.0"},"streams":[{"codec_type":"video","start_time":"2.5"}]});
        assert_eq!(seek_seconds(&meta, 1000, true).unwrap(), 2.5);
        assert_eq!(seek_seconds(&meta, 1000, false).unwrap(), 1.0);
        assert!(seek_seconds(&meta, 10000, true).is_err());
    }
}
