//! Pending work lives beside the active configuration. Once the worker publishes
//! a batch plan, the existing completion journal owns retries and recovery.
use crate::{config::Config, safety, webdav::Media};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[derive(Clone, Serialize, Deserialize)]
pub struct Request {
    pub items: BTreeMap<String, String>,
    pub stages: [bool; 5],
    pub force: bool,
    pub wav: bool,
    settings: String,
}

fn fingerprint(config: &Config) -> Result<String> {
    let mut c = config.clone();
    let defaults = Config::default();
    c.library_gallery = defaults.library_gallery;
    c.library_columns = defaults.library_columns;
    c.library_widths = defaults.library_widths;
    c.integrated_preview = defaults.integrated_preview;
    c.include_required_wav = false;
    Ok(safety::hash_bytes(&serde_json::to_vec(&c)?))
}

impl Request {
    pub fn new<'a>(
        config: &Config,
        stages: [bool; 5],
        force: bool,
        media: impl Iterator<Item = &'a Media>,
    ) -> Result<Self> {
        let items = media
            .map(|m| (m.key.clone(), m.revision.clone()))
            .collect::<BTreeMap<_, _>>();
        ensure!(!items.is_empty(), "Select media with applicable stages");
        Ok(Self {
            items,
            stages,
            force,
            wav: config.include_required_wav,
            settings: fingerprint(config)?,
        })
    }

    pub fn validate<'a>(
        &self,
        config: &Config,
        media: impl Iterator<Item = &'a Media>,
    ) -> Result<()> {
        ensure!(
            self.settings == fingerprint(config)?,
            "Processing settings or storage changed. Restore settings or remove and queue again."
        );
        self.check_revisions(media)
    }

    pub fn check_revisions<'a>(&self, media: impl Iterator<Item = &'a Media>) -> Result<()> {
        let matched = media
            .filter(|m| self.items.get(&m.key) == Some(&m.revision))
            .count();
        ensure!(
            matched == self.items.len(),
            "Queued media changed or disappeared. Refresh the library and select again."
        );
        Ok(())
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub batches: Vec<Request>,
    pub launching: bool,
    generation: String,
}

impl Pending {
    pub fn load(path: &std::path::Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        safety::read_json(path)
    }

    pub fn save(&mut self, path: &std::path::Path) -> Result<()> {
        let parent = path.parent().context("Missing queue folder")?;
        let lock_path = path.with_extension("lock");
        let lock = match safety::open_artifact(&lock_path) {
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                safety::write_new(&lock_path, b"")?;
                safety::open_artifact(&lock_path)?
            }
            result => result?,
        };
        fs2::FileExt::try_lock_exclusive(&lock).context("Queue is busy")?;
        ensure!(
            Self::load(path)?.generation == self.generation,
            "Queue changed in another window. Reopen Media Label."
        );
        self.generation = safety::id();
        let staged: PathBuf = parent.join(format!(".waiting-{}.json", self.generation));
        safety::json_new(&staged, self)?;
        fs::rename(staged, path)?;
        Ok(())
    }

    pub fn append(
        &mut self,
        request: Request,
        active: &std::collections::HashSet<String>,
    ) -> Result<()> {
        if !request.force {
            let duplicates = request
                .items
                .keys()
                .filter(|key| {
                    active.contains(*key)
                        || self
                            .batches
                            .iter()
                            .any(|batch| batch.items.contains_key(*key))
                })
                .count();
            ensure!(duplicates == 0, "{duplicates} already running or waiting. Exclude duplicates or enable reprocessing.");
        }
        self.batches.push(request);
        Ok(())
    }
}
