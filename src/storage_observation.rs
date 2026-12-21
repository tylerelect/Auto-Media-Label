//! Per-attempt retained-byte measurements. Only new immutable run directories
//! are counted; previously existing artifacts and caches are not charged again.
//! These observations are not quotas, scratch peaks, or volume-free-space deltas.
use crate::{safety, webdav::Media};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_RUNS: usize = 20_000;
const MAX_ENTRIES: usize = 200_000;
const MAX_DEPTH: usize = 8;
const SCAN_LIMIT: Duration = Duration::from_secs(5);

#[derive(Default, Debug, Serialize)]
pub struct Bytes {
    pub files: u64,
    pub logical: u64,
    pub allocated_reported: u64,
}
impl Bytes {
    fn add(&mut self, meta: &fs::Metadata) -> Result<()> {
        self.files = self.files.checked_add(1).context("File count overflow")?;
        self.logical = self
            .logical
            .checked_add(meta.len())
            .context("Logical size overflow")?;
        self.allocated_reported = self
            .allocated_reported
            .checked_add(
                meta.blocks()
                    .checked_mul(512)
                    .context("Allocation overflow")?,
            )
            .context("Allocation sum overflow")?;
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct Observation {
    pub elapsed_ms: u64,
    pub stage_new_runs: usize,
    pub cache_new_runs: usize,
    pub stage_retained: Bytes,
    pub cache_retained: Bytes,
    /// Filesystem device IDs are scoped to this run, including after remounts.
    pub stage_by_volume: BTreeMap<u64, Bytes>,
    pub cache_by_volume: BTreeMap<u64, Bytes>,
}

/// Invocation-local totals. Keep unavailable attempts visible, and do not
/// confuse sums of retained bytes with temporary peaks or exclusive disk use.
#[derive(Default, Debug, Serialize)]
pub struct Totals {
    pub by_stage: BTreeMap<String, StageTotals>,
    pub by_volume: BTreeMap<u64, VolumeTotals>,
    pub lowest_observed_free: Option<u64>,
}
#[derive(Default, Debug, Serialize)]
pub struct VolumeTotals {
    pub stage_logical_bytes: u128,
    pub stage_allocated_reported_bytes: u128,
    pub cache_logical_bytes: u128,
    pub cache_allocated_reported_bytes: u128,
    /// Retained-file measurements cannot establish a temporary high water mark.
    pub peak_scratch_bytes: Option<u64>,
}
#[derive(Default, Debug, Serialize)]
pub struct StageTotals {
    pub measured_attempts: u64,
    pub unavailable_attempts: u64,
    pub stage_logical_bytes: u128,
    pub stage_allocated_reported_bytes: u128,
    pub cache_logical_bytes: u128,
    pub cache_allocated_reported_bytes: u128,
    pub stage_files: u128,
    pub cache_files: u128,
}
impl Totals {
    pub fn record(&mut self, stage: &str, observation: Option<&Observation>) {
        let totals = self.by_stage.entry(stage.to_owned()).or_default();
        if let Some(o) = observation {
            totals.measured_attempts += 1;
            totals.stage_logical_bytes += u128::from(o.stage_retained.logical);
            totals.stage_allocated_reported_bytes +=
                u128::from(o.stage_retained.allocated_reported);
            totals.cache_logical_bytes += u128::from(o.cache_retained.logical);
            totals.cache_allocated_reported_bytes +=
                u128::from(o.cache_retained.allocated_reported);
            totals.stage_files += u128::from(o.stage_retained.files);
            totals.cache_files += u128::from(o.cache_retained.files);
            for (device, bytes) in &o.stage_by_volume {
                let volume = self.by_volume.entry(*device).or_default();
                volume.stage_logical_bytes += u128::from(bytes.logical);
                volume.stage_allocated_reported_bytes += u128::from(bytes.allocated_reported);
            }
            for (device, bytes) in &o.cache_by_volume {
                let volume = self.by_volume.entry(*device).or_default();
                volume.cache_logical_bytes += u128::from(bytes.logical);
                volume.cache_allocated_reported_bytes += u128::from(bytes.allocated_reported);
            }
        } else {
            totals.unavailable_attempts += 1;
        }
    }
}

#[cfg(test)]
mod totals_tests {
    use super::*;
    #[test]
    fn aggregates_only_measured_retained_bytes_and_keeps_unknowns() {
        let o = Observation {
            elapsed_ms: 1,
            stage_new_runs: 1,
            cache_new_runs: 1,
            stage_retained: Bytes {
                files: 2,
                logical: 7,
                allocated_reported: 4096,
            },
            cache_retained: Bytes {
                files: 1,
                logical: 11,
                allocated_reported: 8192,
            },
            stage_by_volume: BTreeMap::from([(
                1,
                Bytes {
                    files: 2,
                    logical: 7,
                    allocated_reported: 4096,
                },
            )]),
            cache_by_volume: BTreeMap::from([(
                1,
                Bytes {
                    files: 1,
                    logical: 11,
                    allocated_reported: 8192,
                },
            )]),
        };
        let mut t = Totals::default();
        t.record("ocr", Some(&o));
        t.record("ocr", None);
        t.record("audio", Some(&o));
        assert_eq!(t.by_stage["ocr"].measured_attempts, 1);
        assert_eq!(t.by_stage["ocr"].unavailable_attempts, 1);
        assert_eq!(t.by_stage["ocr"].stage_logical_bytes, 7);
        assert_eq!(t.by_stage["audio"].cache_logical_bytes, 11);
        assert_eq!(t.by_volume[&1].stage_logical_bytes, 14);
        assert_eq!(t.by_volume[&1].stage_allocated_reported_bytes, 8192);
        assert_eq!(t.by_volume[&1].cache_logical_bytes, 22);
        assert_eq!(t.by_volume[&1].cache_allocated_reported_bytes, 16384);
        assert_eq!(t.by_volume[&1].peak_scratch_bytes, None);
    }
}

pub struct Snapshot {
    root: PathBuf,
    stage_parents: Vec<PathBuf>,
    cache_parents: Vec<PathBuf>,
    stage_before: BTreeSet<PathBuf>,
    cache_before: BTreeSet<PathBuf>,
    started: Instant,
}

fn runs(root: &Path, parents: &[PathBuf], deadline: Instant) -> Result<BTreeSet<PathBuf>> {
    let mut result = BTreeSet::new();
    let mut entries = 0usize;
    for relative in parents {
        ensure!(
            Instant::now() < deadline,
            "Storage observation time limit exceeded"
        );
        if let Some(parent) = safety::existing_dir(root, relative)? {
            for entry in fs::read_dir(parent)? {
                ensure!(
                    Instant::now() < deadline,
                    "Storage observation time limit exceeded"
                );
                entries += 1;
                ensure!(
                    entries <= MAX_RUNS,
                    "Storage observation run limit exceeded"
                );
                let entry = entry?;
                let kind = entry.file_type()?;
                ensure!(!kind.is_symlink(), "Unexpected symlink in stage inventory");
                if kind.is_dir() {
                    result.insert(entry.path());
                }
            }
        }
    }
    Ok(result)
}

fn measure(
    root: &Path,
    directory: &Path,
    depth: usize,
    visited: &mut usize,
    bytes: &mut Bytes,
    by_volume: &mut BTreeMap<u64, Bytes>,
    deadline: Instant,
) -> Result<()> {
    ensure!(
        Instant::now() < deadline,
        "Storage observation time limit exceeded"
    );
    ensure!(
        depth <= MAX_DEPTH,
        "Storage observation depth limit exceeded"
    );
    let relative = directory.strip_prefix(root)?;
    let dir = safety::existing_dir(root, relative)?.context("New run disappeared")?;
    for entry in fs::read_dir(dir)? {
        ensure!(
            Instant::now() < deadline,
            "Storage observation time limit exceeded"
        );
        *visited += 1;
        ensure!(
            *visited <= MAX_ENTRIES,
            "Storage observation file limit exceeded"
        );
        let entry = entry?;
        let kind = entry.file_type()?;
        ensure!(!kind.is_symlink(), "Unexpected symlink in new run");
        if kind.is_dir() {
            measure(
                root,
                &entry.path(),
                depth + 1,
                visited,
                bytes,
                by_volume,
                deadline,
            )?;
        } else if kind.is_file() {
            let file = safety::open_artifact(&entry.path())?;
            let meta = file.metadata()?;
            bytes.add(&meta)?;
            by_volume.entry(meta.dev()).or_default().add(&meta)?;
        } else {
            anyhow::bail!("Unexpected special file in new run");
        }
    }
    Ok(())
}

impl Snapshot {
    pub fn capture(root: &Path, media: &Media, stage: &str) -> Result<Self> {
        safety::validate_media(media)?;
        ensure!(
            matches!(
                stage,
                "audio" | "transcripts" | "vision" | "ocr" | "metadata"
            ),
            "Unknown observation stage"
        );
        let stage_parents = vec![
            Path::new(stage).join(&media.key),
            safety::mirrored_parent(stage, media)?,
        ];
        let cache_parents = vec![Path::new("cache").join(&media.key)];
        let deadline = Instant::now() + SCAN_LIMIT;
        Ok(Self {
            root: root.to_owned(),
            stage_before: runs(root, &stage_parents, deadline)?,
            cache_before: runs(root, &cache_parents, deadline)?,
            stage_parents,
            cache_parents,
            started: Instant::now(),
        })
    }

    pub fn finish(self) -> Result<Observation> {
        let elapsed_ms = self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let deadline = Instant::now() + SCAN_LIMIT;
        let stage_after = runs(&self.root, &self.stage_parents, deadline)?;
        let cache_after = runs(&self.root, &self.cache_parents, deadline)?;
        ensure!(
            self.stage_before.is_subset(&stage_after) && self.cache_before.is_subset(&cache_after),
            "Existing run disappeared during storage observation"
        );
        let mut observation = Observation {
            elapsed_ms,
            stage_new_runs: 0,
            cache_new_runs: 0,
            stage_retained: Bytes::default(),
            cache_retained: Bytes::default(),
            stage_by_volume: BTreeMap::new(),
            cache_by_volume: BTreeMap::new(),
        };
        let mut visited = 0;
        for path in stage_after.difference(&self.stage_before) {
            observation.stage_new_runs += 1;
            measure(
                &self.root,
                path,
                0,
                &mut visited,
                &mut observation.stage_retained,
                &mut observation.stage_by_volume,
                deadline,
            )?;
        }
        for path in cache_after.difference(&self.cache_before) {
            observation.cache_new_runs += 1;
            measure(
                &self.root,
                path,
                0,
                &mut visited,
                &mut observation.cache_retained,
                &mut observation.cache_by_volume,
                deadline,
            )?;
        }
        Ok(observation)
    }
}
