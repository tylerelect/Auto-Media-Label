//! Local review records are immutable. They never alter generated classification or PhotoPrism.
use crate::{
    pipeline::{self, Stage, Tag},
    safety,
    webdav::Media,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Review {
    pub key: String,
    pub revision: String,
    pub classification_id: String,
    pub labels: Vec<String>,
    pub note: String,
}
pub fn suggestions(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<(String, Vec<Tag>)> {
    let audio = pipeline::artifacts(root, m, Stage::Audio)?
        .pop()
        .context("No current audio artifact")?;
    pipeline::validate_saved(root, &audio, cancel)?;
    let transcript = pipeline::artifacts(root, m, Stage::Transcript)?
        .into_iter()
        .rev()
        .find(|t| t.artifact.parent == audio.artifact.id);
    if let Some(t) = &transcript {
        pipeline::validate_saved(root, t, cancel)?;
    }
    let parent = transcript
        .as_ref()
        .map(|t| t.artifact.id.as_str())
        .unwrap_or(audio.artifact.id.as_str());
    let s = pipeline::artifacts(root, m, Stage::Classification)?
        .into_iter()
        .rev()
        .find(|k| k.artifact.parent == parent)
        .context("No current classification to review; classify current audio/transcript first")?;
    pipeline::validate_saved(root, &s, cancel)?;
    let v: serde_json::Value = safety::read_json(&s.path.join("classification.json"))?;
    let tags = serde_json::from_value(v["tags"].clone())?;
    Ok((s.artifact.id, tags))
}
pub fn save(
    root: &Path,
    m: &Media,
    id: &str,
    labels: &str,
    note: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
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
