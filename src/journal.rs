//! Append-only job receipts. A start without an end is an interrupted attempt, never success.
use crate::{safety, webdav::Media};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
#[derive(Debug, Serialize, Deserialize)]
pub struct Start {
    pub attempt: String,
    pub media: Media,
    pub stage: String,
    pub force: bool,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct End {
    pub attempt: String,
    pub state: String,
    pub detail: String,
}
pub struct Attempt {
    path: PathBuf,
    id: String,
}
impl Attempt {
    pub fn begin(root: &Path, media: &Media, stage: &str, force: bool) -> Result<Self> {
        let path = safety::new_run(root, "jobs", &media.key)?;
        let id = path.file_name().unwrap().to_string_lossy().into_owned();
        safety::json_new(
            &path.join("start.json"),
            &Start {
                attempt: id.clone(),
                media: media.clone(),
                stage: stage.into(),
                force,
            },
        )?;
        Ok(Self { path, id })
    }
    pub fn finish(self, state: &str, detail: &str) -> Result<()> {
        ensure!(
            ["validated", "failed", "cancelled", "no_audio"].contains(&state),
            "Invalid terminal job state"
        );
        safety::json_new(
            &self.path.join("end.json"),
            &End {
                attempt: self.id,
                state: state.into(),
                detail: detail.into(),
            },
        )
    }
}
pub fn report(root: &Path) -> Result<BTreeMap<String, usize>> {
    let mut counts = BTreeMap::new();
    let base = root.join("jobs");
    if !base.exists() {
        return Ok(counts);
    }
    ensure!(
        fs::symlink_metadata(&base)?.is_dir()
            && !fs::symlink_metadata(&base)?.file_type().is_symlink(),
        "Unsafe job root"
    );
    for key in fs::read_dir(base)? {
        let key = key?;
        if !key.file_type()?.is_dir() {
            continue;
        }
        for a in fs::read_dir(key.path())? {
            let a = a?;
            if !a.file_type()?.is_dir() {
                continue;
            }
            let p = a.path();
            let state = match safety::read_json::<Start>(&p.join("start.json")) {
                Ok(s) if s.attempt.as_str() == a.file_name().to_string_lossy().as_ref() => {
                    match safety::read_json::<End>(&p.join("end.json")) {
                        Ok(e)
                            if e.attempt == s.attempt
                                && ["validated", "failed", "cancelled", "no_audio"]
                                    .contains(&e.state.as_str()) =>
                        {
                            e.state
                        }
                        _ => "interrupted_or_invalid".into(),
                    }
                }
                _ => "interrupted_or_invalid".into(),
            };
            *counts.entry(state).or_insert(0) += 1;
        }
    }
    Ok(counts)
}
pub fn known_no_audio(root: &Path, m: &Media) -> Result<bool> {
    safety::validate_media(m)?;
    let Some(parent) = safety::existing_dir(root, &Path::new("jobs").join(&m.key))? else {
        return Ok(false);
    };
    for e in fs::read_dir(parent)? {
        let e = e?;
        if !e.file_type()?.is_dir() {
            continue;
        }
        let p = e.path();
        if let (Ok(s), Ok(end)) = (
            safety::read_json::<Start>(&p.join("start.json")),
            safety::read_json::<End>(&p.join("end.json")),
        ) {
            if s.media.key == m.key
                && s.media.revision == m.revision
                && s.stage == "audio"
                && s.attempt == end.attempt
                && e.file_name().to_str() == Some(s.attempt.as_str())
                && end.state == "no_audio"
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
