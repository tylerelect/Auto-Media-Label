//! Selected-frame evidence extraction, native Vision and optional local VLM analysis. Independent from full-video OCR; never expands Qwen to every second.

use crate::{
    config::Config,
    pipeline::{self, Saved, Stage},
    process::MediaSandbox,
    safety, vlm,
    webdav::{self, Dav, Media},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
    time::Instant,
};

pub fn is_screenshot_dimensions(width: u32, height: u32) -> bool {
    matches!((width, height), (1206, 2622) | (2622, 1206))
}

/// Strong dimensional or explicit capture metadata evidence. Camera metadata
/// is contradictory, so abstain rather than tag a camera photo as a screenshot.
pub fn detect_screenshot(metadata: &webdav::StillMetadata) -> Option<String> {
    if metadata.camera_metadata {
        return None;
    }
    if is_screenshot_dimensions(metadata.width, metadata.height) {
        Some(format!(
            "Exact screenshot dimensions: {} × {} pixels",
            metadata.width, metadata.height
        ))
    } else if metadata.screenshot_metadata {
        Some("Explicit screenshot metadata".into())
    } else {
        None
    }
}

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

pub(crate) struct VisionProfile {
    pub helper_hash: String,
    pub ffmpeg_hash: String,
    pub probe_hash: String,
    pub os_build: String,
    pub reduced: bool,
    pub local_model: Result<Option<vlm::LocalModel>>,
}
impl VisionProfile {
    pub fn read(c: &Config, cancel: &AtomicBool) -> Result<Self> {
        let helper_hash = safety::executable_hash(&c.native_helper, cancel)?;
        let ffmpeg_hash = safety::executable_hash(&c.ffmpeg, cancel)?;
        let probe_hash = safety::executable_hash(&c.ffprobe, cancel)?;
        let os_build = MediaSandbox::default()
            .short("/usr/bin/sw_vers", &["-buildVersion"], cancel)?
            .stdout;
        let reduced =
            c.vision_model.configured() && !vlm::memory_available(cancel).unwrap_or(false);
        let local_model = (c.vision_model.configured() && !reduced)
            .then(|| vlm::LocalModel::read(&c.vision_model, cancel))
            .transpose();
        safety::check_cancel(cancel)?;
        Ok(Self {
            helper_hash,
            ffmpeg_hash,
            probe_hash,
            os_build,
            reduced,
            local_model,
        })
    }
    pub fn fingerprint(
        &self,
        c: &Config,
        media: &Media,
        source_hash: &Option<String>,
        transcript_id: Option<&str>,
    ) -> Result<String> {
        Ok(safety::hash_bytes(&serde_json::to_vec(&(
            "apple-vision-six-frames-v12",
            &self.ffmpeg_hash,
            &self.probe_hash,
            &self.helper_hash,
            source_hash,
            &media.revision,
            &c.sf_source_folder,
            &c.non_sf_source_folder,
            c.vision_model.contact_sheet,
            transcript_id,
            self.reduced,
            self.local_model
                .as_ref()
                .ok()
                .and_then(|m| m.as_ref())
                .map(|m| &m.fingerprint),
            self.os_build.trim(),
        ))?))
    }
}

fn transcript_cues(transcript: &Saved) -> Result<Vec<crate::subtitles::Cue>> {
    const MAX_SRT_BYTES: u64 = 2 * 1024 * 1024;
    let mut text = Vec::new();
    safety::open_artifact(&transcript.path.join("transcript.srt"))?
        .take(MAX_SRT_BYTES + 1)
        .read_to_end(&mut text)?;
    ensure!(
        text.len() as u64 <= MAX_SRT_BYTES,
        "Transcript exceeds the 2 MiB vision limit. Speech review is incomplete."
    );
    crate::subtitles::cues(std::str::from_utf8(&text)?, transcript.artifact.duration)
}

fn cue_piece(text: &str) -> &str {
    let end = text.floor_char_boundary(320);
    if end == text.len() {
        return text;
    }
    let cut = text[..end]
        .rfind(char::is_whitespace)
        .filter(|&i| i > end / 2)
        .unwrap_or(end);
    &text[..cut]
}

fn transcript_excerpt(
    cues: &[crate::subtitles::Cue],
    timestamps: &[u64],
    confirmed_short_form: bool,
) -> (String, Option<String>) {
    let mut full = String::new();
    for cue in cues {
        // Split long cues without inventing more precise timestamps or losing the tail.
        for mut text in cue.text.lines() {
            while !text.is_empty() {
                let piece = cue_piece(text);
                full.push_str(&format!("[{}–{} ms] {piece}\n", cue.start, cue.end));
                text = &text[piece.len()..];
            }
        }
    }
    if full.len() <= 1080 && !confirmed_short_form {
        return (full, None);
    }
    (
        speech_near_frames(cues, timestamps),
        (!full.is_empty()).then_some(full),
    )
}

fn speech_near_frames(cues: &[crate::subtitles::Cue], timestamps: &[u64]) -> String {
    let mut excerpt = String::new();
    let mut used = Vec::new();
    for &at in timestamps {
        let after = cues.partition_point(|cue| cue.end < at);
        let candidates = [after.checked_sub(1), (after < cues.len()).then_some(after)];
        let distance = |i: usize| {
            let cue = &cues[i];
            cue.start.saturating_sub(at).max(at.saturating_sub(cue.end))
        };
        let Some(i) = candidates
            .into_iter()
            .flatten()
            .min_by_key(|&i| distance(i))
        else {
            continue;
        };
        if distance(i) > 15_000 || used.contains(&i) {
            continue;
        }
        used.push(i);
        let cue = &cues[i];
        let text = cue_piece(cue.text.lines().next().unwrap_or_default());
        excerpt.push_str(&format!("[{}–{} ms] {text}\n", cue.start, cue.end));
    }
    excerpt
}

