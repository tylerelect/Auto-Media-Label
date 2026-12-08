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
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
    time::Instant,
};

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
    ) -> Result<String> {
        Ok(safety::hash_bytes(&serde_json::to_vec(&(
            "apple-vision-six-frames-v3",
            &self.ffmpeg_hash,
            &self.probe_hash,
            &self.helper_hash,
            source_hash,
            &media.revision,
            &c.sf_source_folder,
            &c.non_sf_source_folder,
            c.vision_model.contact_sheet,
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
    let input = if c.direct_stream {
        None
    } else if c.mounted_source.is_empty() {
        Some(webdav::cached_input(c, root, dav, media, cancel, |n| {
            progress(n * 0.25, "Downloading video")
        })?)
    } else {
        let path = webdav::mounted(c, media)?;
        ensure!(!path.starts_with(root), "Input overlaps output root");
        Some(path)
    };
    let source_hash = input
        .as_ref()
        .map(|p| safety::hash_file(p, cancel))
        .transpose()?;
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
    let fingerprint = profile.fingerprint(c, media, &source_hash)?;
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
    let native_evidence = evidence.clone();
    let mut local_status = if reduced { "deferred" } else { "disabled" };
    let mut local_detail = serde_json::Value::Null;
    match local_model {
        Ok(Some(model)) if evidence.needs_review() => {
            progress(0.91, "Reviewing selected frames with the local model");
            let evaluation = (|| -> Result<vlm::Evaluation> {
                let indices = important_frames(&report.frames);
                let timestamps: Vec<_> = indices.iter().map(|&i| frames[i].1).collect();
                let images = prepare_images(c, &run, &run, &frames, &indices, cancel)?;
                let evaluation = vlm::evaluate(
                    &model,
                    &c.native_helper,
                    &c.thermal_policy,
                    &images,
                    &timestamps,
                    c.vision_model.contact_sheet,
                    cancel,
                )?;
                ensure!(
                    vlm::LocalModel::read(&c.vision_model, cancel)?.fingerprint
                        == model.fingerprint,
                    "Local vision runtime or GGUF changed during analysis"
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
            "local_model_status":local_status,"local_model":local_detail,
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
        let mut evidence = Self::default();
        for ((_, timestamp, _), sample) in frames.iter().zip(samples) {
            branding += usize::from(platform_branding(sample));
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
            (false, false, true) => (
                Some(true),
                Some("Platform branding and creator handle in multiple frames".into()),
            ),
            (true, true, _) | (false, true, true) => {
                (None, Some("Conflicting source and visual evidence".into()))
            }
            _ => (None, None),
        };
        if let Some(times) = evidence
            .tags
            .get("strength_training_activity")
            .filter(|times| times.len() >= 2)
        {
            evidence.subject = Some("strength training".into());
            evidence.subject_timestamp_ms = times.first().copied();
        }
        evidence
    }

    fn needs_review(&self) -> bool {
        // Presence alone cannot answer whether a keyboard is being used. SF may need a visible subject.
        self.tags.contains_key("piano_visible")
            || self.tags.contains_key("organ_visible")
            || self.tags.contains_key("gym_visible")
            || !self.objects_assessed
            || (self.sf_status != Some(false) && self.subject.is_none())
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
            self.add_tag(&item.label, item.timestamp_ms);
        }
        self.objects_assessed = true;
        if answer.subject.is_some() {
            self.subject.clone_from(&answer.subject);
            self.subject_timestamp_ms = answer.subject_timestamp_ms;
        }
        self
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
    }) && text.iter().any(|line| {
        line.split_whitespace().any(|token| {
            token.strip_prefix('@').is_some_and(|name| {
                name.len() >= 2
                    && name
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.'))
            })
        })
    })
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
            (start..end)
                .max_by_key(|&i| (score(&samples[i]), std::cmp::Reverse(i)))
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
    let predict = |visual: &VisualEvidence| {
        serde_json::json!({
            "primary_category":crate::classification::fuse_topic(&semantic, visual),
            "sf_status":visual.sf_status,
            "tags":crate::classification::signal_tags(&sounds, visual).into_iter().map(|tag| tag.label).collect::<Vec<_>>(),
        })
    };
    let mut native = VisualEvidence::native(c, &media.relative, &frames, &observations);
    native.objects_assessed = report["classifier_available"] == true;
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
            &images,
            &timestamps,
            contact_sheet,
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
        "Local vision runtime or GGUF changed during benchmark"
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
        "conditional_prediction":if native.needs_review() {results[0]["predictions"][0].clone()} else {predict(&native)},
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
    fn native_format_requires_provenance_or_branding_and_handle() {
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
            Some(true)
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
    }
}
