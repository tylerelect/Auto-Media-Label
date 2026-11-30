use crate::{
    config::Config,
    pipeline::{self, Saved, Stage},
    process::MediaSandbox,
    safety,
    webdav::{self, Dav, Media},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Detection {
    label: String,
    score: f32,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Observations {
    objects: Vec<Detection>,
    text: Vec<Detection>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Report {
    frames: Vec<Observations>,
    classifier_available: bool,
    ocr_available: bool,
    os_version: String,
    classifier_revision: u32,
    ocr_revision: u32,
}

fn validate(report: &Report, expected_frames: usize) -> Result<()> {
    ensure!(
        report.frames.len() == expected_frames && (1..=6).contains(&expected_frames),
        "Vision returned an invalid frame count"
    );
    ensure!(
        report.classifier_revision > 0
            && report.ocr_revision > 0
            && !report.os_version.is_empty()
            && report.os_version.len() <= 256,
        "Vision returned invalid engine information"
    );
    for frame in &report.frames {
        ensure!(
            frame.objects.len() <= 12
                && frame.text.len() <= 32
                && frame
                    .objects
                    .iter()
                    .chain(&frame.text)
                    .all(|d| !d.label.trim().is_empty()
                        && d.label.len() <= 2048
                        && (0. ..=1.).contains(&d.score)),
            "Vision returned invalid observations"
        );
    }
    Ok(())
}

pub fn analyze(
    c: &Config,
    root: &Path,
    dav: &Dav,
    media: &Media,
    cancel: &AtomicBool,
    force: bool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Saved> {
    ensure!(!c.direct_stream, "Vision needs a verified mount or retained download. Change the source mode before running vision.");
    safety::free(root, c.min_free_gib, 0)?;
    dav.verify(media)?;
    let helper_hash = safety::executable_hash(&c.native_helper, cancel)?;
    let input = if c.mounted_source.is_empty() {
        webdav::cached_input(c, root, dav, media, cancel, |n| {
            progress(n * 0.25, "Downloading video")
        })?
    } else {
        webdav::mounted(c, media)?
    };
    let source_hash = safety::hash_file(&input, cancel)?;
    if !c.mounted_source.is_empty() {
        let (_, expected) =
            dav.original_hashes(media, cancel, |n| progress(n * 0.25, "Verifying mount"))?;
        ensure!(
            source_hash == expected,
            "Mounted original differs from the WebDAV original"
        );
    }
    let runtime = MediaSandbox::default().short("/usr/bin/sw_vers", &["-buildVersion"], cancel)?;
    let ffmpeg_hash = safety::executable_hash(&c.ffmpeg, cancel)?;
    let fingerprint = safety::hash_bytes(&serde_json::to_vec(&(
        "apple-vision-six-frames-v2",
        &ffmpeg_hash,
        &helper_hash,
        &source_hash,
        runtime.stdout.trim(),
    ))?);
    if !force {
        if let Some(saved) =
            pipeline::latest(root, media, Stage::Vision, None, Some(&fingerprint), cancel)?
        {
            return Ok(saved);
        }
    }
    let run = safety::new_run(root, Stage::Vision.folder(), &media.key)?;
    let input_path = input.to_str().context("Video path is not UTF-8")?;
    let metadata = pipeline::probe(c, &input, cancel)?;
    let stream = metadata["streams"]
        .as_array()
        .and_then(|streams| streams.iter().find(|v| v["codec_type"] == "video"))
        .context("No video stream to analyze")?;
    let duration = stream["duration"]
        .as_str()
        .or_else(|| metadata["format"]["duration"].as_str())
        .and_then(|n| n.parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n > 0. && *n <= 31_536_000.)
        .context("Cannot determine the video duration for sampling")?;
    let mut arguments = vec!["vision".to_string()];
    let mut frames = Vec::new();
    let mut names = vec!["vision.json".to_owned(), "vision.stdout".to_owned()];
    for (index, fraction) in [0.05, 0.23, 0.41, 0.59, 0.77, 0.95].into_iter().enumerate() {
        progress(0.30 + index as f32 * 0.08, "Extracting sample frames");
        let requested = duration * fraction;
        let name = format!("frame-{}.png", index + 1);
        let path = run.join(&name);
        let frame_path = path.to_str().context("Frame path is not UTF-8")?;
        let seek = format!("{requested:.6}");
        let args = [
            "-nostdin",
            "-n",
            "-v",
            "info",
            "-xerror",
            "-ss",
            &seek,
            "-copyts",
            "-start_at_zero",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
            input_path,
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale='min(iw,1920)':'min(ih,1920)':force_original_aspect_ratio=decrease,showinfo",
            "-frames:v",
            "1",
            "-c:v",
            "png",
            "-f",
            "image2",
            "-update",
            "1",
            frame_path,
        ];
        let out = MediaSandbox {
            outputs: &[&path],
            ..Default::default()
        }
        .run(
            &c.ffmpeg,
            &args.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            cancel,
            Duration::from_secs(45),
        )?;
        let pts = out
            .stderr
            .lines()
            .filter(|line| line.contains("Parsed_showinfo"))
            .find_map(|line| {
                line.split_once("pts_time:")?
                    .1
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            });
        let Some(actual) = pts else {
            ensure!(!path.exists(), "FFmpeg wrote a frame without a timestamp");
            continue;
        };
        ensure!(
            actual.is_finite() && actual >= 0. && actual <= duration,
            "Invalid decoded frame timestamp"
        );
        let timestamp_ms = (actual * 1000.).round() as u64;
        let frame = safety::open_artifact(&path).context("FFmpeg did not write a usable frame")?;
        ensure!(frame.metadata()?.len() > 0, "Empty sampled frame");
        if frames.iter().any(|(_, ms, _)| *ms == timestamp_ms) {
            continue;
        }
        frames.push((
            (requested * 1000.).round() as u64,
            timestamp_ms,
            name.clone(),
        ));
        names.push(name);
        arguments.push(frame_path.to_owned());
    }
    ensure!(!frames.is_empty(), "No video frames could be sampled");
    progress(0.8, "Analyzing sample frames with Apple Vision");
    let output = MediaSandbox::default().run(
        &c.native_helper,
        &arguments,
        cancel,
        Duration::from_secs(180),
    )?;
    safety::write_new(&run.join("vision.stdout"), output.stdout.as_bytes())?;
    let report: Report =
        serde_json::from_str(&output.stdout).context("Invalid Apple Vision response")?;
    validate(&report, frames.len())?;
    ensure!(
        report.classifier_available || report.ocr_available,
        "Apple Vision classifier and OCR are unavailable under the media sandbox"
    );
    let count = report.frames.len();
    let observations: Vec<_> = frames
        .iter()
        .zip(report.frames)
        .map(|((requested, timestamp, file), results)| {
            serde_json::json!({"requested_ms":requested,"timestamp_ms":timestamp,"image":file,
            "objects":results.objects,"text":results.text})
        })
        .collect();
    ensure!(
        safety::hash_file(&input, cancel)? == source_hash,
        "Video changed during vision analysis"
    );
    ensure!(
        safety::executable_hash(&c.ffmpeg, cancel)? == ffmpeg_hash,
        "FFmpeg changed during frame extraction"
    );
    ensure!(
        safety::executable_hash(&c.native_helper, cancel)? == helper_hash,
        "Native helper changed during vision analysis"
    );
    dav.verify(media)?;
    safety::check_cancel(cancel)?;
    safety::json_new(
        &run.join("vision.json"),
        &serde_json::json!({
            "schema_version": 1, "engine": "Apple Vision", "source_sha256": source_hash,
            "helper_sha256": helper_hash, "os_build": runtime.stdout.trim(), "duration_ms":(duration * 1000.).round() as u64, "os_version":report.os_version,
        "classifier_available":report.classifier_available,"ocr_available":report.ocr_available,
        "classifier_revision":report.classifier_revision,"ocr_revision":report.ocr_revision, "frames":observations,
            "sf_status": null, "review_required": true
        }),
    )?;
    pipeline::commit(
        root,
        run,
        media,
        Stage::Vision,
        fingerprint,
        String::new(),
        duration,
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
        serde_json::json!({"frames_examined": count, "classifier_available":report.classifier_available,"ocr_available":report.ocr_available}),
        cancel,
    )
}
