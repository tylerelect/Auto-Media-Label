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
    #[serde(default)]
    pub timestamp_ms: u64,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct End {
    pub attempt: String,
    pub state: String,
    pub detail: String,
    #[serde(default)]
    pub timestamp_ms: u64,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<serde_json::Value>,
}
pub struct Attempt {
    path: PathBuf,
    id: String,
    media_key: String,
    stage: String,
    start: std::time::Instant,
    storage: Result<crate::storage_observation::Snapshot>,
}

/// Append-only diagnostic context associated with one stage attempt.
#[derive(Serialize, Deserialize)]
pub struct Event {
    pub timestamp_ms: u64,
    pub attempt: String,
    pub media_key: String,
    pub stage: String,
    pub level: String,
    pub detail: String,
    pub backend: Option<String>,
    pub progress: Option<f32>,
}

fn timestamp_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis().min(u128::from(u64::MAX)) as u64)
}

/// Preserve diagnostic text while stripping credential headers and URL query,
/// fragment and user information. Never pass raw secret-bearing config here.
pub fn redact_detail(detail: &str) -> String {
    detail
        .lines()
        .map(|line| {
            let folded = line.to_ascii_lowercase();
            if [
                "authorization:",
                "proxy-authorization:",
                "cookie:",
                "set-cookie:",
                "password=",
                "token=",
            ]
            .iter()
            .any(|key| folded.contains(key))
            {
                return "[redacted credential-bearing line]".to_owned();
            }
            line.split_inclusive(char::is_whitespace)
                .map(|part| {
                    let word = part.trim_end_matches(char::is_whitespace);
                    let suffix = &part[word.len()..];
                    if word.contains("://") {
                        if let Ok(mut url) = reqwest::Url::parse(word) {
                            let _ = url.set_username("");
                            let _ = url.set_password(None);
                            url.set_query(None);
                            url.set_fragment(None);
                            return format!("{url}{suffix}");
                        }
                        return format!("[redacted URL]{suffix}");
                    }
                    part.to_owned()
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod redaction_tests {
    #[test]
    fn sensitive_headers_and_url_credentials_are_not_persisted() {
        let input = "File  words remain\nAuthorization: Bearer abc\nread https://user:pass@example.org/originals/a.mp4?token=secret";
        let redacted = super::redact_detail(input);
        assert!(redacted.starts_with("File  words remain\n"));
        for credential in ["Bearer abc", "user:pass", "secret"] {
            assert!(!redacted.contains(credential));
        }
        assert_eq!(
            super::redact_detail("read https://example.org/a.mp4?x=123#internal"),
            "read https://example.org/a.mp4"
        );
    }
}
impl Attempt {
    /// Persist progress or backend diagnostics alongside the attempt receipt.
    pub fn event(
        &self,
        level: &str,
        detail: &str,
        backend: Option<&str>,
        progress: Option<f32>,
    ) -> Result<()> {
        ensure!(
            ["info", "warning", "error", "debug"].contains(&level),
            "Invalid event level"
        );
        ensure!(
            progress.is_none_or(|p| p.is_finite() && (0.0..=1.0).contains(&p)),
            "Invalid event progress"
        );
        let dir = safety::new_run(&self.path, "events", "entries")?;
        safety::json_new(
            &dir.join("event.json"),
            &Event {
                timestamp_ms: timestamp_ms(),
                attempt: self.id.clone(),
                media_key: self.media_key.clone(),
                stage: self.stage.clone(),
                level: level.into(),
                detail: redact_detail(detail),
                backend: backend.map(redact_detail),
                progress,
            },
        )
    }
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
                timestamp_ms: timestamp_ms(),
            },
        )?;
        let storage = crate::storage_observation::Snapshot::capture(root, media, stage);
        Ok(Self {
            path,
            id,
            media_key: media.key.clone(),
            stage: stage.to_owned(),
            start: std::time::Instant::now(),
            storage,
        })
    }
    #[cfg(test)]
    pub fn finish(self, state: &str, detail: &str) -> Result<()> {
        self.finish_inner(state, detail, None)
    }
    pub fn finish_observed(
        self,
        state: &str,
        detail: &str,
        totals: &std::sync::Mutex<crate::storage_observation::Totals>,
    ) -> Result<()> {
        self.finish_inner(state, detail, Some(totals))
    }
    fn finish_inner(
        self,
        state: &str,
        detail: &str,
        totals: Option<&std::sync::Mutex<crate::storage_observation::Totals>>,
    ) -> Result<()> {
        ensure!(
            ["validated", "failed", "cancelled", "no_audio"].contains(&state),
            "Invalid terminal job state"
        );
        // Storage observations are supplemental. They do not alter the meaning
        // of a validated result or turn unknown measurements into zero bytes.
        let measured = if state == "cancelled" {
            Err(anyhow::anyhow!(
                "Skipped on cancellation; retained bytes unknown"
            ))
        } else {
            self.storage.and_then(|snapshot| snapshot.finish())
        };
        let observation = match &measured {
            Ok(value) => {
                serde_json::json!({"status":"measured", "scope":"new stage and cache runs; retained files only", "measurement":value})
            }
            Err(error) => serde_json::json!({"status":"unavailable", "reason":error.to_string()}),
        };
        safety::json_new(
            &self.path.join("end.json"),
            &End {
                attempt: self.id,
                state: state.into(),
                detail: redact_detail(detail),
                timestamp_ms: timestamp_ms(),
                elapsed_ms: self.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                storage: Some(observation),
            },
        )?;
        if let Some(totals) = totals {
            totals
                .lock()
                .map_err(|_| anyhow::anyhow!("Storage observation lock poisoned"))?
                .record(&self.stage, measured.as_ref().ok());
        }
        Ok(())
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
