//! Versioned local search preferences. Stored under the configured output root.
use crate::{index::Scope, library, safety};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Query {
    pub text: String,
    pub scope: Option<Scope>,
    pub library: library::Search,
    pub processing: library::Processing,
    pub folder: Option<String>,
    pub category: String,
    pub tag: String,
    #[serde(default)]
    pub favorites_only: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Preferences {
    pub saved: Vec<(String, Query)>,
    pub recent: Vec<Query>,
    pub favorites: BTreeSet<String>,
    #[serde(default)]
    created_ns: u128,
}

pub enum Change {
    Load,
    Recent(Query),
    Save(String, Query),
    Remove(String),
    Favorite(String),
}

/// Caller holds the configured output root lock for both reads and writes.
pub fn update(root: &Path, source: &str, change: Change) -> Result<Preferences> {
    ensure!(
        source.len() == 64 && source.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid source identity"
    );
    let mut prefs = Preferences::default();
    if let Some(dir) = safety::existing_dir(root, &Path::new("search-preferences").join(source))? {
        let mut records = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let path = entry.path().join("preferences.json");
            if path.is_file() {
                let record: Preferences = safety::read_json(&path)?;
                records.push((record.created_ns, record));
            }
        }
        records.sort_by_key(|r| r.0);
        if let Some((_, latest)) = records.pop() {
            prefs = latest;
        }
    }
    match change {
        Change::Load => return Ok(prefs),
        Change::Recent(query) => {
            if query.text.trim().is_empty() || prefs.recent.first() == Some(&query) {
                return Ok(prefs);
            }
            prefs.recent.retain(|q| q != &query);
            prefs.recent.insert(0, query);
            prefs.recent.truncate(20);
        }
        Change::Save(name, query) => {
            let name = name.trim();
            ensure!(
                !name.is_empty()
                    && name.chars().count() <= 80
                    && !name.chars().any(char::is_control),
                "Enter a search name of at most 80 characters"
            );
            prefs.saved.retain(|(n, _)| n != name);
            prefs.saved.push((name.into(), query));
            prefs.saved.sort_by(|a, b| a.0.cmp(&b.0));
        }
        Change::Remove(name) => prefs.saved.retain(|(n, _)| n != &name),
        Change::Favorite(key) => {
            if !prefs.favorites.remove(&key) {
                prefs.favorites.insert(key);
            }
        }
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    prefs.created_ns = now.max(prefs.created_ns.saturating_add(1));
    let dir = safety::new_run(root, "search-preferences", source)?;
    safety::json_new(&dir.join("preferences.json"), &prefs)?;
    Ok(prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_searches_recent_and_favorites_round_trip() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("media-search-test-{}", safety::id()));
        std::fs::create_dir(&dir)?;
        let root = dir.canonicalize()?;
        let _lock = safety::lock_root(&root)?;
        let source = "a".repeat(64);
        let query = Query {
            text: "quiet speech".into(),
            scope: Some(Scope::Speech),
            ..Default::default()
        };
        update(&root, &source, Change::Save("Speech".into(), query.clone()))?;
        update(&root, &source, Change::Recent(query.clone()))?;
        update(&root, &source, Change::Favorite("media".into()))?;
        let prefs = update(&root, &source, Change::Load)?;
        assert!(prefs.saved[0].1 == query);
        assert!(prefs.recent[0] == query);
        assert!(prefs.favorites.contains("media"));
        drop(_lock);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
