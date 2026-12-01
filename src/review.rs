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
    io::{BufRead, BufReader},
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
}
fn current_classification(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Saved> {
    let audio = pipeline::artifacts(root, m, Stage::Audio)?.pop();
    let vision = pipeline::artifacts(root, m, Stage::Vision)?.pop();
    if let Some(audio) = &audio {
        pipeline::validate_saved(root, audio, cancel)?;
    }
    if let Some(vision) = &vision {
        pipeline::validate_saved(root, vision, cancel)?;
    }
    let transcript = if let Some(audio) = &audio {
        pipeline::artifacts(root, m, Stage::Transcript)?
            .into_iter()
            .rev()
            .find(|t| t.artifact.parent == audio.artifact.id)
    } else {
        None
    };
    if let Some(t) = &transcript {
        pipeline::validate_saved(root, t, cancel)?;
    }
    let parent = transcript
        .as_ref()
        .or(audio.as_ref())
        .or(vision.as_ref())
        .context("Extract audio or analyze frames first")?;
    let s = pipeline::artifacts(root, m, Stage::Classification)?
        .into_iter()
        .rev()
        .find(|k| {
            k.artifact.parent == parent.artifact.id
                && k.artifact.detail["vision_id"].as_str()
                    == vision.as_ref().map(|v| v.artifact.id.as_str())
        })
        .context("Classify the latest audio, transcript or frames before review")?;
    pipeline::validate_saved(root, &s, cancel)?;
    Ok(s)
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
    pub sf_status: Option<bool>,
    pub sf_basis: Option<String>,
}

fn detected_music(saved: &Saved, cancel: &AtomicBool) -> Result<Option<Vec<MusicWindow>>> {
    let music = if saved.artifact.files.contains_key("sound-events.jsonl") {
        // Derive it from the validated events so older classifications work too.
        let file = safety::open_artifact(&saved.path.join("sound-events.jsonl"))?;
        let mut events = Vec::new();
        for line in BufReader::new(file).lines() {
            safety::check_cancel(cancel)?;
            let line = line?;
            if line != r#"{"completed":true}"# {
                events.push(serde_json::from_str(&line)?);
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
    Ok(ClassificationReview {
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

pub fn export_music_transcript(
    root: &Path,
    m: &Media,
    id: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let _lock = safety::lock_root(root)?;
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
    let dir = safety::new_run(root, "transcript-exports", &m.key)?;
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
pub fn save_category(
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
    let _lock = safety::lock_root(root)?;
    let (current, _) = suggestions(root, m, cancel)?;
    ensure!(
        current == id,
        "Classification changed; reload review before saving"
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
    };
    let p = safety::new_run(root, "reviews", &m.key)?.join("review.json");
    safety::json_new(&p, &record)?;
    Ok(p)
}
pub fn latest(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Review> {
    let (current, _) = suggestions(root, m, cancel)?;
    let parent = root.join("reviews").join(&m.key);
    ensure!(
        !std::fs::symlink_metadata(&parent)?.file_type().is_symlink(),
        "Unsafe review history"
    );
    let mut entries = std::fs::read_dir(parent)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.file_name()));
    for e in entries.into_iter().rev() {
        if !e.file_type()?.is_dir() {
            continue;
        }
        let p = e.path().join("review.json");
        if !p.exists() {
            continue;
        }
        let r: Review = safety::read_json(&p)?;
        if r.key == m.key && r.revision == m.revision && r.classification_id == current {
            return Ok(r);
        }
    }
    anyhow::bail!("No current approved review; load and save classification review first")
}
