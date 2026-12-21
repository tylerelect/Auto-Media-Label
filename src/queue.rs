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

pub fn resume_pool(
    volumes: &[crate::storage_pool::Volume],
    config: &Config,
    media: &[Media],
) -> Result<(crate::storage_pool::Volume, Batch)> {
    if volumes.len() == 1 {
        return Ok((
            volumes[0].clone(),
            Batch::resume(&volumes[0].root, config, media)?,
        ));
    }
    let mut candidates = Vec::new();
    for volume in volumes {
        match Batch::resume(&volume.root, config, media) {
            Ok(batch) => {
                let time = fs::metadata(batch.directory.join("batch.json"))?.modified()?;
                candidates.push((time, volume.clone(), batch));
            }
            Err(error)
                if error.to_string().starts_with("No saved batches")
                    || error.to_string().starts_with("No unfinished batches") =>
            {
                ()
            }
            Err(error) => return Err(error),
        }
    }
    let (_, volume, batch) = candidates
        .into_iter()
        .max_by_key(|(time, _, _)| *time)
        .context("No unfinished batches on connected output folders")?;
    Ok((volume, batch))
}

fn config_hash(config: &Config) -> Result<String> {
    // Preserve pre-v0.4 queue fingerprints when the new option is disabled.
    // Root binding and the new job write allowance are safety controls, not
    // processing settings. A legitimate rebind or changed allowance should not
    // invalidate an existing queue. The configured root is still fingerprinted.
    let mut fingerprint_config = config.clone();
    fingerprint_config.output_identity = None;
    fingerprint_config.overflow_outputs.clear();
    fingerprint_config.max_job_mib = 0;
    fingerprint_config.ocr_rules = crate::ocr_policy::defaults();
    fingerprint_config.thermal_policy = crate::thermal::Policy::default();
    let encoded = serde_json::to_string(&fingerprint_config)?;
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
    let encoded = if config.sample_interval_ms == 1000 {
        encoded.replacen("\"sample_interval_ms\":1000,", "", 1)
    } else {
        encoded
    };
    let encoded = if config.max_artifact_mib == 0 {
        encoded.replacen("\"max_artifact_mib\":0,", "", 1)
    } else {
        encoded
    };
    let encoded = if !config.ocr_file_extraction {
        encoded.replacen("\"ocr_file_extraction\":false,", "", 1)
    } else {
        encoded
    };
    let encoded = if !config.ocr_keep_screenshots {
        encoded.replacen("\"ocr_keep_screenshots\":false,", "", 1)
    } else {
        encoded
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
        ensure!(
            media
                .iter()
                .all(|m| stages.iter().any(|s| s.applies_to(m.kind))),
            "A queued item has no applicable stage"
        );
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
            crate::stage_plan::canonicalize(&mut batch.plan.stages);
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
                media.iter().find(|m| m.key == item.key && m.revision == item.revision && m.kind == item.kind)
                    .cloned().with_context(|| format!("Queued source '{}' changed or is missing. Rescan and start a new batch.", item.relative))
            }).collect::<Result<_>>()?;
            return Ok(batch);
        }
        anyhow::bail!("No unfinished batches with the current settings. Previous batches remain in queue history.");
    }

    pub fn record_preflight(
        &self,
        config: &Config,
        free: u64,
        stages: &[Stage],
        force: bool,
        planned: &[(String, String, crate::storage_plan::Input)],
        forecast: &crate::storage_plan::Forecast,
    ) -> Result<PathBuf> {
        let path = safety::new_run(&self.directory, "storage-plans", "invocations")?;
        #[derive(Serialize)]
        struct Receipt<'a> {
            schema: u8,
            config_hash: String,
            stages: &'a [Stage],
            force: bool,
            scope: &'static str,
            free_bytes_before: u64,
            reserve_gib: u64,
            max_job_mib: u64,
            max_artifact_mib: u64,
            allowance_remaining_bytes: Option<String>,
            items: &'a [(String, String, crate::storage_plan::Input)],
            forecast: &'a crate::storage_plan::Forecast,
        }
        safety::json_new(
            &path.join("forecast.json"),
            &Receipt {
                schema: 1,
                config_hash: config_hash(config)?,
                stages,
                force,
                scope: "metadata-only candidates; not an allocation guarantee",
                free_bytes_before: free,
                reserve_gib: config.min_free_gib,
                max_job_mib: config.max_job_mib,
                max_artifact_mib: config.max_artifact_mib,
                allowance_remaining_bytes: crate::storage_plan::allowance_remaining(config, free)
                    .map(|n| n.to_string()),
                items: planned,
                forecast,
            },
        )?;
        Ok(path)
    }
    pub fn record_preflight_end(
        &self,
        path: &Path,
        free: Option<u64>,
        budget: Option<(u64, u64)>,
        retained: &crate::storage_observation::Totals,
        finished: usize,
        errors: usize,
        cancelled: bool,
        paused: bool,
    ) -> Result<()> {
        ensure!(
            path.starts_with(self.directory.join("storage-plans")),
            "Storage receipt outside batch"
        );
        safety::json_new(
            &path.join("observed.json"),
            &serde_json::json!({
                "schema": 1, "free_bytes_after": free, "budget_charged_and_limit_bytes": budget,
                "scope": "volume free space and lowest sampled free space are not exclusive job consumption or an exact scratch peak; budget includes reservations; retained totals cover only terminal receipts successfully written in this invocation, not scratch or index/log/receipt overhead",
                "retained": retained,
                "finished": finished, "errors": errors, "cancelled": cancelled, "paused": paused,
            }),
        )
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

#[cfg(test)]
mod new_safety_compatibility_tests {
    use super::*;
    #[test]
    fn advisory_and_budget_settings_do_not_change_queue_identity() {
        let original = Config::default();
        let mut c = original.clone();
        c.max_job_mib = 100;
        c.ocr_rules[0].interval_ms = 1234;
        c.output_identity = Some(safety::OutputIdentity {
            canonical_path: PathBuf::from("/synthetic"),
            device: "1".into(),
            inode: "2".into(),
        });
        assert_eq!(config_hash(&original).unwrap(), config_hash(&c).unwrap());
    }
}
