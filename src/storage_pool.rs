//! Explicitly registered output folders. A mount is eligible only while its
//! saved identity still matches. Each processing unit keeps one output root.
use crate::{config::Config, safety, webdav::Media, Stage};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Destination {
    pub output: String,
    pub require_smb: bool,
    pub identity: safety::OutputIdentity,
}

#[derive(Clone)]
pub struct Volume {
    pub config: Config,
    pub root: PathBuf,
    pub free: u64,
}

pub fn configurations(c: &Config) -> Vec<Config> {
    let mut result = vec![c.clone()];
    result.extend(c.overflow_outputs.iter().map(|entry| {
        let mut config = c.clone();
        config.output = entry.output.clone();
        config.output_require_smb = entry.require_smb;
        config.output_identity = Some(entry.identity.clone());
        config
    }));
    result
}

pub fn register(c: &Config, output: String, require_smb: bool) -> Result<Destination> {
    let mut candidate = c.clone();
    candidate.output = output;
    candidate.output_require_smb = require_smb;
    candidate.output_identity = None;
    let root = crate::unbound_root(&candidate)?;
    for other in configurations(c) {
        let path = other
            .output_identity
            .as_ref()
            .map(|id| id.canonical_path.clone())
            .unwrap_or_else(|| PathBuf::from(&other.output));
        ensure!(
            !root.starts_with(&path) && !path.starts_with(&root),
            "Output folders must be distinct and cannot contain each other"
        );
    }
    let identity = safety::OutputIdentity::capture(&root, require_smb)?;
    Ok(Destination {
        output: root.to_string_lossy().into_owned(),
        require_smb,
        identity,
    })
}

pub fn connected(c: &Config) -> (Vec<Volume>, Vec<(String, String)>) {
    let mut volumes: Vec<Volume> = Vec::new();
    let mut unavailable = Vec::new();
    for config in configurations(c) {
        let result = (|| -> Result<Volume> {
            let root = crate::root(&config)?;
            ensure!(
                !volumes
                    .iter()
                    .any(|v| v.root.starts_with(&root) || root.starts_with(&v.root)),
                "Overlapping output folders"
            );
            let free = safety::free(&root, 0, 0)?;
            Ok(Volume {
                config: config.clone(),
                root,
                free,
            })
        })();
        match result {
            Ok(volume) => volumes.push(volume),
            Err(error) => unavailable.push((config.output, format!("{error:#}"))),
        }
    }
    (volumes, unavailable)
}

/// Control files are small but need their own headroom for durable completion
/// markers. Prefer the largest available volume in a pool.
pub fn control(c: &Config, volumes: &[Volume]) -> Result<Volume> {
    if c.overflow_outputs.is_empty() {
        return volumes
            .first()
            .cloned()
            .context("No verified output folder");
    }
    let allowance = c
        .max_job_mib
        .checked_mul(1 << 20)
        .context("Job allowance overflow")?;
    let extra = allowance.max(32 << 20);
    volumes
        .iter()
        .filter(|v| safety::free(&v.root, c.min_free_gib, extra).is_ok())
        .max_by_key(|v| v.free)
        .cloned()
        .context("No connected output folder has room above the reserve")
}

pub fn can_fit(
    c: &Config,
    v: &Volume,
    m: &Media,
    stages: &[Stage],
    row: Option<&crate::Row>,
    force: bool,
    control_root: &Path,
    cancel: &AtomicBool,
) -> Result<bool> {
    let mut extra = if v.root == control_root {
        64u64 << 20
    } else {
        16u64 << 20
    };
    let full = crate::RUNNABLE_STAGES
        .iter()
        .all(|(stage, _)| !stage.applies_to(m.kind) || stages.contains(stage));
    if let Some(row) = row.filter(|row| row.output_root != v.root && (!force || !full)) {
        for bytes in row.observed_stage_bytes.iter().flatten() {
            extra = extra
                .checked_add(*bytes)
                .context("Carry-forward size overflow")?;
        }
    }
    let fits = |extra: u64| {
        c.min_free_gib
            .checked_mul(1 << 30)
            .and_then(|reserve| reserve.checked_add(extra))
            .is_some_and(|needed| v.free >= needed)
            && safety::free(&v.root, c.min_free_gib, extra).is_ok()
    };
    let cache_needed = c.mounted_source.is_empty()
        && !c.direct_stream
        && stages.iter().any(|stage| {
            let already_saved = !force
                && row.is_some_and(|r| {
                    r.output_root == v.root
                        && crate::RUNNABLE_STAGES
                            .iter()
                            .position(|(s, _)| s == stage)
                            .is_some_and(|index| r.compatible[index])
                });
            !already_saved
                && (matches!(stage, Stage::Audio | Stage::Vision | Stage::Ocr)
                    || (*stage == Stage::Classification && m.is_still()))
        });
    if cache_needed {
        let bytes = m
            .bytes
            .context("Unknown original size; estimate storage before pooled processing")?;
        if fits(extra.saturating_add(bytes)) {
            extra = extra
                .checked_add(bytes)
                .context("Storage estimate overflow")?;
        } else if crate::webdav::existing_cached_input(&v.root, m, cancel)?.is_none() {
            return Ok(false);
        }
    }
    if stages.contains(&Stage::Audio) && (force || !row.is_some_and(|r| r.compatible[0])) {
        if let Some(seconds) = row
            .and_then(|r| r.audio_duration.or(r.duration))
            .filter(|d| d.is_finite() && *d > 0.)
        {
            extra = extra.saturating_add((seconds * 32_000.).ceil() as u64);
        }
    }
    // This is a dispatch threshold, not a complete scratch/output guarantee.
    // Existing guarded writers continue enforcing the reserve.
    Ok(fits(extra))
}

