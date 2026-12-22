//! Stores immutable discovery snapshots and derived content indexes. Artifact manifests are the source of truth; search never modifies source media.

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
    Ok(load_scan_version(root, source)?
        .map(|snapshot| snapshot.media)
        .unwrap_or_default())
}

pub fn load_pool_scan<'a>(
    roots: impl IntoIterator<Item = &'a Path>,
    source: &str,
) -> Result<Vec<Media>> {
    let mut newest: Option<Snapshot> = None;
    for root in roots {
        if let Some(snapshot) = load_scan_version(root, source)? {
            if newest
                .as_ref()
                .is_none_or(|old| snapshot.created_ns > old.created_ns)
            {
                newest = Some(snapshot);
            }
        }
    }
    Ok(newest.map(|snapshot| snapshot.media).unwrap_or_default())
}

fn load_scan_version(root: &Path, source: &str) -> Result<Option<Snapshot>> {
    let folder = root.join("scans");
    if !folder.exists() {
        return Ok(None);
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
            return Ok(Some(v));
        }
    }
    Ok(None)
}
pub fn changes(old: &[Media], new: &[Media]) -> Result<(usize, usize, usize, usize)> {
    // Only key equality and revision equality are needed. Avoid creating and
    // populating two SQLite tables on every library scan or snapshot load.
    fn revisions(media: &[Media]) -> Result<std::collections::HashMap<&str, &str>> {
        let mut result = std::collections::HashMap::with_capacity(media.len());
        for m in media {
            ensure!(
                result.insert(m.key.as_str(), m.revision.as_str()).is_none(),
                "Duplicate media key in discovery snapshot"
            );
        }
        Ok(result)
    }
    let old = revisions(old)?;
    let new = revisions(new)?;
    let (mut added, mut modified, mut unchanged) = (0, 0, 0);
    for (key, revision) in &new {
        match old.get(key) {
            None => added += 1,
            Some(previous) if previous == revision => unchanged += 1,
            Some(_) => modified += 1,
        }
    }
    let removed = old.keys().filter(|key| !new.contains_key(*key)).count();
    Ok((added, modified, unchanged, removed))
}

// Derived immutable content index. The original artifact manifests remain authoritative.
use crate::{
    ocr,
    pipeline::{self, Saved, Stage},
    subtitles,
};
use std::{
    io::{BufRead, BufReader, Read},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Scope {
    All,
    Ocr,
    Speech,
    Sound,
    Filename,
    Tags,
    Visuals,
    Annotations,
}
impl Scope {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Ocr,
        Self::Speech,
        Self::Sound,
        Self::Filename,
        Self::Tags,
        Self::Visuals,
        Self::Annotations,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Ocr => "On-screen text — Apple Vision",
            Self::Speech => "Speech — Whisper",
            Self::Sound => "Sound — SoundAnalysis",
            Self::Filename => "Filename",
            Self::Tags => "Tags",
            Self::Visuals => "Visuals — frame analysis",
            Self::Annotations => "Annotations",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Ocr => "ocr",
            Self::Speech => "speech",
            Self::Sound => "sound",
            Self::Filename => "filename",
            Self::Tags => "tag",
            Self::Visuals => "visual",
            Self::Annotations => "annotation",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Evidence {
    pub key: String,
    pub filename: String,
    pub source: String,
    pub start: u64,
    pub end: u64,
    pub requested_start: Option<u64>,
    pub requested_end: Option<u64>,
    pub text: String,
    pub time_basis: String,
}
impl Evidence {
    pub fn label(&self) -> &'static str {
        match self.source.as_str() {
            "ocr" => Scope::Ocr.label(),
            "ocr_alt" => "On-screen text — alternative reading",
            "ocr_image" => "Still-image text",
            "ocr_image_alt" => "Still-image text — alternative reading",
            "ocr_legacy" => "On-screen text — legacy Apple Vision",
            "speech" => Scope::Speech.label(),
            "sound" => Scope::Sound.label(),
            "tag" => Scope::Tags.label(),
            "source_tag" => "PhotoPrism labels — saved preview",
            "visual" => Scope::Visuals.label(),
            "annotation" => Scope::Annotations.label(),
            _ => Scope::Filename.label(),
        }
    }
}
#[derive(Serialize, Deserialize)]
struct ContentReceipt {
    #[serde(default)]
    schema: u8,
    fingerprint: String,
    sha256: String,
}
struct Inputs<'a> {
    media: &'a Media,
    ocr: Option<Saved>,
    legacy_ocr: Option<Saved>,
    speech: Option<Saved>,
    sound: Option<Saved>,
    audio: Option<Saved>,
    classification: Option<Saved>,
    vision: Option<Saved>,
    review: Option<crate::review::Review>,
    source_tags: Vec<String>,
    annotations: Vec<crate::annotations::Annotation>,
}