/// Selected-frame pipeline: bounded samples, native Vision, optional Qwen review, immutable report.
pub fn analyze(
    c: &Config,
    root: &Path,
    dav: &Dav,
    media: &Media,
    cancel: &Arc<AtomicBool>,
    force: bool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Saved> {
    let started = Instant::now();
    safety::free(root, c.min_free_gib, 0)?;
    dav.verify(media, cancel)?;
    ensure!(
        !c.direct_stream
            || (c.mounted_source.is_empty()
                && media.reliable
                && media.bytes.is_some_and(|n| n > 0)),
        "Vision streaming requires a strong ETag, known size and no mounted source"
    );
    let (input, source_hash) = if c.direct_stream {
        (None, None)
    } else if c.mounted_source.is_empty() {
        let (path, hash) = webdav::cached_input(c, root, dav, media, cancel, |n| {
            progress(n * 0.25, "Downloading video")
        })?;
        (Some(path), Some(hash))
    } else {
        let path = webdav::mounted(c, media)?;
        ensure!(!path.starts_with(root), "Input overlaps output root");
        let hash = safety::hash_file(&path, cancel)?;
        (Some(path), Some(hash))
    };
    if !c.mounted_source.is_empty() {
        let (_, expected) =
            dav.original_hashes(media, cancel, |n| progress(n * 0.25, "Verifying mount"))?;
        ensure!(
            source_hash.as_ref() == Some(&expected),
            "Mounted original differs from the WebDAV original"
        );
    }
    progress(0.26, "Checking local Vision configuration");
    let profile = VisionProfile::read(c, cancel)?;
    let transcript = if c.vision_model.configured() {
        if let Some(audio) = pipeline::latest(root, media, Stage::Audio, None, None, cancel)? {
            pipeline::latest(
                root,
                media,
                Stage::Transcript,
                Some(&audio.artifact.id),
                None,
                cancel,
            )?
        } else {
            None
        }
    } else {
        None
    };
    let transcript_id = transcript.as_ref().map(|run| run.artifact.id.as_str());
    let fingerprint = profile.fingerprint(c, media, &source_hash, transcript_id)?;
    let VisionProfile {
        helper_hash,
        ffmpeg_hash,
        probe_hash,
        os_build,
        reduced,
        local_model,
    } = profile;
    if !force {
        if let Some(saved) =
            pipeline::reusable(root, media, Stage::Vision, None, &fingerprint, cancel)?
        {
            if local_model.is_ok()
                && !reduced
                && !matches!(
                    saved.artifact.detail["local_model_status"].as_str(),
                    Some("failed" | "deferred")
                )
            {
                return Ok(saved);
            }
        }
    }
    let decoding = Instant::now();
    let run = safety::new_media_run(root, Stage::Vision.folder(), media)?;
    let bridge = if c.direct_stream {
        Some(crate::stream::Bridge::start(dav, media, cancel.clone())?)
    } else {
        None
    };
    let input_path = match (&bridge, &input) {
        (Some(bridge), _) => bridge.url.as_str(),
        (_, Some(path)) => path.to_str().context("Video path is not UTF-8")?,
        _ => anyhow::bail!("Missing video input"),
    };
    let bridge_port = bridge.as_ref().map(|b| b.port);
    let metadata = pipeline::probe_input(c, input_path, bridge_port, cancel)?;
    if let Some(bridge) = &bridge {
        bridge.check()?;
    }
    let stream = metadata["streams"]
        .as_array()
        .and_then(|streams| {
            streams
                .iter()
                .find(|v| v["codec_type"] == "video" && v["disposition"]["attached_pic"] != 1)
        })
        .context("No video stream to analyze")?;
    let stream_index = stream["index"]
        .as_u64()
        .context("Video stream index missing")?;
    let mapping = format!("0:{stream_index}");
    let duration = stream["duration"]
        .as_str()
        .or_else(|| metadata["format"]["duration"].as_str())
        .and_then(|n| n.parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n > 0. && *n <= 31_536_000.)
        .context("Cannot determine the video duration for sampling")?;
    let mut arguments = vec!["vision".to_string()];
    let mut frames = Vec::new();
    let mut names = crate::inventory::VISION
        .iter()
        .map(|name| name.to_string())
        .collect::<Vec<_>>();
    let fractions: &[f64] = if reduced {
        &[0.05, 0.35, 0.65, 0.95]
    } else {
        &[0.05, 0.23, 0.41, 0.59, 0.77, 0.95]
    };
    for (index, fraction) in fractions.iter().enumerate() {
        crate::thermal::dispatch(&c.native_helper, &c.thermal_policy, cancel, false, || {
            progress(0.30, "Paused: thermal pressure or monitor unavailable")
        })?;
        safety::free(root, c.min_free_gib, 0)?;
        progress(0.30 + index as f32 * 0.08, "Extracting sample frames");
        let requested = duration * fraction;
        let name = format!("frame-{}.png", index + 1);
        let path = run.join(&name);
        let frame_path = path.to_str().context("Frame path is not UTF-8")?;
        let seek = format!("{requested:.6}");
        let mut args = vec![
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
            if bridge.is_some() {
                "http,tcp"
            } else {
                "file,pipe"
            },
        ];
        if bridge.is_some() {
            args.extend(["-format_whitelist", pipeline::STREAM_FORMATS]);
        }
        args.extend([
            "-i",
            input_path,
            "-map",
            &mapping,
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale='min(iw,1920)':'min(ih,1920)':force_original_aspect_ratio=decrease,showinfo=checksum=0",
            "-frames:v",
            "1",
            "-c:v",
            "png",
            "-f",
            "image2",
            "-update",
            "1",
            frame_path,
        ]);
        let out = MediaSandbox {
            outputs: &[&path],
            bridge_port,
        }
        .run_guarded(
            &c.ffmpeg,
            &args.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            cancel,
            Duration::from_secs(45),
            |_| {},
            || crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false),
        )?;
        if let Some(bridge) = &bridge {
            bridge.check()?;
        }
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
    if let Some(bridge) = bridge {
        bridge.finish()?;
    }
    ensure!(!frames.is_empty(), "No video frames could be sampled");
    let decode_ms = decoding.elapsed().as_millis();
    progress(0.8, "Analyzing sample frames with Apple Vision");
    crate::thermal::dispatch(&c.native_helper, &c.thermal_policy, cancel, false, || {
        progress(0.8, "Paused: thermal pressure or monitor unavailable")
    })?;
    safety::free(root, c.min_free_gib, 0)?;
    let native_started = Instant::now();
    let output = MediaSandbox::default().run_guarded(
        &c.native_helper,
        &arguments,
        cancel,
        Duration::from_secs(180),
        |_| {},
        || crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false),
    )?;
    safety::write_new(&run.join("vision.stdout"), output.stdout.as_bytes())?;
    let report: Report =
        serde_json::from_str(&output.stdout).context("Invalid Apple Vision response")?;
    validate(&report, frames.len())?;
    ensure!(
        report.classifier_available || report.ocr_available,
        "Apple Vision classifier and OCR are unavailable under the media sandbox"
    );
    let native_ms = native_started.elapsed().as_millis();
    let count = report.frames.len();
    let mut evidence = VisualEvidence::native(c, &media.relative, &frames, &report.frames);
    evidence.objects_assessed = report.classifier_available;
    let cues = transcript
        .as_ref()
        .map(transcript_cues)
        .transpose()
        .map(Option::unwrap_or_default);
    if let Ok(cues) = &cues {
        evidence.apply_mp4_caption_evidence(&media.relative, &frames, &report.frames, cues);
    }
    let native_evidence = evidence.clone();
    let mut local_status = if reduced { "deferred" } else { "disabled" };
    let mut local_detail = serde_json::Value::Null;
    match local_model {
        Ok(Some(model))
            if evidence.needs_review()
                || cues.as_ref().map_or(true, |speech| !speech.is_empty()) =>
        {
            progress(0.91, "Reviewing selected frames with the local model");
            let evaluation = (|| -> Result<vlm::Evaluation> {
                let cues = cues
                    .as_deref()
                    .map_err(|error| anyhow::anyhow!("{error:#}"))?;
                let indices = important_frames(&report.frames);
                let timestamps: Vec<_> = indices.iter().map(|&i| frames[i].1).collect();
                let images = prepare_images(c, &run, &run, &frames, &indices, cancel)?;
                let (near, across) =
                    transcript_excerpt(cues, &timestamps, evidence.sf_status == Some(true));
                let evaluation = vlm::evaluate(
                    &model,
                    &c.native_helper,
                    &c.thermal_policy,
                    vlm::Input {
                        images: &images,
                        timestamps: &timestamps,
                        contact_sheet: c.vision_model.contact_sheet,
                        transcript: Some(near.as_str()).filter(|text| !text.is_empty()),
                        topic_transcript: across.as_deref(),
                        allow_journal_retry: evidence.sf_status != Some(true)
                            && !evidence.sf_conflicted
                            && evidence
                                .subject
                                .as_deref()
                                .and_then(crate::classification::session_category)
                                .is_none(),
                        confirmed_short_form: evidence.sf_status == Some(true),
                    },
                    cancel,
                )?;
                ensure!(
                    vlm::LocalModel::read(&c.vision_model, cancel)?.fingerprint
                        == model.fingerprint,
                    "Local vision model or runtime identity changed during analysis"
                );
                names.extend(
                    images
                        .iter()
                        .filter_map(|path| path.file_name()?.to_str().map(str::to_owned)),
                );
                Ok(evaluation)
            })();
            safety::check_cancel(cancel)?;
            match evaluation {
                Ok(result) => {
                    evidence = evidence.with_model(&result.answer);
                    local_detail = serde_json::json!({"model_fingerprint":model.fingerprint,
                        "contact_sheet":c.vision_model.contact_sheet,"result":result});
                    local_status = "complete";
                }
                Err(error) if error.is::<crate::thermal::Interrupted>() => return Err(error),
                Err(error) => {
                    local_status = "failed";
                    local_detail = serde_json::json!({"error":error.to_string()});
                }
            }
        }
        Ok(Some(_)) => local_status = "skipped",
        Ok(None) => (),
        Err(error) => {
            local_status = "failed";
            local_detail = serde_json::json!({"error":error.to_string()});
        }
    }
    let observations: Vec<_> = frames
        .iter()
        .zip(report.frames)
        .map(|((requested, timestamp, file), results)| {
            serde_json::json!({"requested_ms":requested,"timestamp_ms":timestamp,"image":file,
            "objects":results.objects,"text":results.text})
        })
        .collect();
    if let Some(path) = &input {
        ensure!(
            Some(safety::hash_file(path, cancel)?) == source_hash,
            "Video changed during vision analysis"
        );
    }
    ensure!(
        safety::executable_hash(&c.ffprobe, cancel)? == probe_hash,
        "FFprobe changed during analysis"
    );
    ensure!(
        safety::executable_hash(&c.ffmpeg, cancel)? == ffmpeg_hash,
        "FFmpeg changed during frame extraction"
    );
    ensure!(
        safety::executable_hash(&c.native_helper, cancel)? == helper_hash,
        "Native helper changed during vision analysis"
    );
    dav.verify(media, cancel)?;
    safety::check_cancel(cancel)?;
    safety::json_new(
        &run.join("vision.json"),
        &serde_json::json!({
            "schema_version": 2, "engine": "Apple Vision", "source_sha256": source_hash,
            "source_verification": if c.direct_stream {"strong-etag-conditional-range"} else {"local-sha256"},
            "helper_sha256": helper_hash, "os_build": os_build.trim(), "duration_ms":(duration * 1000.).round() as u64, "os_version":report.os_version,
        "classifier_available":report.classifier_available,"ocr_available":report.ocr_available,
        "classifier_revision":report.classifier_revision,"ocr_revision":report.ocr_revision, "frames":observations,
            "sf_status": evidence.sf_status, "native_evidence":native_evidence,"evidence":evidence,
            "local_model_status":local_status,"local_model":local_detail,"transcript_id":transcript_id,
            "timing_ms":{"decode":decode_ms,"apple_vision":native_ms,"total":started.elapsed().as_millis()},
            "review_required": true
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
        serde_json::json!({"frames_examined": count, "classifier_available":report.classifier_available,"ocr_available":report.ocr_available,"local_model_status":local_status}),
        cancel,
    )
}

type Frame = (u64, u64, String);

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct VisualEvidence {
    pub sf_status: Option<bool>,
    pub sf_basis: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sf_conflicted: bool,
    #[serde(default)]
    pub objects_assessed: bool,
    pub tags: std::collections::BTreeMap<String, Vec<u64>>,
    pub subject: Option<String>,
    pub subject_timestamp_ms: Option<u64>,
}

fn inside_folder(path: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    if folder == "." {
        return true;
    }
    !folder.is_empty()
        && folder
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
        && path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl VisualEvidence {
    fn native(c: &Config, path: &str, frames: &[Frame], samples: &[Observations]) -> Self {
        let sf = inside_folder(path, &c.sf_source_folder);
        let non_sf = inside_folder(path, &c.non_sf_source_folder);
        let mut branding = 0;
        let mut call_frames = Vec::new();
        let mut meeting_frames = Vec::new();
        let mut evidence = Self::default();
        for ((_, timestamp, _), sample) in frames.iter().zip(samples) {
            branding += usize::from(platform_branding(sample));
            match session_controls(sample) {
                Some(crate::classification::CALL) => call_frames.push(*timestamp),
                Some(crate::classification::MEETING) => meeting_frames.push(*timestamp),
                _ => (),
            }
            for object in &sample.objects {
                if object.score < 0.70 {
                    continue;
                }
                let labels = object
                    .label
                    .split(',')
                    .map(|label| label.trim().to_ascii_lowercase());
                for label in labels {
                    let tag = match label.as_str() {
                        "piano" | "upright piano" | "grand piano" => "piano_visible",
                        "pipe organ" | "electric organ" | "electronic organ" => "organ_visible",
                        "gymnasium" | "weight room" => "gym_visible",
                        "bowling" => "bowling",
                        "weightlifting" | "weight lifting" | "deadlift" => {
                            "strength_training_activity"
                        }
                        _ => continue,
                    };
                    evidence.add_tag(tag, *timestamp);
                }
            }
        }
        (evidence.sf_status, evidence.sf_basis) = match (sf, non_sf, branding >= 2) {
            (true, false, _) => (Some(true), Some("Trusted short-form folder".into())),
            (false, true, false) => (Some(false), Some("Trusted non-short-form folder".into())),
            // Branding can also appear in a recording of someone else's feed.
            (false, false, true) => (
                None,
                Some("Platform branding needs caption evidence".into()),
            ),
            (true, true, _) | (false, true, true) => {
                (None, Some("Conflicting source and visual evidence".into()))
            }
            _ => (None, None),
        };
        evidence.sf_conflicted = non_sf && (sf || branding >= 2);
        if meeting_frames.first() != meeting_frames.last() && call_frames.is_empty() {
            evidence.set_session(crate::classification::MEETING, meeting_frames[0]);
        } else if call_frames.first() != call_frames.last() && meeting_frames.is_empty() {
            evidence.set_session(crate::classification::CALL, call_frames[0]);
        } else if let Some(times) = evidence
            .tags
            .get("strength_training_activity")
            .filter(|times| times.len() >= 2)
        {
            evidence.subject = Some("strength training".into());
            evidence.subject_timestamp_ms = times.first().copied();
        } else if let Some(times) = evidence
            .tags
            .get("bowling")
            .filter(|times| times.len() >= 2)
        {
            evidence.subject = Some("other".into());
            evidence.subject_timestamp_ms = times.first().copied();
        }
        evidence
    }

    fn apply_mp4_caption_evidence(
        &mut self,
        path: &str,
        frames: &[Frame],
        samples: &[Observations],
        cues: &[crate::subtitles::Cue],
    ) {
        let is_mp4 = Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"));
        let branded = samples
            .iter()
            .filter(|sample| platform_branding(sample))
            .count()
            >= 2;
        if self.sf_status.is_some()
            || self.sf_conflicted
            || (!is_mp4 && !branded)
            || cues.is_empty()
        {
            return;
        }
        // A creator handle supports an edit only alongside two distinct captions aligned to speech.
        if !samples.iter().any(|sample| {
            sample
                .text
                .iter()
                .any(|line| line.score >= 0.5 && line.label.split_whitespace().any(creator_handle))
        }) {
            return;
        }
        let mut matched = std::collections::BTreeSet::new();
        for ((_, timestamp, _), sample) in frames.iter().zip(samples) {
            let nearby: Vec<_> = cues
                .iter()
                .filter(|cue| {
                    cue.start.saturating_sub(1600) <= *timestamp
                        && *timestamp <= cue.end.saturating_add(1600)
                })
                .map(|cue| caption_words(&cue.text))
                .collect();
            if let Some(caption) = sample
                .text
                .iter()
                .filter(|line| line.score >= 0.5)
                .map(|line| caption_words(&line.label))
                .find(|words| {
                    words.len() >= 2
                        && !matched.contains(words)
                        && nearby.iter().any(|speech| {
                            speech
                                .windows(words.len())
                                .any(|excerpt| excerpt == words.as_slice())
                        })
                })
            {
                matched.insert(caption);
                if matched.len() == 2 {
                    self.sf_status = Some(true);
                    self.sf_basis = Some(
                        "Format or repeated platform branding, handle and two captions matching speech"
                            .into(),
                    );
                    return;
                }
            }
        }
    }

    fn needs_review(&self) -> bool {
        // Presence alone cannot answer whether a keyboard is being used. SF may need a visible subject.
        // Calls and meetings can also need visual review in a non-short-form folder.
        self.tags.contains_key("piano_visible")
            || self.tags.contains_key("organ_visible")
            || self.tags.contains_key("gym_visible")
            || !self.objects_assessed
            || self.subject.is_none()
    }

    fn add_tag(&mut self, label: &str, timestamp: u64) {
        let times = self.tags.entry(label.into()).or_default();
        if !times.contains(&timestamp) {
            times.push(timestamp);
            times.sort_unstable();
        }
    }

    fn with_model(mut self, answer: &vlm::Answer) -> Self {
        for item in &answer.observations {
            if let Some(instrument) = item.label.strip_suffix("_interaction") {
                let visible = format!("{instrument}_visible");
                if !answer
                    .observations
                    .iter()
                    .any(|other| other.label == visible && other.timestamp_ms == item.timestamp_ms)
                {
                    continue;
                }
            }
            if matches!(
                item.label.as_str(),
                "gym_visible" | "strength_training_activity"
            ) && self
                .tags
                .get("bowling")
                .is_some_and(|times| times.contains(&item.timestamp_ms))
            {
                continue;
            }
            // A single model sighting can confuse similar objects or activities.
            // Keep the raw answer in the report, but require corroboration for these tags.
            if matches!(item.label.as_str(), "piano_visible" | "organ_visible")
                && !self.tags.contains_key(&item.label)
            {
                continue;
            }
            // Repeated model guesses are not independent evidence of exercise.
            if matches!(
                item.label.as_str(),
                "gym_visible" | "strength_training_activity"
            ) && !self.tags.contains_key(&item.label)
            {
                continue;
            }
            self.add_tag(&item.label, item.timestamp_ms);
        }
        self.objects_assessed = true;
        // Session controls or validated session speech must establish a call
        // or meeting. Speaking to a camera is not session evidence.
        if answer.subject.is_some()
            && answer
                .subject
                .as_deref()
                .and_then(crate::classification::session_category)
                .is_none()
            && !(answer.subject.as_deref() == Some("strength training")
                && !self.tags.contains_key("strength_training_activity"))
            && self
                .subject
                .as_deref()
                .and_then(crate::classification::session_category)
                .is_none()
        {
            self.subject.clone_from(&answer.subject);
            self.subject_timestamp_ms = answer.subject_timestamp_ms;
        }
        self
    }

    fn set_session(&mut self, category: &str, timestamp_ms: u64) {
        self.subject = Some(category.into());
        self.subject_timestamp_ms = Some(timestamp_ms);
        self.sf_status = Some(false);
        self.sf_conflicted = false;
        self.sf_basis = Some(format!("Visible session controls at {timestamp_ms} ms"));
    }
}

fn session_controls(sample: &Observations) -> Option<&'static str> {
    let has = |labels: &[&str]| {
        sample.text.iter().any(|text| {
            text.score >= 0.8
                && labels
                    .iter()
                    .any(|label| text.label.trim().eq_ignore_ascii_case(label))
        })
    };
    if has(&["Leave meeting", "End meeting", "End meeting for all"])
        && has(&["Participants", "Share screen", "Meeting chat"])
    {
        Some(crate::classification::MEETING)
    } else if has(&["End call", "Leave call"])
        && has(&["FaceTime", "Mute", "Unmute", "Turn camera off"])
    {
        Some(crate::classification::CALL)
    } else {
        None
    }
}

fn platform_branding(sample: &Observations) -> bool {
    let text: Vec<_> = sample
        .text
        .iter()
        .filter(|t| t.score >= 0.8)
        .map(|t| t.label.to_ascii_lowercase())
        .collect();
    text.iter().any(|line| {
        let line = line.split_whitespace().collect::<Vec<_>>();
        line.iter()
            .any(|word| word.trim_matches(|c: char| !c.is_alphanumeric()) == "tiktok")
            || line
                .windows(2)
                .any(|pair| pair[0] == "instagram" && matches!(pair[1], "reel" | "reels"))
    }) && text
        .iter()
        .any(|line| line.split_whitespace().any(creator_handle))
}

fn creator_handle(token: &str) -> bool {
    token.strip_prefix('@').is_some_and(|name| {
        name.len() >= 2
            && name.chars().any(|ch| ch.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.'))
    })
}

fn caption_words(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn important_frames(samples: &[Observations]) -> Vec<usize> {
    let score = |sample: &Observations| {
        let objects = sample.objects.iter().any(|d| {
            let label = d.label.to_ascii_lowercase();
            d.score >= 0.55
                && ["piano", "organ", "gym", "barbell", "weight"]
                    .iter()
                    .any(|kind| label.contains(kind))
        });
        usize::from(objects) * 2 + usize::from(sample.text.iter().any(|d| d.score >= 0.8))
    };
    // Pick the clearest frame from each temporal band to avoid sending adjacent duplicates.
    let bands = samples.len().min(3);
    (0..bands)
        .map(|band| {
            let start = band * samples.len() / bands;
            let end = (band + 1) * samples.len() / bands;
            // When the last band has equally useful frames, show how the recording ends.
            (start..end)
                .max_by_key(|&i| {
                    (
                        score(&samples[i]),
                        if band > 0 && band + 1 == bands {
                            i
                        } else {
                            samples.len() - i
                        },
                    )
                })
                .unwrap()
        })
        .collect()
}

fn prepare_images(
    c: &Config,
    input_folder: &Path,
    run: &Path,
    frames: &[Frame],
    indices: &[usize],
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>> {
    let mut images = Vec::new();
    for (n, &i) in indices.iter().enumerate() {
        let output = run.join(format!("model-{}.png", n + 1));
        let input = input_folder.join(&frames[i].2);
        let args = [
            "-nostdin", "-n", "-v", "error", "-protocol_whitelist", "file",
            "-i", input.to_str().context("Non-UTF8 image path")?, "-vf",
            "scale='min(iw,768)':'min(ih,768)':force_original_aspect_ratio=decrease,pad=768:768:(ow-iw)/2:(oh-ih)/2",
            "-frames:v", "1", "-update", "1", output.to_str().context("Non-UTF8 image path")?,
        ];
        MediaSandbox {
            outputs: &[&output],
            ..Default::default()
        }
        .run(
            &c.ffmpeg,
            &args.map(str::to_owned),
            cancel,
            Duration::from_secs(15),
        )?;
        images.push(output);
    }
    if c.vision_model.contact_sheet && images.len() > 1 {
        let mut args: Vec<String> = ["-nostdin", "-n", "-v", "error"].map(str::to_owned).into();
        for image in &images {
            args.extend(
                [
                    "-protocol_whitelist",
                    "file",
                    "-i",
                    image.to_str().context("Non-UTF8 image path")?,
                ]
                .map(str::to_owned),
            );
        }
        let output = run.join("model-sheet.png");
        let filter = format!("hstack=inputs={},scale=1536:-1", images.len());
        args.extend(
            [
                "-filter_complex",
                &filter,
                "-frames:v",
                "1",
                "-update",
                "1",
                output.to_str().context("Non-UTF8 image path")?,
            ]
            .map(str::to_owned),
        );
        MediaSandbox {
            outputs: &[&output],
            ..Default::default()
        }
        .run(&c.ffmpeg, &args, cancel, Duration::from_secs(15))?;
        images.clear();
        images.push(output);
    }
    Ok(images)
}

#[derive(Deserialize)]
struct RetainedFrame {
    requested_ms: u64,
    timestamp_ms: u64,
    image: String,
    objects: Vec<Detection>,
    text: Vec<Detection>,
}

pub fn benchmark(
    c: &Config,
    root: &Path,
    media: &Media,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32, &str),
) -> Result<PathBuf> {
    ensure!(
        c.vision_model.backend == "llama.cpp",
        "Cold/warm benchmark requires app-managed llama.cpp"
    );
    let saved = pipeline::latest(root, media, Stage::Vision, None, None, cancel)?
        .context("Analyze frames before benchmarking")?;
    let report: serde_json::Value = safety::read_json(&saved.path.join("vision.json"))?;
    let retained: Vec<RetainedFrame> = serde_json::from_value(report["frames"].clone())?;
    ensure!(
        (1..=6).contains(&retained.len()),
        "Invalid retained sample count"
    );
    let (mut frames, mut observations) = (Vec::new(), Vec::new());
    for item in retained {
        ensure!(
            saved.artifact.files.contains_key(&item.image),
            "Frame is absent from the validated manifest"
        );
        frames.push((item.requested_ms, item.timestamp_ms, item.image));
        observations.push(Observations {
            objects: item.objects,
            text: item.text,
        });
    }
    let indices = important_frames(&observations);
    let timestamps: Vec<_> = indices.iter().map(|&i| frames[i].1).collect();
    let classification = pipeline::latest(root, media, Stage::Classification, None, None, cancel)?;
    let semantic = if let Some(classification) = &classification {
        let document: serde_json::Value =
            safety::read_json(&classification.path.join("classification.json"))?;
        document
            .get("semantic")
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()?
    } else {
        None
    }
    .unwrap_or_else(|| crate::classification::Semantic {
        status: "unavailable".into(),
        category: "Unknown".into(),
        chunks_completed: 0,
        input_tokens: 0,
        output_tokens: 0,
        issue: None,
        evidence: vec![],
    });
    let sounds: Vec<crate::classification::Sound> = if let Some(classification) = classification
        .as_ref()
        .filter(|item| item.artifact.files.contains_key("sound-summary.json"))
    {
        let document: serde_json::Value =
            safety::read_json(&classification.path.join("sound-summary.json"))?;
        serde_json::from_value(document["sounds"].clone())?
    } else {
        Vec::new()
    };
    let speech = pipeline::latest(root, media, Stage::Transcript, None, None, cancel)?
        .filter(|run| report["transcript_id"].as_str() == Some(run.artifact.id.as_str()));
    let cues = speech
        .as_ref()
        .map(transcript_cues)
        .transpose()?
        .unwrap_or_default();
    let mut native = VisualEvidence::native(c, &media.relative, &frames, &observations);
    native.objects_assessed = report["classifier_available"] == true;
    native.apply_mp4_caption_evidence(&media.relative, &frames, &observations, &cues);
    let (near, across) = transcript_excerpt(&cues, &timestamps, native.sf_status == Some(true));
    let transcript = Some(near.as_str()).filter(|text| !text.is_empty());
    let has_speech = !cues.is_empty();
    let predict = |evidence: &VisualEvidence| {
        let mut visual = evidence.clone();
        crate::classification::resolve_keyboard(&sounds, &mut visual);
        let visual = &visual;
        let category = crate::classification::fuse_topic(&semantic, visual, has_speech);
        serde_json::json!({
            "primary_category":category,
            "sf_status":crate::classification::short_form_status(category, visual.sf_status),
            "tags":crate::classification::signal_tags(&sounds, visual).into_iter().map(|tag| tag.label).collect::<Vec<_>>(),
        })
    };
    progress(0., "Verifying local vision model");
    let model = vlm::LocalModel::read(&c.vision_model, cancel)?;
    let directory = safety::new_media_run(root, "vision-benchmarks", media)?;
    let mut results = Vec::new();
    let mut completed = 0;
    let mut config = c.clone();
    for (kind, contact_sheet) in [("individual", false), ("contact-sheet", true)] {
        config.vision_model.contact_sheet = contact_sheet;
        let output = safety::dir(&directory, Path::new(kind))?;
        let prep = Instant::now();
        let images = prepare_images(&config, &saved.path, &output, &frames, &indices, cancel)?;
        let preprocessing_ms = prep.elapsed().as_millis();
        let results_for_mode = vlm::benchmark(
            &model,
            &c.native_helper,
            &c.thermal_policy,
            vlm::Input {
                images: &images,
                timestamps: &timestamps,
                contact_sheet,
                transcript,
                topic_transcript: across.as_deref(),
                allow_journal_retry: native.sf_status != Some(true)
                    && !native.sf_conflicted
                    && native
                        .subject
                        .as_deref()
                        .and_then(crate::classification::session_category)
                        .is_none(),
                confirmed_short_form: native.sf_status == Some(true),
            },
            cancel,
            || {
                completed += 1;
                progress(
                    completed as f32 / 12.,
                    "Benchmarking the local vision model",
                );
            },
        )?;
        let fused: Vec<_> = results_for_mode
            .cold
            .iter()
            .chain(&results_for_mode.warm)
            .map(|run| native.clone().with_model(&run.answer))
            .collect();
        let predictions: Vec<_> = fused.iter().map(&predict).collect();
        results.push(serde_json::json!({
            "format":kind,"preprocessing_ms":preprocessing_ms,"runs":results_for_mode,"visual_evidence":fused,"predictions":predictions,
        }));
    }
    ensure!(
        vlm::LocalModel::read(&c.vision_model, cancel)?.fingerprint == model.fingerprint,
        "Local vision model or runtime identity changed during benchmark"
    );
    pipeline::validate_saved(root, &saved, cancel)?;
    let path = directory.join("benchmark.json");
    safety::json_new(
        &path,
        &serde_json::json!({
            "schema_version":1,"key":media.key,"revision":media.revision,"vision_id":saved.artifact.id,
            "model_fingerprint":model.fingerprint,"os_build":report["os_build"],
            "timestamps_ms":timestamps,"apple_vision":native,"sampling_timing_ms":report["timing_ms"],
        "classification_id":classification.as_ref().map(|entry| &entry.artifact.id),
        "speech_status":semantic.status,
        "baseline":predict(&VisualEvidence::native(c, &media.relative, &[], &[])),
        "native_prediction":predict(&native),
        "conditional_prediction":if native.needs_review() || has_speech {results[0]["predictions"][0].clone()} else {predict(&native)},
            "cold_definition":"new process, disk cache uncontrolled","memory_measure":"sampled process physical footprint",
            "results":results,
        }),
    )?;
    progress(1., "Vision benchmark saved");
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_model_sightings_need_corroboration() {
        let answer: vlm::Answer = serde_json::from_value(serde_json::json!({
            "observations":[
                {"label":"gym_visible","timestamp_ms":100},
                {"label":"gym_visible","timestamp_ms":100},
                {"label":"piano_visible","timestamp_ms":100},
                {"label":"organ_visible","timestamp_ms":100},
                {"label":"organ_visible","timestamp_ms":500}
            ],
            "subject":"other","subject_timestamp_ms":100
        }))
        .unwrap();
        let mut native = VisualEvidence::default();
        native.add_tag("piano_visible", 500);
        let fused = native.with_model(&answer);
        assert!(!fused.tags.contains_key("gym_visible"));
        assert_eq!(fused.tags["piano_visible"], [100, 500]);
        assert!(!fused.tags.contains_key("organ_visible"));
    }

    #[test]
    fn bowling_evidence_blocks_contradictory_strength_tags() {
        let mut native = VisualEvidence {
            subject: Some("other".into()),
            ..Default::default()
        };
        native.add_tag("bowling", 100);
        native.add_tag("bowling", 500);
        let answer = serde_json::from_value(serde_json::json!({
            "observations":[
                {"label":"gym_visible","timestamp_ms":100},
                {"label":"gym_visible","timestamp_ms":500},
                {"label":"strength_training_activity","timestamp_ms":100}
            ],
            "subject":"strength training","subject_timestamp_ms":100
        }))
        .unwrap();
        let visual = native.with_model(&answer);
        assert_eq!(visual.subject.as_deref(), Some("other"));
        assert_eq!(visual.tags.len(), 1);
    }

    #[test]
    fn repeated_model_guesses_do_not_establish_strength() {
        let answer = serde_json::from_value(serde_json::json!({
            "observations":[
                {"label":"strength_training_activity","timestamp_ms":100},
                {"label":"strength_training_activity","timestamp_ms":500}
            ],
            "subject":"strength training","subject_timestamp_ms":100
        }))
        .unwrap();
        let visual = VisualEvidence::default().with_model(&answer);
        assert!(visual.tags.is_empty());
        assert!(visual.subject.is_none());
        let mut native = VisualEvidence::default();
        native.add_tag("strength_training_activity", 100);
        let visual = native.with_model(&answer);
        assert_eq!(visual.subject.as_deref(), Some("strength training"));
        assert!(visual.tags.contains_key("strength_training_activity"));
    }

    #[test]
    fn camera_address_does_not_establish_a_meeting() {
        let answer = serde_json::from_value(serde_json::json!({
            "observations":[], "subject":"Meeting", "subject_timestamp_ms":100
        }))
        .unwrap();
        let visual = VisualEvidence::default().with_model(&answer);
        assert!(visual.subject.is_none());
        assert_eq!(visual.sf_status, None);
        let mut native = VisualEvidence::default();
        native.set_session(crate::classification::MEETING, 100);
        let visual = native.with_model(&answer);
        assert_eq!(
            visual.subject.as_deref(),
            Some(crate::classification::MEETING)
        );
        assert_eq!(visual.sf_status, Some(false));
    }

    #[test]
    fn transcript_keeps_multiline_and_long_unicode_endings() {
        let text = format!("Opening\n{} final correction.", "é日".repeat(700));
        let cues = [crate::subtitles::Cue {
            start: 500,
            end: 40000,
            text: text.clone(),
        }];
        for sf in [true, false] {
            let (near, full) = transcript_excerpt(&cues, &[1000], sf);
            assert!(near.contains("Opening"));
            let full = full.unwrap();
            let pieces: Vec<_> = full
                .lines()
                .map(|line| {
                    let piece = line.strip_prefix("[500–40000 ms] ").unwrap();
                    assert!(piece.len() <= 320);
                    piece
                })
                .collect();
            assert_eq!(pieces.concat(), text.replace('\n', ""));
        }
    }

    #[test]
    fn journal_excerpt_follows_frame_times_and_omits_distant_speech() {
        let cues = [
            crate::subtitles::Cue {
                start: 0,
                end: 900,
                text: "Opening greeting".into(),
            },
            crate::subtitles::Cue {
                start: 60_000,
                end: 64_000,
                text: "What I noticed halfway through".into(),
            },
            crate::subtitles::Cue {
                start: 120_000,
                end: 125_000,
                text: "What I decided after that".into(),
            },
        ];
        let text = speech_near_frames(&cues, &[61_000, 62_000, 125_500]);
        assert!(text.contains("[60000–64000 ms] What I noticed"));
        assert!(text.contains("[120000–125000 ms] What I decided"));
        assert_eq!(text.matches("What I noticed").count(), 1);
        assert!(!text.contains("greeting"));
        assert!(speech_near_frames(&cues, &[30_000]).is_empty());
    }

    #[test]
    fn mp4_needs_a_handle_and_distinct_captions_aligned_with_speech() {
        use crate::subtitles::Cue;
        let frames = [(1_000, 1_000, String::new()), (8_000, 8_000, String::new())];
        let cues = [
            Cue {
                start: 500,
                end: 1_200,
                text: "First, check the timer.".into(),
            },
            Cue {
                start: 7_900,
                end: 8_300,
                text: "Then close the lid.".into(),
            },
        ];
        let sample = |labels: &[&str]| Observations {
            objects: Vec::new(),
            text: labels
                .iter()
                .map(|label| Detection {
                    label: (*label).into(),
                    score: 0.5,
                })
                .collect(),
        };
        let samples = [
            sample(&["@creator", "CHECK THE TIMER"]),
            sample(&["Close the lid!"]),
        ];
        let evaluate = |path: &str, samples: &[Observations], cues: &[Cue]| {
            let mut evidence = VisualEvidence::default();
            evidence.apply_mp4_caption_evidence(path, &frames, samples, cues);
            evidence.sf_status
        };
        assert_eq!(evaluate("example.MP4", &samples, &cues), Some(true));
        assert_eq!(evaluate("example.mov", &samples, &cues), None);
        let branded = [
            sample(&["TikTok @creator", "CHECK THE TIMER"]),
            sample(&["TikTok @creator", "Close the lid"]),
        ];
        let branded = branded.map(|mut sample| {
            for line in &mut sample.text {
                line.score = 0.98;
            }
            sample
        });
        assert_eq!(evaluate("example.mov", &branded, &cues), Some(true));
        assert_eq!(evaluate("example.mov", &branded, &[]), None);
        assert_eq!(evaluate("example.mp4", &samples, &cues[..1]), None);
        assert_eq!(evaluate("example.mp4", &samples, &[]), None);
        assert_eq!(
            evaluate(
                "example.mp4",
                &[sample(&["Check the timer"]), sample(&["Close the lid"])],
                &cues
            ),
            None
        );
        assert_eq!(
            evaluate(
                "example.mp4",
                &[
                    sample(&["@creator", "Close the lid"]),
                    sample(&["Check the timer"])
                ],
                &cues
            ),
            None
        );
        let mut non_sf = VisualEvidence {
            sf_status: Some(false),
            ..Default::default()
        };
        non_sf.apply_mp4_caption_evidence("example.mp4", &frames, &samples, &cues);
        assert_eq!(non_sf.sf_status, Some(false));
        let mut conflicted = VisualEvidence {
            sf_conflicted: true,
            ..Default::default()
        };
        conflicted.apply_mp4_caption_evidence("example.mp4", &frames, &samples, &cues);
        assert_eq!(conflicted.sf_status, None);
    }

    #[test]
    fn native_format_requires_provenance_or_caption_evidence() {
        let frames = vec![(100, 100, String::new()), (500, 500, String::new())];
        let sample = |text: &[&str]| Observations {
            objects: vec![Detection {
                label: "grand piano".into(),
                score: 0.95,
            }],
            text: text
                .iter()
                .map(|label| Detection {
                    label: (*label).into(),
                    score: 0.98,
                })
                .collect(),
        };
        let one_watermark = [sample(&["TikTok", "@someone"]), sample(&["TikTok"])];
        let branding = [
            sample(&["TikTok", "@someone"]),
            sample(&["TikTok @someone"]),
        ];
        let mut config = Config::default();
        let path = "Camera Roll/short.mp4";
        let unknown = VisualEvidence::native(&config, path, &frames, &one_watermark);
        assert_eq!(unknown.sf_status, None);
        assert_eq!(unknown.tags["piano_visible"], [100, 500]);
        assert!(!unknown.tags.contains_key("piano_playing"));
        assert_eq!(
            VisualEvidence::native(&config, path, &frames, &branding).sf_status,
            None
        );
        config.non_sf_source_folder = "Camera Roll".into();
        assert_eq!(
            VisualEvidence::native(&config, path, &frames, &branding).sf_status,
            None
        );
        assert_eq!(
            VisualEvidence::native(&config, path, &frames, &one_watermark).sf_status,
            Some(false)
        );
        assert_eq!(
            VisualEvidence::native(&config, "Camera Roll 2/short.mp4", &frames, &one_watermark)
                .sf_status,
            None
        );
        for (category, controls) in [
            (crate::classification::CALL, ["End call", "FaceTime"]),
            (
                crate::classification::MEETING,
                ["Leave meeting", "Participants"],
            ),
        ] {
            let labels = ["TikTok", "@someone", controls[0], controls[1]];
            let evidence = VisualEvidence::native(
                &Config::default(),
                path,
                &frames,
                &[sample(&labels), sample(&labels)],
            );
            assert_eq!(evidence.subject.as_deref(), Some(category));
            assert_eq!(evidence.subject_timestamp_ms, Some(100));
            assert_eq!(evidence.sf_status, Some(false));

            let mention = VisualEvidence::native(
                &Config::default(),
                path,
                &frames,
                &[sample(&[controls[1]]), sample(&[controls[1]])],
            );
            assert_eq!(mention.subject, None);
        }
    }
}