/// Keep validated current stage lineage together when a partially processed
/// item spills. Files are created exclusively, and manifests are copied last.
pub fn carry_forward(
    source: &Volume,
    destination: &Volume,
    row: &crate::Row,
    cancel: &AtomicBool,
) -> Result<()> {
    use std::io::{Read, Write};
    fn copy_file(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<()> {
        let hash = safety::hash_artifact(from, cancel)?;
        if to.exists() {
            ensure!(
                safety::hash_artifact(to, cancel)? == hash,
                "Existing spill artifact differs: {}",
                to.display()
            );
            return Ok(());
        }
        let mut input = safety::open_artifact(from)?;
        let scratch = to.with_file_name(format!(".spill-{}.part", safety::id()));
        let mut output = safety::create_new(&scratch)?;
        let mut buffer = vec![0; 1024 * 1024];
        loop {
            safety::check_cancel(cancel)?;
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count])?;
        }
        output.sync_all()?;
        ensure!(
            safety::hash_artifact(&scratch, cancel)? == hash,
            "Spill artifact hash mismatch"
        );
        output.publish_new(to)?;
        Ok(())
    }

    for (index, path) in row.stage_paths.iter().enumerate() {
        let Some(path) = path else {
            continue;
        };
        if index == 3 && row.ocr_samples.is_none() && row.legacy_ocr_samples.is_some() {
            continue;
        }
        safety::check_cancel(cancel)?;
        crate::root(&source.config)?;
        let artifact: crate::pipeline::Artifact = safety::read_json(&path.join("manifest.json"))?;
        let saved = crate::pipeline::Saved {
            path: path.clone(),
            artifact,
        };
        // Historical legacy formats remain on the original volume.
        crate::pipeline::validate_saved(&source.root, &saved, cancel)?;
        let relative = path.strip_prefix(&source.root)?;
        let target = safety::dir(&destination.root, relative)?;
        for name in saved.artifact.files.keys() {
            copy_file(&path.join(name), &target.join(name), cancel)?;
        }
        if saved.artifact.stage == Stage::Ocr.folder()
            && saved.artifact.detail["keep_screenshots"].as_bool() == Some(true)
        {
            let frames = safety::existing_dir(path, Path::new("frames"))?
                .context("Missing retained OCR frames")?;
            let target_frames = safety::dir(&target, Path::new("frames"))?;
            for entry in std::fs::read_dir(frames)? {
                let entry = entry?;
                ensure!(
                    entry.file_type()?.is_file(),
                    "Unexpected OCR frame directory entry"
                );
                copy_file(
                    &entry.path(),
                    &target_frames.join(entry.file_name()),
                    cancel,
                )?;
            }
        }
        copy_file(
            &path.join("manifest.json"),
            &target.join("manifest.json"),
            cancel,
        )?;
        crate::pipeline::validate_saved(
            &destination.root,
            &crate::pipeline::Saved {
                path: target,
                artifact: saved.artifact,
            },
            cancel,
        )?;
    }
    // Keep the matching approval/rejection evidence, including the original
    // immutable identifier. Historical decisions remain on the source volume.
    let rel = Path::new("reviews").join(&row.media.key);
    if let Some(reviews) = safety::existing_dir(&source.root, &rel)? {
        let mut entries = std::fs::read_dir(reviews)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| {
            (
                entry.metadata().and_then(|m| m.modified()).ok(),
                entry.file_name(),
            )
        });
        for entry in entries {
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let file = entry.path().join("review.json");
            let Ok(review) = safety::read_json::<crate::review::Review>(&file) else {
                continue;
            };
            if review.key != row.media.key || review.revision != row.media.revision {
                continue;
            }
            let folder = safety::dir(&destination.root, &rel.join(entry.file_name()))?;
            copy_file(&file, &folder.join("review.json"), cancel)?;
        }
    }
    Ok(())
}