/// WAV has no original container clock. Estimate its origin from the first
/// audio stream selected by the extractor and the container start time.
/// Unknown/negative offsets are not silently promoted to video timestamps.
fn audio_origin_ms(meta: &serde_json::Value) -> Option<u64> {
    fn seconds(v: &serde_json::Value) -> Option<f64> {
        v.as_f64()
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|x| x.is_finite())
    }
    let audio = meta["streams"]
        .as_array()?
        .iter()
        .find(|s| s["codec_type"] == "audio")?;
    let offset = seconds(&audio["start_time"])? - seconds(&meta["format"]["start_time"])?;
    if !(0. ..=31_536_000.).contains(&offset) {
        return None;
    }
    Some((offset * 1000.).round() as u64)
}
fn inputs<'a>(root: &Path, m: &'a Media, cancel: &AtomicBool) -> Result<Inputs<'a>> {
    let ocr = pipeline::latest(root, m, Stage::Ocr, None, None, cancel)?;
    let source_tags = crate::photoprism::saved_labels(root, m, cancel)?;
    let annotations = crate::annotations::list(root, m)?;
    if m.is_still() {
        let still_classification =
            pipeline::latest(root, m, Stage::Classification, None, None, cancel)?;
        let still_review = crate::review::history(root, m)?.into_iter().find(|record| {
            crate::review::matches_source(
                record,
                m,
                still_classification
                    .as_ref()
                    .map(|run| run.artifact.id.as_str()),
                ocr.as_ref().map(|run| run.artifact.id.as_str()),
            )
        });
        return Ok(Inputs {
            media: m,
            ocr,
            legacy_ocr: None,
            speech: None,
            sound: None,
            audio: None,
            classification: still_classification,
            vision: None,
            review: still_review,
            source_tags,
            annotations,
        });
    }
    let legacy_ocr = if ocr.is_none() {
        ocr::latest_legacy(root, m, cancel)?
    } else {
        None
    };
    let audio = pipeline::latest(root, m, Stage::Audio, None, None, cancel)?;
    let speech = if let Some(a) = &audio {
        pipeline::latest(
            root,
            m,
            Stage::Transcript,
            Some(&a.artifact.id),
            None,
            cancel,
        )?
    } else {
        None
    };
    let classification = crate::review::current_classification(root, m, cancel).ok();
    let sound = classification
        .clone()
        .filter(|s| s.artifact.files.contains_key("sound-events.jsonl"));
    let vision = pipeline::latest(root, m, Stage::Vision, None, None, cancel)?;
    let review = crate::review::history(root, m)?.into_iter().find(|record| {
        crate::review::matches_source(
            record,
            m,
            classification.as_ref().map(|run| run.artifact.id.as_str()),
            ocr.as_ref().map(|run| run.artifact.id.as_str()),
        )
    });
    safety::check_cancel(cancel)?;
    Ok(Inputs {
        media: m,
        ocr,
        legacy_ocr,
        speech,
        sound,
        audio,
        classification,
        vision,
        review,
        source_tags,
        annotations,
    })
}
/// Rebuild or reopen a derived index keyed by the current validated evidence lineage.
fn content_db(
    root: &Path,
    media: &[Media],
    routes: Option<&std::collections::HashMap<String, std::path::PathBuf>>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Result<Connection> {
    let mut sources = Vec::new();
    for (n, m) in media.iter().enumerate() {
        safety::check_cancel(cancel)?;
        let source_root = routes
            .and_then(|routes| routes.get(&m.key))
            .map(|path| path.as_path())
            .unwrap_or(root);
        sources.push(inputs(source_root, m, cancel)?);
        progress(n + 1, media.len());
    }
    let lineage = sources
        .iter()
        .map(|i| {
            let artifacts = [
                &i.ocr,
                &i.legacy_ocr,
                &i.speech,
                &i.sound,
                &i.audio,
                &i.classification,
                &i.vision,
            ];
            let encoded = serde_json::to_vec(&(
                &i.media.key,
                &i.media.revision,
                &i.media.relative,
                &i.review,
                &i.source_tags,
                &i.annotations,
                artifacts
                    .into_iter()
                    .map(|v| v.as_ref().map(|s| (&s.artifact.id, &s.artifact.files)))
                    .collect::<Vec<_>>(),
            ))?;
            Ok(safety::hash_bytes(&encoded))
        })
        .collect::<Result<Vec<_>>>()?;
    let fingerprint = safety::hash_bytes(&serde_json::to_vec(&("content-index-v9", &lineage))?);
    let parent = safety::dir(root, Path::new("content-index/snapshots"))?;
    let mut candidates = fs::read_dir(&parent)?.collect::<std::io::Result<Vec<_>>>()?;
    candidates.sort_by_key(|entry| {
        (
            entry.metadata().and_then(|m| m.modified()).ok(),
            entry.file_name(),
        )
    });
    let mut previous = None;
    for entry in candidates.into_iter().rev() {
        safety::check_cancel(cancel)?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        let Ok(receipt) = safety::read_json::<ContentReceipt>(&dir.join("manifest.json")) else {
            continue;
        };
        if receipt.schema != 9 || (previous.is_some() && receipt.fingerprint != fingerprint) {
            continue;
        }
        let db = dir.join("index.sqlite");
        if !safety::hash_artifact(&db, cancel).is_ok_and(|h| h == receipt.sha256) {
            continue;
        }
        safety::check_cancel(cancel)?;
        let connection =
            Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if receipt.fingerprint == fingerprint {
            return Ok(connection);
        }
        if previous.is_none() {
            previous = Some(connection);
        }
    }
    let dir = safety::new_run(root, "content-index", "snapshots")?;
    // new_run nests by key; reuse scans this same directory below.
    let db = dir.join("index.sqlite");
    let _reservation = safety::reserve_external(&[db.as_path()])?;
    safety::create_new(&db)?;
    let mut connection = Connection::open(&db)?;
    connection.execute_batch("PRAGMA journal_mode=MEMORY; PRAGMA temp_store=MEMORY;")?;
    if let Some(cap) = safety::artifact_cap(&[db.as_path()])? {
        let page_size: u64 = connection.query_row("PRAGMA page_size", [], |row| row.get(0))?;
        ensure!(
            page_size > 0 && cap >= page_size,
            "Artifact cap below one SQLite page"
        );
        let pages = (cap / page_size).min(4_294_967_294);
        let effective: u64 =
            connection.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |row| {
                row.get(0)
            })?;
        ensure!(effective <= pages, "SQLite page cap could not be enforced");
    }
    connection.execute_batch("PRAGMA journal_mode=MEMORY; PRAGMA synchronous=FULL; CREATE TABLE evidence(key TEXT NOT NULL, filename TEXT NOT NULL, source TEXT NOT NULL, start INTEGER NOT NULL, end INTEGER NOT NULL, requested_start INTEGER, requested_end INTEGER, text TEXT NOT NULL, folded TEXT NOT NULL, time_basis TEXT NOT NULL); CREATE INDEX by_media ON evidence(key,start); CREATE TABLE lineage(key TEXT PRIMARY KEY, fingerprint TEXT NOT NULL) WITHOUT ROWID;")?;
    let transaction = connection.transaction()?;
    {
        let mut statement =
            transaction.prepare("INSERT INTO evidence VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)")?;
        let mut lineage_insert = transaction.prepare("INSERT INTO lineage VALUES (?1,?2)")?;
        for (n, (i, fingerprint)) in sources.iter().zip(&lineage).enumerate() {
            safety::check_cancel(cancel)?;
            safety::check_output_path(&db, None)?;
            lineage_insert.execute(params![i.media.key, fingerprint])?;
            if let Some(previous) = &previous {
                let unchanged: bool = previous.query_row(
                    "SELECT EXISTS(SELECT 1 FROM lineage WHERE key=?1 AND fingerprint=?2)",
                    params![i.media.key, fingerprint],
                    |row| row.get(0),
                )?;
                if unchanged {
                    let mut query = previous.prepare("SELECT filename,source,start,end,requested_start,requested_end,text,folded,time_basis FROM evidence WHERE key=?1")?;
                    let mut rows = query.query([&i.media.key])?;
                    while let Some(row) = rows.next()? {
                        safety::check_cancel(cancel)?;
                        statement.execute(params![
                            i.media.key,
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, u64>(2)?,
                            row.get::<_, u64>(3)?,
                            row.get::<_, Option<u64>>(4)?,
                            row.get::<_, Option<u64>>(5)?,
                            row.get::<_, String>(6)?,
                            row.get::<_, String>(7)?,
                            row.get::<_, String>(8)?
                        ])?;
                    }
                    progress(n + 1, sources.len());
                    continue;
                }
            }
            // Only the derived index is shifted; original Whisper/SoundAnalysis
            // artifacts retain their WAV-relative times and checksums.
            let audio_origin = i
                .audio
                .as_ref()
                .and_then(|a| {
                    safety::read_json::<serde_json::Value>(&a.path.join("source.json")).ok()
                })
                .and_then(|v| audio_origin_ms(&v["ffprobe"]));
            let mut add = |source: &str,
                           start: u64,
                           end: u64,
                           requested: Option<(u64, u64)>,
                           text: &str|
             -> Result<()> {
                safety::check_cancel(cancel)?;
                let (offset, basis) = match source {
                    "speech" | "sound" => match audio_origin {
                        Some(n) => (n, "audio_estimated"),
                        None => (0, "audio_relative"),
                    },
                    "ocr" | "ocr_alt" | "visual" | "annotation" => (0, "video_sample"),
                    "ocr_image" | "ocr_image_alt" => (0, "image"),
                    "tag" if i.media.is_still() => (0, "image"),
                    "ocr_legacy" => (0, "legacy_sample"),
                    _ => (0, "none"),
                };
                let start = start
                    .checked_add(offset)
                    .context("Evidence start overflow")?;
                let end = end.checked_add(offset).context("Evidence end overflow")?;
                statement.execute(params![
                    i.media.key,
                    i.media.relative,
                    source,
                    start,
                    end,
                    requested.map(|x| x.0),
                    requested.map(|x| x.1),
                    text,
                    text.to_lowercase(),
                    basis
                ])?;
                Ok(())
            };
            add("filename", 0, 0, None, &i.media.relative)?;
            for note in &i.annotations {
                add("annotation", note.time_ms, note.time_ms, None, &note.text)?;
            }
            for label in &i.source_tags {
                add("source_tag", 0, 0, None, label)?;
            }
            if let Some(review) = &i.review {
                if review.approved {
                    for tag in &review.labels {
                        add("tag", 0, 0, None, tag)?;
                    }
                }
            } else if let Some(s) = &i.classification {
                if let Some(tags) = s.artifact.detail["tags"].as_array() {
                    for tag in tags.iter().filter_map(|tag| tag.as_str()) {
                        add("tag", 0, 0, None, tag)?;
                    }
                }
            }
            if let Some(saved) = &i.vision {
                let report: serde_json::Value = safety::read_json(&saved.path.join("vision.json"))?;
                if let Some(tags) = report["evidence"]["tags"].as_object() {
                    for (label, times) in tags {
                        if let Some(times) = times.as_array() {
                            for time in times.iter().filter_map(|time| time.as_u64()) {
                                add("visual", time, time, None, label)?;
                            }
                        }
                    }
                }
                if let (Some(subject), Some(time)) = (
                    report["evidence"]["subject"].as_str(),
                    report["evidence"]["subject_timestamp_ms"].as_u64(),
                ) {
                    add("visual", time, time, None, subject)?;
                }
            }
            if let Some(s) = &i.ocr {
                if i.media.is_still() {
                    for line in crate::still_ocr::read(s)?.text {
                        add("ocr_image", 0, 0, None, &line.label)?;
                        for alt in line.alternatives {
                            if alt.label != line.label {
                                add("ocr_image_alt", 0, 0, None, &alt.label)?;
                            }
                        }
                    }
                } else {
                    ocr::intervals(s, cancel, |v| {
                        add(
                            "ocr",
                            v.first_observed_ms,
                            v.last_observed_ms,
                            Some((v.first_requested_ms, v.last_requested_ms)),
                            &v.text,
                        )
                    })?;
                    ocr::samples(s, cancel, |v| {
                        if let Some(t) = v.timestamp_ms {
                            let mut seen = std::collections::HashSet::new();
                            for line in &v.text {
                                for alt in &line.alternatives {
                                    if alt.label != line.label && seen.insert(alt.label.as_str()) {
                                        add(
                                            "ocr_alt",
                                            t,
                                            t,
                                            Some((v.requested_ms, v.requested_ms)),
                                            &alt.label,
                                        )?;
                                    }
                                }
                            }
                        }
                        Ok(())
                    })?;
                }
            }
            if let Some(s) = &i.legacy_ocr {
                ocr::legacy_samples(s, cancel, |sample| {
                    for line in sample.text {
                        add(
                            "ocr_legacy",
                            sample.timestamp_ms,
                            sample.timestamp_ms,
                            None,
                            &line.label,
                        )?;
                    }
                    Ok(())
                })?;
            }
            if let Some(s) = &i.speech {
                let mut text = String::new();
                safety::open_artifact(&s.path.join("transcript.srt"))?.read_to_string(&mut text)?;
                for cue in subtitles::cues(&text, s.artifact.duration)? {
                    add("speech", cue.start, cue.end, None, &cue.text)?;
                }
            }
            if let Some(s) = &i.sound {
                for line in
                    BufReader::new(safety::open_artifact(&s.path.join("sound-events.jsonl"))?)
                        .lines()
                {
                    safety::check_cancel(cancel)?;
                    let line = line?;
                    let v: serde_json::Value = serde_json::from_str(&line)?;
                    if v.get("classifier").is_some() || v.get("completed").is_some() {
                        continue;
                    }
                    let event: pipeline::SoundEvent = serde_json::from_value(v)?;
                    ensure!(
                        event.start.is_finite()
                            && event.start >= 0.
                            && event.duration.is_finite()
                            && event.duration > 0.,
                        "Invalid sound event"
                    );
                    add(
                        "sound",
                        (event.start * 1000.).round() as u64,
                        ((event.start + event.duration) * 1000.).round() as u64,
                        None,
                        &format!("{} ({:.0}%)", event.label, event.confidence * 100.),
                    )?;
                }
            }
            progress(n + 1, sources.len());
        }
    }
    safety::check_output_path(&db, None)?;
    transaction.commit()?;
    drop(connection);
    safety::check_output_path(&db, None)?;
    if let Some(cap) = safety::artifact_cap(&[db.as_path()])? {
        ensure!(
            safety::open_artifact(&db)?.metadata()?.len() <= cap,
            "SQLite artifact exceeds configured limit"
        );
    }
    safety::check_cancel(cancel)?;
    let sha256 = safety::hash_artifact(&db, cancel)?;
    safety::check_cancel(cancel)?;
    safety::json_new(
        &dir.join("manifest.json"),
        &ContentReceipt {
            schema: 9,
            fingerprint,
            sha256,
        },
    )?;
    Ok(Connection::open_with_flags(
        db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}
pub const EVIDENCE_PAGE: usize = 200;
/// Literal, parameterized substring query; OCR alternatives and speech retain separate source labels.
#[cfg(test)]
pub fn search_evidence(
    root: &Path,
    media: &[Media],
    allowed: Option<&std::collections::HashSet<String>>,
    scope: Scope,
    query: &str,
    key: Option<&str>,
    anchor: Option<u64>,
    tracks: [bool; 3],
    page: usize,
    cancel: &AtomicBool,
    progress: impl FnMut(usize, usize),
) -> Result<(Vec<Evidence>, usize)> {
    search_evidence_pooled(
        root, media, None, allowed, scope, query, key, anchor, tracks, page, cancel, progress,
    )
}

pub fn search_evidence_pooled(
    root: &Path,
    media: &[Media],
    routes: Option<&std::collections::HashMap<String, std::path::PathBuf>>,
    allowed: Option<&std::collections::HashSet<String>>,
    scope: Scope,
    query: &str,
    key: Option<&str>,
    anchor: Option<u64>,
    tracks: [bool; 3],
    page: usize,
    cancel: &AtomicBool,
    progress: impl FnMut(usize, usize),
) -> Result<(Vec<Evidence>, usize)> {
    let db = content_db(root, media, routes, cancel, progress)?;
    if let Some(keys) = allowed {
        // Filter the immutable index in memory; creating a snapshot for every UI filter would consume output space.
        db.execute_batch("PRAGMA temp_store=MEMORY; CREATE TEMP TABLE allowed_media (key TEXT PRIMARY KEY) WITHOUT ROWID;")?;
        let mut insert = db.prepare("INSERT INTO allowed_media (key) VALUES (?1)")?;
        for key in keys {
            safety::check_cancel(cancel)?;
            insert.execute([key])?;
        }
    }
    let query = query.trim().to_lowercase();
    let key = key.unwrap_or("");
    let scope = scope.key();
    let anchor = anchor.unwrap_or(0);
    let filter="WHERE (?1='' OR source=?1 OR (?1='tag' AND source='source_tag') OR (?1='ocr' AND source IN ('ocr_alt','ocr_legacy','ocr_image','ocr_image_alt'))) AND instr(folded,?2)>0 AND (?3='' OR (key=?3 AND source!='filename')) AND (end>=?4 OR requested_end>=?4 OR time_basis='audio_relative') AND (source NOT IN ('ocr_alt','ocr_image_alt') OR ?2!='') AND ((source IN ('ocr','ocr_alt','ocr_legacy','ocr_image','ocr_image_alt') AND ?5) OR (source='speech' AND ?6) OR (source='sound' AND ?7) OR source IN ('filename','tag','visual','source_tag','annotation'))";
    let filter = format!(
        "{filter}{}",
        if allowed.is_some() {
            " AND key IN (SELECT key FROM allowed_media)"
        } else {
            ""
        }
    );
    // SQLite instr treats an empty needle as a match; underscores and percent are literal.
    let count: u64 = db.query_row(
        &format!("SELECT count(*) FROM evidence {filter}"),
        params![scope, query, key, anchor, tracks[0], tracks[1], tracks[2]],
        |r| r.get(0),
    )?;
    let mut stmt=db.prepare(&format!("SELECT key,filename,source,start,end,requested_start,requested_end,text,time_basis FROM evidence {filter} ORDER BY filename,start,source,text,rowid LIMIT ?8 OFFSET ?9"))?;
    let mut result = Vec::new();
    for row in stmt.query_map(
        params![
            scope,
            query,
            key,
            anchor,
            tracks[0],
            tracks[1],
            tracks[2],
            EVIDENCE_PAGE as u64,
            page.saturating_mul(EVIDENCE_PAGE) as u64
        ],
        |r| {
            Ok(Evidence {
                key: r.get(0)?,
                filename: r.get(1)?,
                source: r.get(2)?,
                start: r.get(3)?,
                end: r.get(4)?,
                requested_start: r.get(5)?,
                requested_end: r.get(6)?,
                text: r.get(7)?,
                time_basis: r.get(8)?,
            })
        },
    )? {
        safety::check_cancel(cancel)?;
        result.push(row?);
    }
    safety::check_cancel(cancel)?;
    Ok((result, count as usize))
}

#[cfg(test)]
mod clock_tests {
    use super::*;
    #[test]
    fn audio_origin_uses_container_and_selected_stream() {
        let mut meta = serde_json::json!({"format":{"start_time":"1.0"},"streams":[{"codec_type":"video","start_time":"1.0"},{"codec_type":"audio","start_time":"2.25"},{"codec_type":"audio","start_time":"3.0"}]});
        assert_eq!(audio_origin_ms(&meta), Some(1250));
        meta["streams"][1]["start_time"] = serde_json::json!("0.5");
        assert_eq!(audio_origin_ms(&meta), None);
        meta["streams"][1]["start_time"] = serde_json::Value::Null;
        assert_eq!(audio_origin_ms(&meta), None);
    }
}
