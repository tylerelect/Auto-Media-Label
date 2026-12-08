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
    let parent = transcript
        .as_ref()
        .or(audio.as_ref())
        .or(vision.as_ref())
        .context("Extract audio or analyze frames first")?;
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
            return Ok(s);
        }
    }
    safety::check_cancel(cancel)?;
    anyhow::bail!(
        "No validated classification for the latest audio, transcript or frames; classify again"
    )
}

fn classification_tags(saved: &Saved) -> Result<Vec<Tag>> {
    let v: serde_json::Value = safety::read_json(&saved.path.join("classification.json"))?;
    Ok(serde_json::from_value(v["tags"].clone())?)
}

pub fn suggestions(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<(String, Vec<Tag>)> {
    let saved = current_classification(root, m, cancel)?;
    let tags = classification_tags(&saved)?;
    Ok((saved.artifact.id, tags))
}

pub struct ClassificationReview {
    pub id: String,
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
    pub annotated_srt: Option<String>,
    pub transcript_folder: Option<PathBuf>,
    pub history: Vec<Review>,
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
    let saved = current_classification(root, m, cancel)?;
    let tags = classification_tags(&saved)?;
    let music = detected_music(&saved, cancel)?;
    let classification: serde_json::Value =
        safety::read_json(&saved.path.join("classification.json"))?;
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
    let transcript = pipeline::artifacts(root, m, Stage::Transcript)?
        .into_iter()
        .find(|item| item.artifact.id == saved.artifact.parent);
    let original_srt = transcript
        .as_ref()
        .map(|item| preview(&item.path.join("transcript.srt")))
        .transpose()?;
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
        folder: saved.path,
        raw_preview,
        summary: summary
            .get("sounds")
            .map(|sounds| serde_json::from_value(sounds.clone()))
            .transpose()?
            .unwrap_or_default(),
        analyzed_seconds: summary["coverage"]["analyzed_seconds"].as_f64(),
        duration: saved.artifact.duration,
        original_srt,
        annotated_srt,
        transcript_folder: transcript.map(|item| item.path),
        history: history(root, m)?,

        sf_status: classification["sf_status"].as_bool(),
        sf_basis: classification["visual"]["sf_basis"]
            .as_str()
            .map(str::to_owned),
        category: saved.artifact.detail["primary_category"]
            .as_str()
            .unwrap_or("Unknown")
            .into(),
        semantic_status: saved.artifact.detail["semantic_status"]
            .as_str()
            .unwrap_or("unavailable")
            .into(),
        id: saved.artifact.id,
        tags,
        music,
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
    save_category_locked(root, m, id, category, labels, note, cancel)
}
pub(crate) fn save_category_locked(
    root: &Path,
    m: &Media,
    id: &str,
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
            category: None,
            labels: Vec::new(),
            note: note.into(),
            approved: false,
        },
        cancel,
    )
}

fn save_record(root: &Path, m: &Media, record: &Review, cancel: &AtomicBool) -> Result<PathBuf> {
    let current = current_classification(root, m, cancel)?;
    ensure!(
        current.artifact.id == record.classification_id,
        "Classification changed; reload review before saving"
    );
    let p = safety::new_run(root, "reviews", &m.key)?.join("review.json");
    safety::json_new(&p, record)?;
    Ok(p)
}
pub fn latest(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Review> {
    let (current, _) = suggestions(root, m, cancel)?;
    let record = history(root, m)?
        .into_iter()
        .find(|r| r.revision == m.revision && r.classification_id == current)
        .context("No current approved review; load and save classification review first")?;
    ensure!(
        record.approved,
        "Latest review rejected this classification"
    );
    Ok(record)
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
