//! Local review records are immutable. They never alter generated classification or PhotoPrism.
use crate::{
    pipeline::{self, MusicWindow, Saved, Stage, Tag},
    safety,
    webdav::Media,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Review {
    pub key: String,
    pub revision: String,
    pub classification_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_id: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    pub labels: Vec<String>,
    pub note: String,
    #[serde(default = "default_approval")]
    pub approved: bool,
}
fn default_approval() -> bool {
    true
}

pub(crate) fn current_classification(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Saved> {
    find_classification(root, m, cancel)?.context(
        "No validated classification for the latest audio, transcript or frames; classify again",
    )
}

fn find_classification(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Option<Saved>> {
    if m.is_still() {
        return pipeline::latest(root, m, Stage::Classification, None, None, cancel);
    }
    let audio = pipeline::latest(root, m, Stage::Audio, None, None, cancel)?;
    let vision = pipeline::latest(root, m, Stage::Vision, None, None, cancel)?;
    let transcript = if let Some(audio) = &audio {
        pipeline::latest(
            root,
            m,
            Stage::Transcript,
            Some(&audio.artifact.id),
            None,
            cancel,
        )?
    } else {
        None
    };
    let Some(parent) = transcript.as_ref().or(audio.as_ref()).or(vision.as_ref()) else {
        return Ok(None);
    };
    // Match current audio/speech and selected-frame lineage, then validate the
    // bytes. A damaged newer run must not hide an intact matching older run.
    for s in pipeline::artifacts(root, m, Stage::Classification)?
        .into_iter()
        .rev()
    {
        safety::check_cancel(cancel)?;
        if s.artifact.parent == parent.artifact.id
            && s.artifact.detail["vision_id"].as_str()
                == vision.as_ref().map(|v| v.artifact.id.as_str())
            && pipeline::validate_saved(root, &s, cancel).is_ok()
        {
            return Ok(Some(s));
        }
    }
    safety::check_cancel(cancel)?;
    Ok(None)
}

fn classification_tags(saved: &Saved) -> Result<Vec<Tag>> {
    let v: serde_json::Value = safety::read_json(&saved.path.join("classification.json"))?;
    Ok(serde_json::from_value(v["tags"].clone())?)
}

#[cfg(test)]
pub fn suggestions(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<(String, Vec<Tag>)> {
    let saved = current_classification(root, m, cancel)?;
    let tags = classification_tags(&saved)?;
    Ok((saved.artifact.id, tags))
}

pub struct ClassificationReview {
    pub id: String,
    pub primary_stage: Stage,
    pub tags: Vec<Tag>,
    pub music: Option<Vec<MusicWindow>>,
    pub category: String,
    pub semantic_status: String,
    pub semantic_issue: Option<String>,
    pub apparent_tone: Option<String>,
    pub sf_status: Option<bool>,
    pub sf_basis: Option<String>,
    pub folder: PathBuf,
    pub raw_preview: String,
    pub summary: Vec<crate::classification::Sound>,
    pub analyzed_seconds: Option<f64>,
    pub duration: f64,
    pub original_srt: Option<String>,
    pub editable_srt: Option<String>,
    pub raw_srt: Option<String>,
    pub verification_json: Option<String>,
    pub transcript_versions: Vec<TranscriptVersion>,
    pub transcript_id: Option<String>,
    pub alternatives: Vec<TranscriptAlternative>,
    pub comparison_audio: Option<(PathBuf, PathBuf)>,
    pub annotated_srt: Option<String>,
    pub transcript_folder: Option<PathBuf>,
    pub history: Vec<Review>,
    pub food_ocr: Option<FoodOcr>,
    pub image_metadata: Option<crate::webdav::StillMetadata>,
    pub image_text: Option<String>,
    pub image_ocr_id: Option<String>,
}

pub struct TranscriptAlternative {
    pub attempt: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub srt: String,
}

pub struct TranscriptVersion {
    pub id: String,
    pub folder: PathBuf,
    pub valid: bool,
}

/// Publish a new transcript version from an explicitly selected decoded range.
/// The original run and all retry evidence remain immutable.
pub(crate) fn accept_transcript_range_locked(
    root: &Path,
    m: &Media,
    expected_id: &str,
    attempt: usize,
    config: &crate::config::Config,
    cancel: &AtomicBool,
) -> Result<()> {
    let audio = pipeline::latest(root, m, Stage::Audio, None, None, cancel)?
        .context("No validated audio")?;
    let current = pipeline::latest(
        root,
        m,
        Stage::Transcript,
        Some(&audio.artifact.id),
        None,
        cancel,
    )?
    .context("No validated transcript")?;
    ensure!(
        current.artifact.id == expected_id,
        "Transcript changed. Reload review."
    );
    let report: crate::transcript_verification::Report =
        safety::read_json(&current.path.join("verification.json"))?;
    let receipt = report
        .attempts
        .get(attempt)
        .context("Unknown retry attempt")?;
    let name = receipt
        .srt
        .as_ref()
        .context("Retry has no validated subtitles")?;
    ensure!(
        current.artifact.files.contains_key(name),
        "Retry subtitles not in manifest"
    );
    let read = |name: &str| -> Result<String> {
        Ok(std::io::read_to_string(safety::open_artifact(
            &current.path.join(name),
        )?)?)
    };
    let (txt, srt) = crate::transcript_verification::select_candidate(
        &read("transcript.srt")?,
        &read(name)?,
        current.artifact.duration,
        receipt.start_ms,
        receipt.end_ms,
    )?;
    let style = serde_json::from_value(current.artifact.detail["punctuation_style"].clone())
        .unwrap_or_default();
    let (txt, srt) =
        crate::transcript_format::format(&txt, &srt, current.artifact.duration, style)?;
    let selection = serde_json::json!({
        "attempt": attempt, "candidate": name, "start_ms": receipt.start_ms,
        "end_ms": receipt.end_ms, "boundary_policy": "preserve crossing cues"
    });
    publish_transcript_edit(
        root,
        m,
        current,
        audio,
        (&txt, &srt),
        selection,
        config,
        cancel,
    )
}

pub(crate) fn save_transcript_edit_locked(
    root: &Path,
    m: &Media,
    expected_id: &str,
    srt: &str,
    config: &crate::config::Config,
    cancel: &AtomicBool,
) -> Result<()> {
    let audio = pipeline::latest(root, m, Stage::Audio, None, None, cancel)?
        .context("No validated audio")?;
    let current = pipeline::latest(
        root,
        m,
        Stage::Transcript,
        Some(&audio.artifact.id),
        None,
        cancel,
    )?
    .context("No validated transcript")?;
    ensure!(
        current.artifact.id == expected_id,
        "Transcript changed. Reload review."
    );
    let cues = crate::subtitles::cues(srt, current.artifact.duration)?;
    let mut txt = String::new();
    for cue in cues {
        txt.push_str(&cue.text);
        txt.push('\n');
    }
    crate::subtitles::validate(&txt, srt, current.artifact.duration)?;
    publish_transcript_edit(
        root,
        m,
        current,
        audio,
        (&txt, srt),
        serde_json::json!({"method": "manual edit"}),
        config,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn publish_transcript_edit(
    root: &Path,
    m: &Media,
    current: Saved,
    audio: Saved,
    (txt, srt): (&str, &str),
    mut selection: serde_json::Value,
    config: &crate::config::Config,
    cancel: &AtomicBool,
) -> Result<()> {
    use std::io::Write;
    safety::free(root, config.min_free_gib, 0)?;
    let output = safety::new_media_run(root, "transcripts", m)?;
    let mut names = Vec::new();
    let mut buffer = [0u8; 65536];
    for name in current.artifact.files.keys() {
        if matches!(
            name.as_str(),
            "transcript.txt" | "transcript.srt" | "manual-selection.json"
        ) {
            continue;
        }
        let mut input = safety::open_artifact(&current.path.join(name))?;
        let mut dest = safety::create_new(&output.join(name))?;
        loop {
            safety::check_cancel(cancel)?;
            safety::free(root, config.min_free_gib, 0)?;
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            dest.write_all(&buffer[..count])?;
        }
        dest.flush()?;
        names.push(name.as_str());
    }
    safety::write_new(&output.join("transcript.txt"), txt.as_bytes())?;
    safety::write_new(&output.join("transcript.srt"), srt.as_bytes())?;
    selection["previous_transcript_id"] = serde_json::json!(current.artifact.id);
    safety::json_new(&output.join("manual-selection.json"), &selection)?;
    names.extend(["transcript.txt", "transcript.srt", "manual-selection.json"]);
    let mut detail = current.artifact.detail.clone();
    detail["manual_selection"] = serde_json::json!(true);
    detail["verification_requires_review"] = serde_json::json!(true);
    pipeline::commit(
        root,
        output,
        m,
        Stage::Transcript,
        current.artifact.fingerprint,
        audio.artifact.id,
        current.artifact.duration,
        &names,
        detail,
        cancel,
    )?;
    Ok(())
}

pub struct FoodOcr {
    pub id: String,
    pub interval_ms: u64,
    pub cues: Vec<(u64, String)>,
}

impl FoodOcr {
    fn read(saved: &Saved, cancel: &AtomicBool) -> Result<Self> {
        let mut cues = Vec::new();
        crate::ocr::samples(saved, cancel, |sample| {
            if let Some(at) = sample.timestamp_ms.filter(|_| cues.len() < 3) {
                for line in sample.text.into_iter().filter(|line| line.score >= 0.8) {
                    let words = line.normalized.to_lowercase();
                    let words = words
                        .split(|c: char| !c.is_alphanumeric())
                        .filter(|word| !word.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let words = format!(" {words} ");
                    if [
                        " full recipe ",
                        " recipe below ",
                        " recipe in the caption ",
                        " recipe ingredients ",
                        " preheat the oven ",
                        " tablespoons of ",
                        " tablespoon of ",
                        " teaspoons of ",
                        " teaspoon of ",
                        " bake for ",
                        " food review ",
                        " tasting menu ",
                    ]
                    .iter()
                    .any(|phrase| words.contains(phrase))
                        && !cues.iter().any(|(_, text)| text == &line.label)
                    {
                        cues.push((at, line.label));
                        if cues.len() == 3 {
                            break;
                        }
                    }
                }
            }
            Ok(())
        })?;
        Ok(Self {
            id: saved.artifact.id.clone(),
            interval_ms: saved.artifact.detail["profile"]["sample_interval_ms"]
                .as_u64()
                .unwrap_or(1000),
            cues,
        })
    }
}

fn detected_music(saved: &Saved, cancel: &AtomicBool) -> Result<Option<Vec<MusicWindow>>> {
    let record: serde_json::Value = safety::read_json(&saved.path.join("classification.json"))?;
    if record["schema_version"].as_u64().unwrap_or_default() >= 2
        && record.get("music_windows").is_some()
    {
        return Ok(serde_json::from_value(record["music_windows"].clone())?);
    }
    let music = if saved.artifact.files.contains_key("sound-events.jsonl") {
        // Derive it from the validated events so older classifications work too.
        let file = safety::open_artifact(&saved.path.join("sound-events.jsonl"))?;
        let mut events = Vec::new();
        for line in BufReader::new(file).lines() {
            safety::check_cancel(cancel)?;
            let line = line?;
            let value: serde_json::Value = serde_json::from_str(&line)?;
            if value.get("classifier").is_none() && value.get("completed").is_none() {
                events.push(serde_json::from_value(value)?);
            }
        }
        Some(pipeline::music_windows(&events, saved.artifact.duration))
    } else {
        None
    };
    Ok(music)
}

pub fn inspect(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<ClassificationReview> {
    let classified = find_classification(root, m, cancel)?;
    let ocr = pipeline::latest(root, m, Stage::Ocr, None, None, cancel)?;
    let audio = pipeline::latest(root, m, Stage::Audio, None, None, cancel)?;
    let transcript = if let Some(audio) = &audio {
        pipeline::latest(
            root,
            m,
            Stage::Transcript,
            Some(&audio.artifact.id),
            None,
            cancel,
        )?
    } else {
        None
    };
    let vision = pipeline::latest(root, m, Stage::Vision, None, None, cancel)?;
    let saved = classified
        .as_ref()
        .or(ocr.as_ref())
        .or(transcript.as_ref())
        .or(vision.as_ref())
        .context("No validated classification, transcript, frame or OCR evidence")?;
    let primary_stage = if classified.is_some() {
        Stage::Classification
    } else if ocr.is_some() {
        Stage::Ocr
    } else if transcript.is_some() {
        Stage::Transcript
    } else {
        Stage::Vision
    };
    let (tags, music, classification) = if classified.is_some() {
        (
            classification_tags(saved)?,
            detected_music(saved, cancel)?,
            safety::read_json::<serde_json::Value>(&saved.path.join("classification.json"))?,
        )
    } else {
        (Vec::new(), None, serde_json::Value::Null)
    };
    let raw_preview = if saved.artifact.files.contains_key("sound-events.jsonl") {
        let file = safety::open_artifact(&saved.path.join("sound-events.jsonl"))?;
        BufReader::new(file)
            .lines()
            .take(201)
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                if index == 200 {
                    "Additional detections are in sound-events.jsonl.".into()
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        String::new()
    };
    let summary = if saved.artifact.files.contains_key("sound-summary.json") {
        safety::read_json::<serde_json::Value>(&saved.path.join("sound-summary.json"))?
    } else {
        serde_json::Value::Null
    };
    let original_srt = transcript
        .as_ref()
        .map(|item| preview(&item.path.join("transcript.srt")))
        .transpose()?;
    let transcript_file = |name: &str| -> Result<Option<String>> {
        transcript
            .as_ref()
            .filter(|item| item.artifact.files.contains_key(name))
            .map(|item| preview(&item.path.join(name)))
            .transpose()
    };
    let raw_srt = transcript_file("raw.srt")?;
    let editable_srt = if let Some(item) = &transcript {
        let file = safety::open_artifact(&item.path.join("transcript.srt"))?;
        if file.metadata()?.len() <= 2 * 1024 * 1024 {
            Some(std::io::read_to_string(file)?)
        } else {
            None
        }
    } else {
        None
    };
    let verification_json = transcript_file("verification.json")?;
    let comparison_audio = match (&audio, &transcript) {
        (Some(audio), Some(transcript))
            if transcript
                .artifact
                .files
                .contains_key("verification-enhanced.wav") =>
        {
            Some((
                audio.path.join("audio.wav"),
                transcript.path.join("verification-enhanced.wav"),
            ))
        }
        _ => None,
    };
    let mut alternatives = Vec::new();
    if let (Some(item), Some(_)) = (&transcript, &verification_json) {
        let report: crate::transcript_verification::Report =
            safety::read_json(&item.path.join("verification.json"))?;
        for (attempt, receipt) in report.attempts.iter().enumerate() {
            if let Some(name) = &receipt.srt {
                if item.artifact.files.contains_key(name) {
                    alternatives.push(TranscriptAlternative {
                        attempt,
                        start_ms: receipt.start_ms,
                        end_ms: receipt.end_ms,
                        srt: preview(&item.path.join(name))?,
                    });
                }
            }
        }
    }
    let mut transcript_versions = Vec::new();
    for version in pipeline::artifacts(root, m, Stage::Transcript)?
        .into_iter()
        .rev()
    {
        safety::check_cancel(cancel)?;
        let valid = pipeline::validate_saved(root, &version, cancel).is_ok();
        transcript_versions.push(TranscriptVersion {
            id: version.artifact.id,
            folder: version.path,
            valid,
        });
    }
    safety::check_cancel(cancel)?;
    let annotated_srt = ["transcript.annotated.srt", "transcript-with-music.srt"]
        .into_iter()
        .find(|name| saved.artifact.files.contains_key(*name))
        .map(|name| preview(&saved.path.join(name)))
        .transpose()?;
    Ok(ClassificationReview {
        semantic_issue: classification["semantic"]["issue"]
            .as_str()
            .map(str::to_owned),
        apparent_tone: classification["apparent_transcript_tone"]
            .as_str()
            .map(str::to_owned),
        folder: saved.path.clone(),
        raw_preview,
        summary: summary
            .get("sounds")
            .map(|sounds| serde_json::from_value(sounds.clone()))
            .transpose()?
            .unwrap_or_default(),
        analyzed_seconds: summary["coverage"]["analyzed_seconds"].as_f64(),
        duration: saved.artifact.duration,
        original_srt,
        editable_srt,
        primary_stage,
        raw_srt,
        verification_json,
        transcript_versions,
        transcript_id: transcript.as_ref().map(|item| item.artifact.id.clone()),
        alternatives,
        comparison_audio,
        annotated_srt,
        transcript_folder: transcript.as_ref().map(|item| item.path.clone()),
        history: history(root, m)?,

        sf_status: classification["sf_status"].as_bool(),
        sf_basis: classification["sf_basis"]
            .as_str()
            .or_else(|| classification["visual"]["sf_basis"].as_str())
            .map(str::to_owned),
        category: saved.artifact.detail["primary_category"]
            .as_str()
            .unwrap_or("Unknown")
            .into(),
        semantic_status: saved.artifact.detail["semantic_status"]
            .as_str()
            .unwrap_or("not run")
            .into(),
        id: saved.artifact.id.clone(),
        tags,
        music,
        image_metadata: classification
            .get("image_metadata")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?,
        image_ocr_id: ocr
            .as_ref()
            .filter(|_| m.is_still())
            .map(|run| run.artifact.id.clone()),
        image_text: if m.is_still() {
            ocr.as_ref()
                .map(|run| preview(&run.path.join("ocr.txt")))
                .transpose()?
        } else {
            None
        },
        food_ocr: ocr
            .as_ref()
            .filter(|_| !m.is_still())
            .map(|ocr| FoodOcr::read(ocr, cancel))
            .transpose()?,
    })
}

fn preview(path: &Path) -> Result<String> {
    let mut buffer = Vec::new();
    safety::open_artifact(path)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut buffer)?;
    if buffer.len() > 2 * 1024 * 1024 {
        buffer.truncate(2 * 1024 * 1024);
        return Ok(format!(
            "{}\n\nPreview limited to 2 MiB. Open the output folder for the full transcript.",
            String::from_utf8_lossy(&buffer)
        ));
    }
    Ok(String::from_utf8(buffer)?)
}

#[cfg(test)]
pub fn export_music_transcript(
    root: &Path,
    m: &Media,
    id: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let _lock = safety::lock_root(root)?;
    export_music_transcript_locked(root, m, id, cancel)
}
pub(crate) fn export_music_transcript_locked(
    root: &Path,
    m: &Media,
    id: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let saved = current_classification(root, m, cancel)?;
    ensure!(
        saved.artifact.id == id,
        "Classification changed; reload review before exporting"
    );
    if pipeline::MUSIC_TRANSCRIPT_FILES
        .iter()
        .all(|name| saved.artifact.files.contains_key(*name))
    {
        return Ok(saved.path);
    }
    let windows = detected_music(&saved, cancel)?.context("Sound analysis is required")?;
    ensure!(
        windows.iter().any(|w| w.evidence_count >= 2),
        "No sustained music to annotate"
    );
    let transcript = pipeline::artifacts(root, m, Stage::Transcript)?
        .into_iter()
        .find(|t| t.artifact.id == saved.artifact.parent)
        .context("Transcribe this recording and classify it again first")?;
    pipeline::validate_saved(root, &transcript, cancel)?;
    let dir = safety::new_media_run(root, "transcript-exports", m)?;
    ensure!(
        pipeline::write_music_transcript(&dir, &transcript, &windows)?,
        "No new music markers to export"
    );
    let files: std::collections::BTreeMap<_, _> = pipeline::MUSIC_TRANSCRIPT_FILES
        .into_iter()
        .map(|name| Ok((name, safety::hash_artifact(&dir.join(name), cancel)?)))
        .collect::<Result<_>>()?;
    safety::json_new(
        &dir.join("manifest.json"),
        &serde_json::json!({
            "key": m.key, "revision": m.revision,
            "transcript_id": transcript.artifact.id, "classification_id": id, "files": files,
        }),
    )?;
    Ok(dir)
}

#[cfg(test)]
pub fn save(
    root: &Path,
    m: &Media,
    id: &str,
    labels: &str,
    note: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    save_category(root, m, id, None, labels, note, cancel)
}
#[cfg(test)]
pub fn save_category(
    root: &Path,
    m: &Media,
    id: &str,
    category: Option<&str>,
    labels: &str,
    note: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let _lock = safety::lock_root(root)?;
    save_category_locked(root, m, (id, None), category, labels, note, cancel)
}
pub(crate) fn save_category_locked(
    root: &Path,
    m: &Media,
    (id, ocr_id): (&str, Option<&str>),
    category: Option<&str>,
    labels: &str,
    note: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    ensure!(
        category.is_none_or(|c| crate::classification::CATEGORIES.contains(&c)
            || crate::classification::LEGACY_CATEGORIES.contains(&c)),
        "Invalid review category"
    );
    let mut seen = BTreeSet::new();
    let mut clean = vec![];
    for label in labels.lines().map(str::trim).filter(|s| !s.is_empty()) {
        ensure!(
            label.chars().count() <= 100 && !label.chars().any(char::is_control),
            "Invalid label"
        );
        if seen.insert(label.to_lowercase()) {
            clean.push(label.to_owned());
        }
    }
    ensure!(
        clean.len() <= 100 && note.len() <= 16000,
        "Review exceeds limits"
    );
    let record = Review {
        key: m.key.clone(),
        revision: m.revision.clone(),
        classification_id: id.into(),
        ocr_id: ocr_id.map(str::to_owned),
        category: category.map(str::to_owned),
        labels: clean,
        note: note.into(),
        approved: true,
    };
    save_record(root, m, &record, cancel)
}

#[cfg(test)]
pub fn reject(
    root: &Path,
    m: &Media,
    id: &str,
    note: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let _lock = safety::lock_root(root)?;
    reject_locked(root, m, id, note, cancel)
}
pub(crate) fn reject_locked(
    root: &Path,
    m: &Media,
    id: &str,
    note: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    ensure!(note.len() <= 16000, "Review exceeds limits");
    save_record(
        root,
        m,
        &Review {
            key: m.key.clone(),
            revision: m.revision.clone(),
            classification_id: id.into(),
            ocr_id: None,
            category: None,
            labels: Vec::new(),
            note: note.into(),
            approved: false,
        },
        cancel,
    )
}

fn save_record(root: &Path, m: &Media, record: &Review, cancel: &AtomicBool) -> Result<PathBuf> {
    let classified = find_classification(root, m, cancel)?;
    let ocr = if classified.is_none() || record.ocr_id.is_some() {
        pipeline::latest(root, m, Stage::Ocr, None, None, cancel)?
    } else {
        None
    };
    ensure!(
        classified
            .as_ref()
            .or(ocr.as_ref())
            .is_some_and(|current| current.artifact.id == record.classification_id),
        "Review source changed. Reload review before saving."
    );
    ensure!(
        record
            .ocr_id
            .as_ref()
            .is_none_or(|id| ocr.as_ref().is_some_and(|run| &run.artifact.id == id)),
        "OCR changed. Reload review before saving."
    );
    let p = safety::new_run(root, "reviews", &m.key)?.join("review.json");
    safety::json_new(&p, record)?;
    Ok(p)
}
pub fn latest(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Review> {
    let classified = find_classification(root, m, cancel)?;
    let ocr = pipeline::latest(root, m, Stage::Ocr, None, None, cancel)?;
    let record = history(root, m)?
        .into_iter()
        .find(|r| {
            matches_source(
                r,
                m,
                classified.as_ref().map(|run| run.artifact.id.as_str()),
                ocr.as_ref().map(|run| run.artifact.id.as_str()),
            )
        })
        .context("No current approved review; load and save classification review first")?;
    ensure!(
        record.approved,
        "Latest review rejected this classification"
    );
    Ok(record)
}

pub fn matches_source(
    record: &Review,
    m: &Media,
    classification: Option<&str>,
    ocr: Option<&str>,
) -> bool {
    record.key == m.key
        && record.revision == m.revision
        && [classification, ocr].contains(&Some(record.classification_id.as_str()))
        && record.ocr_id.as_deref().is_none_or(|id| ocr == Some(id))
}

pub fn history(root: &Path, m: &Media) -> Result<Vec<Review>> {
    safety::validate_media(m)?;
    let Some(parent) = safety::existing_dir(root, &Path::new("reviews").join(&m.key))? else {
        return Ok(Vec::new());
    };
    let mut entries = std::fs::read_dir(parent)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.file_name()));
    let mut history = Vec::new();
    for e in entries.into_iter().rev() {
        if !e.file_type()?.is_dir() {
            continue;
        }
        let p = e.path().join("review.json");
        if let Ok(record) = safety::read_json::<Review>(&p) {
            if record.key == m.key {
                history.push(record);
            }
        }
    }
    Ok(history)
}
