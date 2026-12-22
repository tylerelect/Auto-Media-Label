//! Shared expected artifact names and descriptions for stage validation and export previews; optional files depend on execution.

use crate::{config::Config, pipeline::Stage};

pub const AUDIO: &[&str] = &["audio.wav", "source.json"];
pub const SPEECH: &[&str] = &["transcript.txt", "transcript.srt", "whisper.log"];
pub const OCR: &[&str] = &["samples.jsonl", "intervals.jsonl", "ocr.csv"];
pub const VISION: &[&str] = &["vision.json", "vision.stdout"];
pub const SOUND: &[&str] = &["sound-events.jsonl", "sound-summary.json"];
pub const ANNOTATED: &[&str] = &[
    "transcript.annotated.txt",
    "transcript.annotated.srt",
    "transcript.timeline.json",
];
pub const CLASSIFICATION: &[&str] = &["classification.json"];
pub fn required(stage: &str) -> Option<&'static [&'static str]> {
    Some(match stage {
        "audio" => AUDIO,
        "transcripts" => &SPEECH[..2],
        "vision" => &VISION[..1],
        "ocr" => OCR,
        "metadata" => CLASSIFICATION,
        _ => return None,
    })
}
pub struct Output {
    pub name: &'static str,
    pub description: &'static str,
}
fn file(name: &'static str, description: &'static str) -> Output {
    Output { name, description }
}
pub fn outputs_for(
    stage: Stage,
    audio: bool,
    c: &Config,
    kind: crate::webdav::MediaKind,
) -> Vec<Output> {
    if kind == crate::webdav::MediaKind::StillImage {
        return if stage == Stage::Ocr {
            vec![
                file(
                    "image.json",
                    "Validated text, confidence, bounding boxes and source digest; no timestamps.",
                ),
                file("ocr.txt", "Readable still-image text."),
                file("image.csv", "Searchable text and confidence."),
                file("manifest.json", "Immutable validated result receipt."),
            ]
        } else if stage == Stage::Classification {
            vec![
                file(
                    "classification.json",
                    "Image dimensions, screenshot evidence and proposed tags.",
                ),
                file("manifest.json", "Immutable validated result receipt."),
            ]
        } else {
            vec![]
        };
    }
    outputs(stage, audio, c)
}
pub fn outputs(stage: Stage, audio: bool, c: &Config) -> Vec<Output> {
    let mut rows = match stage {
        Stage::Audio => vec![file(AUDIO[0], "16-bit PCM, 16 kHz, mono audio for Whisper and SoundAnalysis."), file(AUDIO[1], "Source identity, verification and FFprobe metadata.")],
        Stage::Transcript => vec![file(SPEECH[0], "Recognized speech as plain text."), file(SPEECH[1], "Timestamped speech subtitles."), file(SPEECH[2], "Transcription diagnostics."), file("raw.txt", "Unformatted original Whisper text."), file("raw.srt", "Unformatted original Whisper subtitles."), file("raw.json", "Whisper token probabilities and timestamps when supported."), file("verification.json", "Flagged transcript ranges and bounded retry attempt receipts.")],
        Stage::Vision => vec![file(VISION[0], "Selected-frame objects, text and optional local model evidence."), file(VISION[1], "Raw native Vision output.")],
        Stage::Ocr => vec![file(OCR[0], "Each scheduled slot, actual frame timestamp, OCR lines and recognition candidates."), file(OCR[1], "Merged observations; first and last observed times do not prove continuous visibility."), file(OCR[2], "Searchable table of observed on-screen text and timestamps."), file("ocr.txt", "Readable timestamped text including blank and missing slots.")],
        Stage::Classification => vec![file(CLASSIFICATION[0], "Proposed categories, tags and evidence for review.")],
    };
    if stage == Stage::Audio && c.keep_source_audio {
        rows.push(file(
            "source-audio.wav",
            "Optional source-fidelity decoded PCM at original sample rate and channels.",
        ));
    }
    if stage == Stage::Ocr && c.ocr_file_extraction {
        rows.push(file("frames.jsonl", "Original FFmpeg ticks/time base, actual and requested timestamps, image hash, size and retention for each slot."));
        rows.push(file(
            "samples.csv",
            "Per-slot timestamps, recognized text, confidence and status.",
        ));
        if c.ocr_keep_screenshots {
            rows.push(file(
                "frames",
                "Directory of retained lossless PNG screenshots, one per observed slot.",
            ));
        }
    }
    if stage == Stage::Vision {
        for name in ["frame-1.png", "frame-2.png", "frame-3.png", "frame-4.png"] {
            rows.push(file(name, "Selected-frame image."));
        }
        for name in ["frame-5.png", "frame-6.png"] {
            rows.push(file(
                name,
                "Selected-frame image, omitted in reduced-memory four-frame runs.",
            ));
        }
    }
    if stage == Stage::Vision && c.vision_model.configured() {
        for name in ["model-1.png", "model-2.png", "model-3.png"] {
            rows.push(file(name,"Conditional local model input; may be retained even if the model fails or a contact sheet is used."));
        }
        if c.vision_model.contact_sheet {
            rows.push(file(
                "model-sheet.png",
                "Conditional combined local model input.",
            ));
        }
    }
    if stage == Stage::Classification && c.sound && audio {
        rows.extend([file(SOUND[0], "Raw SoundAnalysis windows; conditional on validated WAV."), file(SOUND[1], "Merged sound detections and coverage; conditional on validated WAV."), file(crate::pipeline::MUSIC_TRANSCRIPT_FILES[0], "Conditional plain text copy with music markers if validated speech and music evidence permit."), file(crate::pipeline::MUSIC_TRANSCRIPT_FILES[1], "Conditional subtitles with music markers."), file(ANNOTATED[0], "Conditional annotated speech when sustained sound markers exist."), file(ANNOTATED[1], "Conditional annotated subtitles when sustained sound markers exist."), file(ANNOTATED[2], "Conditional sound-marker timeline; original transcript remains unchanged.")]);
    }
    rows.push(file("manifest.json", "Published on successful validation; identifies this immutable run and hashes its artifact files."));
    rows
}

