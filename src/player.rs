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

/// Decode one small preview through the read-only range bridge. No output file
/// or original cache is created.
pub fn thumbnail(c: &Config, dav: &Dav, m: &Media, cancel: &Arc<AtomicBool>) -> Result<Vec<u8>> {
    crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)?;
    dav.verify(m, cancel)?;
    let bridge = Bridge::start(dav, m, cancel.clone())?;
    let formats = if m.is_still() {
        "image2,jpeg_pipe,png_pipe,webp_pipe,heif,heic,tiff_pipe"
    } else {
        pipeline::STREAM_FORMATS
    };
    let args: Vec<String> = [
        "-nostdin", "-v", "info", "-xerror", "-protocol_whitelist", "http,tcp",
        "-format_whitelist", formats, "-i", &bridge.url, "-map", "0:v:0",
        "-an", "-sn", "-dn", "-vf",
        "scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2,setsar=1,format=rgb24,showinfo=checksum=0",
        "-frames:v", "1", "-threads", "1", "-f", "rawvideo", "pipe:1",
    ].into_iter().map(str::to_owned).collect();
    let mut pixels = None;
    MediaSandbox {
        bridge_port: Some(bridge.port),
        ..Default::default()
    }
    .stream_frames(
        &c.ffmpeg,
        &args,
        160 * 90 * 3,
        false,
        cancel,
        Duration::from_secs(45),
        |_, _, frame| {
            ensure!(pixels.is_none(), "Unexpected additional thumbnail");
            pixels = Some(frame);
            Ok(())
        },
        || {
            bridge.check()?;
            crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)
        },
    )?;
    bridge.finish()?;
    dav.verify(m, cancel)?;
    pixels.context("No thumbnail frame decoded")
}

pub fn resolve_ffplay(c: &Config) -> Result<std::path::PathBuf> {
    let player = Path::new(&c.ffmpeg).with_file_name("ffplay");
    safety::resolve_executable(player.to_str().context("Invalid FFplay path")?)
        .or_else(|_| safety::resolve_executable("ffplay"))
        .context("FFplay is required for video playback")
}

/// LaunchServices uses the actual filename extension to choose an app.
fn playback_filename(m: &Media) -> Result<&str> {
    let name = Path::new(&m.relative)
        .file_name()
        .and_then(|name| name.to_str())
        .context("Original filename is unavailable")?;
    ensure!(
        Path::new(name).extension().is_some(),
        "Original file has no media extension"
    );
    Ok(name)
}

fn playback_cache_root() -> Result<std::path::PathBuf> {
    let home = std::env::var_os("HOME").context("Home folder unavailable")?;
    let caches = safety::existing_root(&Path::new(&home).join("Library/Caches"))?;
    safety::dir(&caches, Path::new("Media Label/playback"))
}

/// Launch an ordinary file with its original extension. Explicit playback can
/// use a separate local cache if the processing destination is unavailable.
pub fn open_default(
    c: &Config,
    root: Option<&Path>,
    m: &Media,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
) -> Result<()> {
    let filename = playback_filename(m)?;
    let cached = root
        .map(|root| webdav::existing_cached_input(root, m, cancel))
        .transpose()?
        .flatten();
    let path = if cached.is_none() && !c.mounted_source.is_empty() {
        let dav = Dav::connect(c, cancel)?;
        prepare_local(c, root, &dav, m, cancel, &mut progress)?
    } else {
        let root = playback_cache_root()?;
        let mut local = c.clone();
        local.output = root.to_string_lossy().into_owned();
        local.output_identity = None;
        local.output_require_smb = false;
        let _lock = safety::lock_configured_root(&root, &local)?;
        webdav::playback_cached_input(
            &local,
            &root,
            m,
            filename,
            cached.as_ref(),
            cancel,
            &mut progress,
        )?
    };
    safety::check_cancel(cancel)?;
    let output = std::process::Command::new("/usr/bin/open")
        .arg(&path)
        .output()
        .context("Open in default media player")?;
    ensure!(
        output.status.success(),
        "Default media player launch failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// Resolve a verified local file for native playback. Remote files are cached
/// only after the user requests playback.
pub fn prepare_local(
    c: &Config,
    root: Option<&Path>,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
    progress: impl FnMut(f32),
) -> Result<std::path::PathBuf> {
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
    Ok(path)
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

pub(crate) fn seek_seconds(meta: &serde_json::Value, ms: u64, video_relative: bool) -> Result<f64> {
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
    fn default_playback_preserves_extension_and_reuses_verified_copy() {
        let directory = std::env::temp_dir().join(safety::id());
        std::fs::create_dir(&directory).unwrap();
        let root = directory.canonicalize().unwrap();
        let source = root.join("source.video");
        safety::write_new(&source, b"fixture media").unwrap();
        let cancel = AtomicBool::new(false);
        let url = "https://example.invalid/originals/clip.MOV";
        let etag = "\"fixture\"".to_owned();
        let bytes = Some(13);
        let modified = String::new();
        let revision = safety::hash_bytes(
            serde_json::to_string(&(&etag, &modified, bytes, String::new()))
                .unwrap()
                .as_bytes(),
        );
        let media = Media {
            kind: webdav::MediaKind::Video,
            url: url.into(),
            relative: "clip.MOV".into(),
            etag,
            modified,
            bytes,
            key: safety::hash_bytes(url.as_bytes()),
            revision,
            reliable: true,
        };
        let config = Config {
            min_free_gib: 0,
            ..Config::default()
        };
        let existing = (
            source.clone(),
            safety::hash_artifact(&source, &cancel).unwrap(),
        );
        let filename = playback_filename(&media).unwrap();
        let path = webdav::playback_cached_input(
            &config,
            &root,
            &media,
            filename,
            Some(&existing),
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(path.extension().unwrap(), "MOV");
        assert_eq!(std::fs::read(&path).unwrap(), b"fixture media");
        assert_eq!(
            webdav::playback_cached_input(&config, &root, &media, filename, None, &cancel, |_| {})
                .unwrap(),
            path
        );
        assert_eq!(std::fs::read(&source).unwrap(), b"fixture media");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn seek_uses_video_origin_and_checks_range() {
        let meta = serde_json::json!({"format":{"start_time":"1.0","duration":"10.0"},"streams":[{"codec_type":"video","start_time":"2.5"}]});
        assert_eq!(seek_seconds(&meta, 1000, true).unwrap(), 2.5);
        assert_eq!(seek_seconds(&meta, 1000, false).unwrap(), 1.0);
        assert!(seek_seconds(&meta, 10000, true).is_err());
    }
}