pub fn space_error(detail: &str) -> bool {
    detail.contains("Insufficient space")
        || detail.contains("Insufficient output space")
        || detail.contains("No space left")
        || detail.contains("No connected output folder fits")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> (PathBuf, Config, Media) {
        let base = std::env::temp_dir().join(format!("media-storage-pool-{}", safety::id()));
        let first = base.join("first");
        let second = base.join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let first = first.canonicalize().unwrap();
        let mut config = Config {
            output: first.to_string_lossy().into_owned(),
            output_identity: Some(safety::OutputIdentity::capture(&first, false).unwrap()),
            min_free_gib: 0,
            ..Config::default()
        };
        config
            .overflow_outputs
            .push(register(&config, second.to_string_lossy().into_owned(), false).unwrap());
        let url = "https://example.invalid/originals/fixture.mp4".to_owned();
        let media = Media {
            kind: crate::webdav::MediaKind::Video,
            key: safety::hash_bytes(url.as_bytes()),
            revision: safety::hash_bytes(b"revision"),
            url,
            relative: "fixture.mp4".into(),
            etag: String::new(),
            modified: String::new(),
            bytes: Some(100 << 20),
            reliable: false,
        };
        (base, config, media)
    }

    #[test]
    fn low_space_skips_primary_and_rejects_replaced_drive() {
        let (base, config, media) = fixture();
        let (mut volumes, unavailable) = connected(&config);
        assert!(unavailable.is_empty());
        assert_eq!(volumes.len(), 2);
        volumes[0].free = 32 << 20;
        volumes[1].free = 512 << 20;
        let cancel = AtomicBool::new(false);
        assert!(!can_fit(
            &config,
            &volumes[0],
            &media,
            &[Stage::Audio],
            None,
            true,
            &volumes[1].root,
            &cancel
        )
        .unwrap());
        assert!(can_fit(
            &config,
            &volumes[1],
            &media,
            &[Stage::Audio],
            None,
            true,
            &volumes[1].root,
            &cancel
        )
        .unwrap());
        assert!(register(&config, config.output.clone(), false).is_err());
        fs::rename(base.join("second"), base.join("original-second")).unwrap();
        fs::create_dir(base.join("second")).unwrap();
        let (volumes, unavailable) = connected(&config);
        assert_eq!(volumes.len(), 1);
        assert_eq!(unavailable.len(), 1);
        assert!(!base.join("second/.organizer.lock").exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn overflow_round_trip_snapshots_and_carries_validated_audio() {
        let (base, config, media) = fixture();
        let config: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        let (volumes, unavailable) = connected(&config);
        assert!(unavailable.is_empty());
        let first = &volumes[0];
        let second = &volumes[1];
        let cancel = AtomicBool::new(false);
        let lock = safety::lock_configured_root(&first.root, &first.config).unwrap();
        crate::index::save_scan(&first.root, "fixture", std::slice::from_ref(&media)).unwrap();
        let run = safety::new_media_run(&first.root, Stage::Audio.folder(), &media).unwrap();
        let mut hashes = std::collections::BTreeMap::new();
        for (name, bytes) in [
            (
                "audio.wav",
                include_bytes!("../fixtures/silence.wav").as_slice(),
            ),
            ("source.json", b"{}".as_slice()),
        ] {
            safety::write_new(&run.join(name), bytes).unwrap();
            hashes.insert(name.to_owned(), safety::hash_bytes(bytes));
        }
        let manifest = crate::pipeline::Artifact {
            stage: "audio".into(),
            key: media.key.clone(),
            revision: media.revision.clone(),
            fingerprint: "fixture".into(),
            parent: String::new(),
            id: run.file_name().unwrap().to_string_lossy().into_owned(),
            duration: 2.,
            files: hashes,
            detail: serde_json::json!({}),
        };
        safety::json_new(&run.join("manifest.json"), &manifest).unwrap();
        drop(lock);
        let row = crate::media_row(
            &config,
            &first.root,
            &media,
            &crate::reuse_preview::Profiles::default(),
            &cancel,
        )
        .unwrap();
        assert_eq!(row.stage_paths[0].as_ref(), Some(&run));
        let lock = safety::lock_configured_root(&second.root, &second.config).unwrap();
        carry_forward(first, second, &row, &cancel).unwrap();
        // Repeated carry-forward must be idempotent.
        carry_forward(first, second, &row, &cancel).unwrap();
        let copied =
            crate::pipeline::latest(&second.root, &media, Stage::Audio, None, None, &cancel)
                .unwrap()
                .unwrap();
        assert_eq!(copied.artifact.id, manifest.id);
        assert_eq!(copied.artifact.files, manifest.files);
        assert!(run.join("manifest.json").exists());
        crate::index::save_scan(&second.root, "fixture", &[]).unwrap();
        assert!(
            crate::index::load_pool_scan(volumes.iter().map(|v| v.root.as_path()), "fixture")
                .unwrap()
                .is_empty()
        );
        drop(lock);
        fs::remove_dir_all(base).unwrap();
    }
}