/// Inventory of existing nonmanifest files. They are never treated as validated
/// evidence. Scan a bounded number of entries in owned stage directories only.
#[derive(Default)]
pub struct ExtraFiles {
    pub paths: Vec<std::path::PathBuf>,
    pub truncated: bool,
}
pub fn extra_files(
    root: &std::path::Path,
    m: &crate::webdav::Media,
    stage: Stage,
    saved: Option<&crate::pipeline::Saved>,
    cancel: &std::sync::atomic::AtomicBool,
) -> anyhow::Result<ExtraFiles> {
    use crate::safety;
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    const LIMIT: usize = 512;
    let mut result = ExtraFiles::default();
    let mut visited = 0usize;
    fn walk(
        root: &Path,
        dir: &Path,
        run: &Path,
        saved: Option<&crate::pipeline::Saved>,
        depth: usize,
        visited: &mut usize,
        out: &mut ExtraFiles,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> anyhow::Result<()> {
        if depth > 4 {
            out.truncated = true;
            return Ok(());
        }
        safety::check_cancel(cancel)?;
        let relative = dir.strip_prefix(root)?;
        let Some(dir) = safety::existing_dir(root, relative)? else {
            return Ok(());
        };
        for entry in fs::read_dir(&dir)? {
            safety::check_cancel(cancel)?;
            if *visited >= LIMIT {
                out.truncated = true;
                break;
            }
            *visited += 1;
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                walk(root, &path, run, saved, depth + 1, visited, out, cancel)?;
            } else if kind.is_file() {
                let listed = saved.is_some_and(|s| {
                    s.path == run
                        && path.parent() == Some(run)
                        && (entry.file_name().to_str() == Some("manifest.json")
                            || entry
                                .file_name()
                                .to_str()
                                .is_some_and(|n| s.artifact.files.contains_key(n)))
                });
                if !listed {
                    out.paths.push(path);
                }
            }
        }
        Ok(())
    }
    let mut runs: Vec<PathBuf> = Vec::new();
    for parent in [
        Path::new(stage.folder()).join(&m.key),
        safety::mirrored_parent(stage.folder(), m)?,
    ] {
        if let Some(dir) = safety::existing_dir(root, &parent)? {
            for entry in fs::read_dir(dir)? {
                safety::check_cancel(cancel)?;
                if runs.len() >= LIMIT {
                    result.truncated = true;
                    break;
                }
                let e = entry?;
                if e.file_type()?.is_dir()
                    && uuid::Uuid::parse_str(&e.file_name().to_string_lossy()).is_ok()
                {
                    runs.push(e.path());
                }
            }
        }
    }
    // Current verified run first; older manifest-bearing runs are history, not scratch.
    runs.sort();
    runs.dedup();
    if let Some(s) = saved {
        walk(
            root,
            &s.path,
            &s.path,
            saved,
            0,
            &mut visited,
            &mut result,
            cancel,
        )?;
    }
    for run in runs {
        if saved.is_some_and(|s| s.path == run) || run.join("manifest.json").is_file() {
            continue;
        }
        if visited >= LIMIT {
            result.truncated = true;
            break;
        }
        walk(root, &run, &run, None, 0, &mut visited, &mut result, cancel)?;
    }
    result.paths.sort();
    Ok(result)
}
