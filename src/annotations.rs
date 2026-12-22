//! User bookmarks and notes are immutable and scoped to a source revision.
use crate::{safety, webdav::Media};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Serialize, Deserialize)]
pub struct Annotation {
    pub key: String,
    pub revision: String,
    pub time_ms: u64,
    pub text: String,
}

pub fn list(root: &Path, media: &Media) -> Result<Vec<Annotation>> {
    safety::validate_media(media)?;
    let Some(dir) = safety::existing_dir(root, &Path::new("annotations").join(&media.key))? else {
        return Ok(Vec::new());
    };
    let mut records = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path().join("annotation.json");
        if path.is_file() {
            let record: Annotation = safety::read_json(&path)?;
            if record.key == media.key && record.revision == media.revision {
                records.push(record);
            }
        }
    }
    records.sort_by(|a, b| (a.time_ms, &a.text).cmp(&(b.time_ms, &b.text)));
    Ok(records)
}

/// Caller holds the configured output lock.
pub fn save(root: &Path, media: &Media, time_ms: u64, duration: f64, text: &str) -> Result<()> {
    safety::validate_media(media)?;
    ensure!(
        duration.is_finite() && duration > 0. && (time_ms as f64) < duration * 1000.,
        "Annotation timestamp outside video"
    );
    let text = text.trim();
    ensure!(
        !text.is_empty() && text.len() <= 16000 && !text.contains('\0'),
        "Enter a note or bookmark title"
    );
    let dir = safety::new_run(root, "annotations", &media.key)?;
    safety::json_new(
        &dir.join("annotation.json"),
        &Annotation {
            key: media.key.clone(),
            revision: media.revision.clone(),
            time_ms,
            text: text.into(),
        },
    )
}
