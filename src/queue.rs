//! Immutable batch plans and completion markers. Resume retains the resolved stage list and never silently schedules duplicate stages.

use crate::{config::Config, pipeline::Stage, safety, webdav::Media};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Plan {
    config_hash: String,
    force: bool,
    stages: Vec<Stage>,
    #[serde(default)]
    explicit_vision: bool,
    items: Vec<Media>,
}

pub struct Batch {
    directory: PathBuf,
    plan: Plan,
}

fn config_hash(config: &Config) -> Result<String> {
    // Preserve pre-v0.4 queue fingerprints when the new option is disabled.
    let encoded = serde_json::to_string(config)?;
    let encoded = if config.include_required_wav {
        encoded
    } else {
        encoded.replacen("\"include_required_wav\":false,", "", 1)
    };
    let encoded = if config.auto_ocr {
        encoded
    } else {
        encoded.replacen("\"auto_ocr\":false,", "", 1)
    };
    Ok(safety::hash_bytes(encoded.as_bytes()))
}

impl Batch {
    pub fn schedule(
        root: &Path,
        config: &Config,
        force: bool,
        stages: &[Stage],
        media: &[&Media],
    ) -> Result<Self> {
        let directory = safety::new_run(root, "queue", "batches")?;
        let plan = Plan {
            config_hash: config_hash(config)?,
            force,
            stages: stages.to_vec(),
            explicit_vision: true,
            items: media.iter().map(|m| (*m).clone()).collect(),
        };
        safety::json_new(&directory.join("batch.json"), &plan)?;
        Ok(Self { directory, plan })
    }

    pub fn resume(root: &Path, config: &Config, media: &[Media]) -> Result<Self> {
        let base =
            safety::existing_dir(root, Path::new("queue/batches"))?.context("No saved batches")?;
        let requested_hash = config_hash(config)?;
        let mut candidates = fs::read_dir(base)?.collect::<std::io::Result<Vec<_>>>()?;
        candidates.sort_by_key(|entry| {
            (
                entry
                    .file_type()
                    .ok()
                    .filter(|kind| kind.is_dir())
                    .and_then(|_| fs::metadata(entry.path().join("batch.json")).ok())
                    .and_then(|meta| meta.modified().ok()),
                entry.file_name(),
            )
        });
        for entry in candidates.into_iter().rev() {
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let directory = entry.path();
            let Ok(plan) = safety::read_json::<Plan>(&directory.join("batch.json")) else {
                continue;
            };
            if plan.config_hash != requested_hash {
                continue;
            }
            let mut batch = Self { directory, plan };
            if !batch.plan.explicit_vision
                && config.auto_vision
                && !batch.plan.stages.contains(&Stage::Vision)
            {
                if let Some(classify) = batch
                    .plan
                    .stages
                    .iter()
                    .position(|stage| *stage == Stage::Classification)
                {
                    batch.plan.stages.insert(classify, Stage::Vision);
                }
            }
            // Reject duplicate stages instead of accidentally scheduling an extra forced run.
            ensure!(
                batch
                    .plan
                    .stages
                    .iter()
                    .enumerate()
                    .all(|(i, stage)| !batch.plan.stages[..i].contains(stage)),
                "Saved batch has duplicate stages; start a new batch"
            );
            let remaining = batch
                .plan
                .items
                .iter()
                .filter(|item| !batch.completed(item))
                .cloned()
                .collect::<Vec<_>>();
            if remaining.is_empty() {
                continue;
            }
            batch.plan.items = remaining.into_iter().map(|item| {
                safety::validate_media(&item)?;
                media.iter().find(|m| m.key == item.key && m.revision == item.revision)
                    .cloned().with_context(|| format!("Queued source '{}' changed or is missing. Rescan and start a new batch.", item.relative))
            }).collect::<Result<_>>()?;
            return Ok(batch);
        }
        anyhow::bail!("No unfinished batches with the current settings. Previous batches remain in queue history.");
    }

    pub fn stages(&self) -> &[Stage] {
        &self.plan.stages
    }
    pub fn items(&self) -> &[Media] {
        &self.plan.items
    }
    pub fn force(&self) -> bool {
        self.plan.force
    }

    fn completed(&self, media: &Media) -> bool {
        let rel = Path::new("finished").join(&media.key);
        let Ok(Some(parent)) = safety::existing_dir(&self.directory, &rel) else {
            return false;
        };
        let Ok(entries) = fs::read_dir(parent) else {
            return false;
        };
        entries.filter_map(|entry| entry.ok()).any(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && safety::read_json::<String>(&entry.path().join("revision.json"))
                    .is_ok_and(|revision| revision == media.revision)
        })
    }

    pub fn finish(&self, media: &Media) -> Result<()> {
        safety::validate_media(media)?;
        ensure!(
            !self.completed(media),
            "Video already completed in this batch"
        );
        let attempt = safety::new_run(&self.directory, "finished", &media.key)?;
        safety::json_new(&attempt.join("revision.json"), &media.revision)
    }
}
