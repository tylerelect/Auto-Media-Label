use crate::{safety, webdav::Media};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Serialize, Deserialize)]
struct Snapshot {
    source: String,
    created_ns: u128,
    media: Vec<Media>,
}
// Immutable snapshots, no on-disk database journal. Never interpret corrupt latest data as an empty scan.
pub fn save_scan(root: &Path, source: &str, media: &[Media]) -> Result<()> {
    for m in media {
        safety::validate_media(m)?;
    }
    let folder = safety::dir(root, Path::new("scans"))?;
    let created_ns = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let snapshot = Snapshot {
        source: source.into(),
        created_ns,
        media: media.to_vec(),
    };
    let p = folder.join(format!("{created_ns:039}-{}.json", safety::id()));
    safety::json_new(&p, &snapshot)
}
pub fn load_scan(root: &Path, source: &str) -> Result<Vec<Media>> {
    let folder = root.join("scans");
    if !folder.exists() {
        return Ok(vec![]);
    }
    ensure!(
        fs::symlink_metadata(&folder)?.is_dir()
            && !fs::symlink_metadata(&folder)?.file_type().is_symlink(),
        "Unsafe scan folder"
    );
    let mut entries = fs::read_dir(folder)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries.into_iter().rev() {
        if !e.file_type()?.is_file()
            || e.path().extension().and_then(|x| x.to_str()) != Some("json")
        {
            continue;
        }
        let v:Snapshot=safety::read_json(&e.path()).with_context(||format!("Unreadable or incomplete scan snapshot {}; preserved. Inspect it before continuing",e.path().display()))?;
        if v.source == source {
            for m in &v.media {
                safety::validate_media(m)?;
            }
            let _ = changes(&[], &v.media)?;
            return Ok(v.media);
        }
    }
    Ok(vec![])
}
pub fn changes(old: &[Media], new: &[Media]) -> Result<(usize, usize, usize, usize)> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE old(key TEXT PRIMARY KEY, revision TEXT); CREATE TABLE new(key TEXT PRIMARY KEY, revision TEXT);")?;
    for m in old {
        db.execute("INSERT INTO old VALUES (?1,?2)", params![m.key, m.revision])?;
    }
    for m in new {
        db.execute("INSERT INTO new VALUES (?1,?2)", params![m.key, m.revision])?;
    }
    let q =
        |s: &str| -> Result<usize> { Ok(db.query_row(s, [], |r| r.get::<_, i64>(0))? as usize) };
    Ok((
        q("SELECT count(*) FROM new LEFT JOIN old USING(key) WHERE old.key IS NULL")?,
        q("SELECT count(*) FROM new JOIN old USING(key) WHERE new.revision != old.revision")?,
        q("SELECT count(*) FROM new JOIN old USING(key) WHERE new.revision = old.revision")?,
        q("SELECT count(*) FROM old LEFT JOIN new USING(key) WHERE new.key IS NULL")?,
    ))
}
