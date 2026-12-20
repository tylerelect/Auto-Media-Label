//! Independent sampled on-screen text artifacts. No speech or model inference.
use crate::{
    config::Config,
    pipeline::{self, Saved, Stage},
    process::MediaSandbox,
    safety,
    webdav::{self, Dav, Media},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, BufWriter, Write},
    path::Path,
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};

const VERSION: &str = "video-ocr-interval-v5";
const FILE_VERSION: &str = "video-ocr-file-v6";
const LEGACY_V4: &str = "video-ocr-1hz-v4";
fn default_interval() -> u64 {
    1000
}
// Older reports retain the same sample/interval schema and remain readable.
// The new sampling fingerprint prevents their reuse for newly requested work.
const LEGACY_V2: &str = "video-ocr-1hz-v2";
const LEGACY_V3: &str = "video-ocr-1hz-v3";
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Timing {
    completed: bool,
    decode_ms: f64,
    recognition_ms: f64,
    #[serde(default)]
    videotoolbox_attempt_successes: u64,
    #[serde(default)]
    software_batches: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    screenshot_storage: Option<ScreenshotStorage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    normalized_canvas_px: Option<u32>,
}
/// Successful file-based attempt only. Logical PNG bytes, excluding the
/// filesystem overhead, sidecars, previous attempts and in-memory frames.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ScreenshotStorage {
    files_written: u64,
    cumulative_bytes: u64,
    live_bytes: u64,
    peak_live_bytes: u64,
    largest_file_bytes: u64,
}
impl ScreenshotStorage {
    fn wrote(&mut self, bytes: u64) -> Result<()> {
        self.files_written = self
            .files_written
            .checked_add(1)
            .context("Screenshot count overflow")?;
        self.cumulative_bytes = self
            .cumulative_bytes
            .checked_add(bytes)
            .context("Screenshot byte count overflow")?;
        self.live_bytes = self
            .live_bytes
            .checked_add(bytes)
            .context("Screenshot live byte count overflow")?;
        self.peak_live_bytes = self.peak_live_bytes.max(self.live_bytes);
        self.largest_file_bytes = self.largest_file_bytes.max(bytes);
        Ok(())
    }
    fn removed(&mut self, bytes: u64) -> Result<()> {
        self.live_bytes = self
            .live_bytes
            .checked_sub(bytes)
            .context("Screenshot accounting underflow")?;
        Ok(())
    }
}
fn mode(c: &Config) -> &str {
    if c.ocr_language_correction {
        "corrected"
    } else {
        "raw"
    }
}
const FILES: &[&str] = &["samples.jsonl", "intervals.jsonl", "ocr.csv", "ocr.txt"];
const SCREENSHOT_FILES: &[&str] = &[
    "samples.jsonl",
    "intervals.jsonl",
    "ocr.csv",
    "ocr.txt",
    "frames.jsonl",
    "samples.csv",
];
/// The sidecar is itself hashed by the manifest; retained images are validated
/// individually, not trusted merely because they exist in the run directory.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameRecord {
    requested_ms: u64,
    timestamp_ms: Option<u64>,
    frame_id: Option<u64>,
    pts_ticks: Option<i64>,
    time_base: Option<(i64, i64)>,
    origin_seconds: Option<f64>,
    image_bytes: Option<u64>,
    image_sha256: Option<String>,
    retained: bool,
}
impl FrameRecord {
    fn missing(requested_ms: u64) -> Self {
        Self {
            requested_ms,
            timestamp_ms: None,
            frame_id: None,
            pts_ticks: None,
            time_base: None,
            origin_seconds: None,
            image_bytes: None,
            image_sha256: None,
            retained: false,
        }
    }
    fn path(run: &Path, requested_ms: u64) -> std::path::PathBuf {
        run.join("frames").join(format!("{requested_ms:012}ms.png"))
    }
    fn validate(&self, run: &Path, sample: &Sample, keep: bool, cancel: &AtomicBool) -> Result<()> {
        ensure!(
            self.requested_ms == sample.requested_ms
                && self.timestamp_ms == sample.timestamp_ms
                && self.frame_id == sample.frame_id,
            "OCR frame mapping disagrees with observation"
        );
        if sample.status == "missing" {
            ensure!(
                matches!(std::fs::symlink_metadata(Self::path(run, self.requested_ms)), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
                "Unexpected screenshot for missing slot"
            );
            ensure!(
                self.pts_ticks.is_none()
                    && self.time_base.is_none()
                    && self.origin_seconds.is_none()
                    && self.image_bytes.is_none()
                    && self.image_sha256.is_none()
                    && !self.retained,
                "Missing slot has image evidence"
            );
            return Ok(());
        }
        let (num, den) = self.time_base.context("Missing screenshot time base")?;
        let origin = self.origin_seconds.context("Missing screenshot origin")?;
        let ticks = self.pts_ticks.context("Missing screenshot PTS")?;
        let time = ticks as f64 * (num as f64 / den as f64) - origin;
        ensure!(
            num > 0
                && den > 0
                && origin.is_finite()
                && time.is_finite()
                && time >= -0.0000005
                && Some((time * 1000.).round() as u64) == sample.timestamp_ms,
            "Screenshot PTS mismatch"
        );
        let len = self.image_bytes.context("Missing screenshot size")?;
        let hash = self
            .image_sha256
            .as_deref()
            .context("Missing screenshot hash")?;
        ensure!(
            len > 0
                && len <= 128 * 1024 * 1024
                && hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
                && self.retained == keep,
            "Invalid screenshot evidence"
        );
        let path = Self::path(run, self.requested_ms);
        if keep {
            ensure!(
                safety::open_artifact(&path)?.metadata()?.len() == len
                    && safety::hash_artifact(&path, cancel)? == hash,
                "Retained screenshot changed"
            );
        } else {
            ensure!(
                matches!(std::fs::symlink_metadata(&path), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
                "Unexpected retained scratch screenshot"
            );
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub label: String,
    pub score: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub label: String,
    pub normalized: String,
    pub score: f32,
    pub bbox: [f64; 4],
    pub alternatives: Vec<Candidate>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub requested_ms: u64,
    pub timestamp_ms: Option<u64>,
    pub frame_id: Option<u64>,
    pub status: String,
    pub text: Vec<Line>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    duration_ms: f64,
    expected_samples: u64,
    #[serde(default = "default_interval")]
    sample_interval_ms: u64,
    revision: u32,
    os_version: String,
    decoder: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    pub text: String,
    pub first_observed_ms: u64,
    pub last_observed_ms: u64,
    pub first_requested_ms: u64,
    pub last_requested_ms: u64,
    pub observation_count: u64,
}
fn normalized(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn valid_label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 65536 && !s.contains('\0')
}
fn validate_profile(p: &Profile) -> Result<()> {
    ensure!(
        p.duration_ms.is_finite()
            && p.duration_ms > 0.
            && p.duration_ms <= 31_536_000_000.
            && (100..=60_000).contains(&p.sample_interval_ms)
            && p.expected_samples == (p.duration_ms / p.sample_interval_ms as f64).ceil() as u64
            && p.revision > 0
            && !p.os_version.is_empty()
            && matches!(p.decoder.as_str(), "avfoundation" | "ffmpeg"),
        "Invalid OCR profile"
    );
    Ok(())
}
/// Reject malformed timestamps, invalid confidence/boxes and inconsistent repeats before writing or indexing.
fn validate_sample(s: &Sample, index: u64, prev: Option<&Sample>, interval: u64) -> Result<()> {
    ensure!(
        index.checked_mul(interval) == Some(s.requested_ms),
        "Invalid OCR sample slot"
    );
    match s.status.as_str() {
        "missing" => ensure!(
            s.timestamp_ms.is_none() && s.frame_id.is_none() && s.text.is_empty(),
            "Invalid missing sample"
        ),
        "ok" => {
            let t = s.timestamp_ms.context("Missing actual OCR timestamp")?;
            let id = s.frame_id.context("Missing OCR frame id")?;
            ensure!(t <= s.requested_ms, "OCR frame after requested slot");
            if let Some(p) = prev.filter(|p| p.status == "ok") {
                ensure!(
                    p.timestamp_ms.unwrap() <= t && p.frame_id.unwrap() <= id,
                    "Unordered OCR frames"
                );
                if p.frame_id == Some(id) {
                    ensure!(
                        p.timestamp_ms == Some(t) && p.text == s.text,
                        "Inconsistent repeated OCR frame"
                    );
                }
            }
            validate_lines(&s.text)?;
        }
        _ => anyhow::bail!("Unknown OCR sample status"),
    }
    Ok(())
}
pub(crate) fn validate_lines(lines: &[Line]) -> Result<()> {
    for l in lines {
        ensure!(
            valid_label(&l.label)
                && valid_label(&l.normalized)
                && (0.0..=1.0).contains(&l.score)
                && l.bbox
                    .iter()
                    .all(|v| v.is_finite() && (-0.001..=1.001).contains(v))
                && l.bbox[2] >= 0.
                && l.bbox[3] >= 0.
                && l.bbox[0] + l.bbox[2] <= 1.002
                && l.bbox[1] + l.bbox[3] <= 1.002
                && l.alternatives.len() <= 2
                && l.alternatives
                    .iter()
                    .all(|a| valid_label(&a.label) && (0.0..=1.0).contains(&a.score)),
            "Invalid OCR detection"
        );
    }
    Ok(())
}
fn compatible(a: &[f64; 4], b: &[f64; 4]) -> bool {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    w > 0. && h > 0. && w * h >= 0.5 * (a[2] * a[3]).max(b[2] * b[3])
}
#[derive(Default)]
/// Only consecutive observations merge. The active set is bounded by one frame, not clip length.
struct Merger {
    active: Vec<(Interval, [f64; 4], String)>,
}
impl Merger {
    fn add(&mut self, s: &Sample) -> Vec<Interval> {
        let mut old = std::mem::take(&mut self.active);
        if let Some(t) = s.timestamp_ms {
            for l in &s.text {
                let canonical = normalized(&l.normalized);
                let found = old
                    .iter()
                    .position(|(_, b, n)| n == &canonical && compatible(b, &l.bbox));
                let mut i = found.map(|p| old.remove(p).0).unwrap_or_else(|| Interval {
                    text: l.label.clone(),
                    first_observed_ms: t,
                    last_observed_ms: t,
                    first_requested_ms: s.requested_ms,
                    last_requested_ms: s.requested_ms,
                    observation_count: 0,
                });
                i.last_observed_ms = t;
                i.last_requested_ms = s.requested_ms;
                i.observation_count += 1;
                self.active.push((i, l.bbox, canonical));
            }
        }
        old.into_iter().map(|(i, _, _)| i).collect()
    }
    fn finish(&mut self) -> Vec<Interval> {
        std::mem::take(&mut self.active)
            .into_iter()
            .map(|(i, _, _)| i)
            .collect()
    }
}
pub(crate) fn csv_text(s: &str) -> String {
    let prefix =
        if s.trim_start().starts_with(['=', '+', '-', '@']) || s.starts_with(['\t', '\r', '\n']) {
            "'"
        } else {
            ""
        };
    format!("\"{}{}\"", prefix, s.replace('"', "\"\""))
}
fn csv_row(i: &Interval) -> String {
    format!(
        "{},{},{},{},{},{}\n",
        i.first_observed_ms,
        i.last_observed_ms,
        i.first_requested_ms,
        i.last_requested_ms,
        i.observation_count,
        csv_text(&i.text)
    )
}
fn timestamp(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
fn sample_text(s: &Sample) -> String {
    let slot = timestamp(s.requested_ms);
    let time = match s.timestamp_ms {
        Some(t) if t != s.requested_ms => format!("{} (sample {slot})", timestamp(t)),
        Some(_) => slot,
        None => format!("sample {slot}"),
    };
    let body = if s.status == "missing" {
        "(missing frame)".into()
    } else if s.text.is_empty() {
        "(no text detected)".into()
    } else {
        s.text
            .iter()
            .map(|line| line.label.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!("[{time}] {body}\n")
}
const SAMPLE_CSV_HEADER: &str = "requested_ms,actual_ms,status,text,confidence\n";
fn sample_csv_row(s: &Sample) -> Result<String> {
    let text = s
        .text
        .iter()
        .map(|line| line.label.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let scores = serde_json::to_string(&s.text.iter().map(|line| line.score).collect::<Vec<_>>())?;
    Ok(format!(
        "{},{},{},{},{}\n",
        s.requested_ms,
        s.timestamp_ms.map(|v| v.to_string()).unwrap_or_default(),
        s.status,
        csv_text(&text),
        csv_text(&scores)
    ))
}
const CSV_HEADER: &str = "first_observed_ms,last_observed_ms,first_requested_ms,last_requested_ms,observation_count,text\n";
/// Raw observations, merged JSONL and CSV are produced together and synced before a successful manifest.
struct Writer {
    samples: BufWriter<safety::GuardedFile>,
    intervals: BufWriter<safety::GuardedFile>,
    csv: BufWriter<safety::GuardedFile>,
    text: BufWriter<safety::GuardedFile>,
    interval: u64,
    merger: Merger,
    count: u64,
    missing: u64,
    prev: Option<Sample>,
}
impl Writer {
    fn new(run: &Path, interval: u64) -> Result<Self> {
        let mut csv = BufWriter::new(safety::create_new(&run.join("ocr.csv"))?);
        csv.write_all(CSV_HEADER.as_bytes())?;
        Ok(Self {
            samples: BufWriter::new(safety::create_new(&run.join("samples.jsonl"))?),
            intervals: BufWriter::new(safety::create_new(&run.join("intervals.jsonl"))?),
            csv,
            text: BufWriter::new(safety::create_new(&run.join("ocr.txt"))?),
            interval,
            merger: Merger::default(),
            count: 0,
            missing: 0,
            prev: None,
        })
    }
    fn emit(&mut self, intervals: Vec<Interval>) -> Result<()> {
        for i in intervals {
            serde_json::to_writer(&mut self.intervals, &i)?;
            self.intervals.write_all(b"\n")?;
            self.csv.write_all(csv_row(&i).as_bytes())?;
        }
        Ok(())
    }
    fn add(&mut self, s: Sample) -> Result<()> {
        validate_sample(&s, self.count, self.prev.as_ref(), self.interval)?;
        self.text.write_all(sample_text(&s).as_bytes())?;
        serde_json::to_writer(&mut self.samples, &s)?;
        self.samples.write_all(b"\n")?;
        let intervals = self.merger.add(&s);
        self.emit(intervals)?;
        self.count += 1;
        if s.status == "missing" {
            self.missing += 1;
        } else {
            self.prev = Some(s);
        }
        Ok(())
    }
    fn finish(mut self, p: &Profile) -> Result<u64> {
        ensure!(
            self.count == p.expected_samples && self.missing < self.count,
            "Incomplete or entirely missing OCR coverage"
        );
        let intervals = self.merger.finish();
        self.emit(intervals)?;
        self.samples.flush()?;
        self.intervals.flush()?;
        self.csv.flush()?;
        self.text.flush()?;
        self.text.get_ref().sync_all()?;
        self.samples.get_ref().sync_all()?;
        self.intervals.get_ref().sync_all()?;
        self.csv.get_ref().sync_all()?;
        Ok(self.missing)
    }
}
/// Replay merging from the authoritative observations and compare derived bytes; hashes alone do not verify semantics.
pub fn validate_saved(s: &Saved, cancel: &AtomicBool) -> Result<()> {
    let p: Profile = serde_json::from_value(s.artifact.detail["profile"].clone())?;
    validate_profile(&p)?;
    ensure!(
        (s.artifact.detail["algorithm"] == VERSION
            || s.artifact.detail["algorithm"] == FILE_VERSION
            || s.artifact.detail["algorithm"] == LEGACY_V4
            || s.artifact.detail["algorithm"] == LEGACY_V2
            || s.artifact.detail["algorithm"] == LEGACY_V3)
            && (s.artifact.duration * 1000. - p.duration_ms).abs() < 0.01,
        "Invalid OCR manifest"
    );
    let mut raw = BufReader::new(safety::open_artifact(&s.path.join("samples.jsonl"))?).lines();
    let mut intervals =
        BufReader::new(safety::open_artifact(&s.path.join("intervals.jsonl"))?).lines();
    let mut csv = BufReader::new(safety::open_artifact(&s.path.join("ocr.csv"))?);
    let mut header = String::new();
    csv.read_line(&mut header)?;
    ensure!(header == CSV_HEADER, "Invalid OCR CSV header");
    let mut text = if s.artifact.detail["algorithm"] == VERSION
        || s.artifact.detail["algorithm"] == FILE_VERSION
    {
        ensure!(
            s.artifact.files.contains_key("ocr.txt"),
            "Missing OCR text hash"
        );
        Some(BufReader::new(safety::open_artifact(
            &s.path.join("ocr.txt"),
        )?))
    } else {
        ensure!(p.sample_interval_ms == 1000, "Legacy OCR requires 1 Hz");
        None
    };
    let mut frames = if s.artifact.detail["algorithm"] == FILE_VERSION {
        ensure!(
            s.artifact.files.contains_key("frames.jsonl")
                && s.artifact.files.contains_key("samples.csv")
                && p.decoder == "ffmpeg",
            "Missing screenshot mapping hash"
        );
        Some(BufReader::new(safety::open_artifact(&s.path.join("frames.jsonl"))?).lines())
    } else {
        None
    };
    let mut sample_csv = if frames.is_some() {
        let mut reader = BufReader::new(safety::open_artifact(&s.path.join("samples.csv"))?);
        let mut header = String::new();
        reader.read_line(&mut header)?;
        ensure!(header == SAMPLE_CSV_HEADER, "Invalid sample CSV header");
        Some(reader)
    } else {
        None
    };
    let keep = if frames.is_some() {
        s.artifact.detail["keep_screenshots"]
            .as_bool()
            .context("Missing screenshot retention policy")?
    } else {
        false
    };
    let mut screenshot_storage = ScreenshotStorage::default();
    let mut merger = Merger::default();
    let mut prev = None;
    let mut missing = 0;
    let mut check = |items: Vec<Interval>| -> Result<()> {
        for i in items {
            safety::check_cancel(cancel)?;
            let actual: Interval =
                serde_json::from_str(&intervals.next().context("Missing OCR interval")??)?;
            ensure!(actual == i, "OCR interval mismatch");
            let expected = csv_row(&i);
            let mut b = vec![0; expected.len()];
            std::io::Read::read_exact(&mut csv, &mut b)?;
            ensure!(b.as_slice() == expected.as_bytes(), "OCR CSV mismatch");
        }
        Ok(())
    };
    for n in 0..p.expected_samples {
        safety::check_cancel(cancel)?;
        let sample: Sample = serde_json::from_str(&raw.next().context("Missing OCR sample")??)?;
        validate_sample(&sample, n, prev.as_ref(), p.sample_interval_ms)?;
        if let Some(frames) = &mut frames {
            let frame: FrameRecord =
                serde_json::from_str(&frames.next().context("Missing screenshot mapping row")??)?;
            frame.validate(&s.path, &sample, keep, cancel)?;
            if let Some(bytes) = frame.image_bytes {
                screenshot_storage.wrote(bytes)?;
                if !keep {
                    screenshot_storage.removed(bytes)?;
                }
            }
        }
        if let Some(csv) = &mut sample_csv {
            let expected = sample_csv_row(&sample)?;
            let mut bytes = vec![0; expected.len()];
            std::io::Read::read_exact(csv, &mut bytes)?;
            ensure!(bytes == expected.as_bytes(), "OCR sample CSV mismatch");
        }
        if let Some(text) = &mut text {
            let expected = sample_text(&sample);
            let mut bytes = vec![0; expected.len()];
            std::io::Read::read_exact(text, &mut bytes)?;
            ensure!(bytes == expected.as_bytes(), "OCR text mismatch");
        }
        check(merger.add(&sample))?;
        if sample.status == "missing" {
            missing += 1;
        } else {
            prev = Some(sample);
        }
    }
    check(merger.finish())?;
    drop(check);
    if let Some(text) = &mut text {
        ensure!(text.fill_buf()?.is_empty(), "Extra OCR text");
    }
    if let Some(frames) = &mut frames {
        ensure!(frames.next().is_none(), "Extra screenshot mapping rows");
    }
    if let Some(csv) = &mut sample_csv {
        ensure!(csv.fill_buf()?.is_empty(), "Extra OCR sample CSV rows");
    }
    if frames.is_some() {
        // Older file-mode reports do not contain the optional usage field.
        if !s.artifact.detail["screenshot_storage"].is_null() {
            let recorded: ScreenshotStorage =
                serde_json::from_value(s.artifact.detail["screenshot_storage"].clone())?;
            ensure!(
                recorded == screenshot_storage,
                "Screenshot storage receipt disagrees with frame mapping"
            );
        }
        let dir = safety::existing_dir(&s.path, Path::new("frames"))?
            .context("Missing screenshot directory")?;
        let mut count = 0u64;
        for entry in std::fs::read_dir(dir)? {
            safety::check_cancel(cancel)?;
            ensure!(
                entry?.file_type()?.is_file(),
                "Unexpected screenshot directory entry"
            );
            count += 1;
        }
        ensure!(
            count
                == if keep {
                    p.expected_samples - missing
                } else {
                    0
                },
            "Unexpected screenshot file count"
        );
    }
    ensure!(
        raw.next().is_none()
            && intervals.next().is_none()
            && csv.fill_buf()?.is_empty()
            && missing < p.expected_samples
            && s.artifact.detail["missing_samples"].as_u64() == Some(missing),
        "OCR coverage mismatch"
    );
    Ok(())
}
pub fn samples(
    saved: &Saved,
    cancel: &AtomicBool,
    mut sink: impl FnMut(Sample) -> Result<()>,
) -> Result<()> {
    for line in BufReader::new(safety::open_artifact(&saved.path.join("samples.jsonl"))?).lines() {
        safety::check_cancel(cancel)?;
        sink(serde_json::from_str(&line?)?)?;
    }
    Ok(())
}
pub fn intervals(
    saved: &Saved,
    cancel: &AtomicBool,
    mut sink: impl FnMut(Interval) -> Result<()>,
) -> Result<()> {
    for line in BufReader::new(safety::open_artifact(&saved.path.join("intervals.jsonl"))?).lines()
    {
        safety::check_cancel(cancel)?;
        sink(serde_json::from_str(&line?)?)?;
    }
    Ok(())
}
fn native(
    c: &Config,
    input: &Path,
    media: &Media,
    run: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32, &str),
) -> Result<(Profile, u64, Timing)> {
    let mut writer = Writer::new(run, c.sample_interval_ms)?;
    let mut profile: Option<Profile> = None;
    let mut complete: Option<Timing> = None;
    let args = vec![
        "video-ocr".into(),
        input.to_str().context("Non-UTF8 video path")?.into(),
        mode(c).into(),
        c.sample_interval_ms.to_string(),
        Path::new(&media.relative)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase(),
    ];
    MediaSandbox::default().stream_stdout(
        &c.native_helper,
        &args,
        cancel,
        Duration::from_secs(86400),
        &mut |line| {
            ensure!(complete.is_none(), "OCR data after completion");
            if profile.is_none() {
                let p: Profile = serde_json::from_str(line)?;
                validate_profile(&p)?;
                ensure!(
                    p.decoder == "avfoundation" && p.sample_interval_ms == c.sample_interval_ms,
                    "Unexpected OCR decoder or interval"
                );
                profile = Some(p);
            } else if serde_json::from_str::<serde_json::Value>(line)?
                .get("completed")
                .is_some()
            {
                let t: Timing = serde_json::from_str(line)?;
                ensure!(
                    t.completed
                        && t.decode_ms.is_finite()
                        && t.decode_ms >= 0.
                        && t.recognition_ms.is_finite()
                        && t.recognition_ms >= 0.,
                    "Invalid OCR timing"
                );
                complete = Some(t);
            } else {
                let p = profile.as_ref().unwrap();
                ensure!(writer.count < p.expected_samples, "Extra OCR sample");
                writer.add(serde_json::from_str(line)?)?;
                progress(
                    0.2 + 0.7 * writer.count as f32 / p.expected_samples as f32,
                    &format!(
                        "Text from video · {}/{} samples",
                        writer.count, p.expected_samples
                    ),
                );
            }
            Ok(())
        },
        || {
            crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)?;
            safety::free(run, c.min_free_gib, 0).map(|_| ())
        },
    )?;
    let timing = complete.context("OCR decoder did not finish")?;
    let p = profile.context("Missing OCR profile")?;
    let missing = writer.finish(&p)?;
    Ok((p, missing, timing))
}

pub(crate) struct ToolProfile {
    pub helper: String,
    pub ffmpeg: String,
    pub ffprobe: String,
    pub os: String,
    pub revision: serde_json::Value,
}
impl ToolProfile {
    pub fn read(c: &Config, cancel: &AtomicBool) -> Result<Self> {
        let helper = safety::executable_hash(&c.native_helper, cancel)?;
        let ffmpeg = safety::executable_hash(&c.ffmpeg, cancel)?;
        let ffprobe = safety::executable_hash(&c.ffprobe, cancel)?;
        let os = MediaSandbox::default()
            .short("/usr/bin/sw_vers", &["-buildVersion"], cancel)?
            .stdout;
        let revision: serde_json::Value = serde_json::from_str(
            &MediaSandbox::default()
                .short(&c.native_helper, &["ocr-profile"], cancel)?
                .stdout,
        )?;
        ensure!(
            revision["raw_frame_protocol"].as_u64() == Some(2)
                && revision["revision"].as_u64().is_some_and(|n| n > 0),
            "Rebuild the native Vision helper for persistent raw frame OCR (protocol 2)"
        );
        if c.ocr_file_extraction {
            ensure!(
                revision["image_file_protocol"].as_u64() == Some(1),
                "Rebuild native helper for file OCR protocol 1"
            );
        }
        Ok(Self {
            helper,
            ffmpeg,
            ffprobe,
            os,
            revision,
        })
    }
    pub fn fingerprint(
        &self,
        c: &Config,
        media: &Media,
        source_hash: &Option<String>,
    ) -> Result<String> {
        let identity = source_hash
            .clone()
            .unwrap_or_else(|| format!("strong-etag:{}", media.revision));
        let base = safety::hash_bytes(&serde_json::to_vec(&(
            VERSION,
            "video-track-end-v1",
            &identity,
            &media.revision,
            &self.helper,
            &self.ffmpeg,
            &self.ffprobe,
            &self.os,
            &self.revision,
            c.ocr_language_correction,
            c.ocr_interval(media),
        ))?);
        if c.ocr_file_extraction {
            if c.ocr_selected_png_encoding {
                Ok(safety::hash_bytes(&serde_json::to_vec(&(
                    base,
                    FILE_VERSION,
                    c.ocr_keep_screenshots,
                    "selected-png-v1",
                ))?))
            } else {
                Ok(safety::hash_bytes(&serde_json::to_vec(&(
                    base,
                    FILE_VERSION,
                    c.ocr_keep_screenshots,
                ))?))
            }
        } else {
            Ok(base)
        }
    }
}
/// Verify source and tools, select decoder, and publish a new immutable run only after successful validation.
pub fn analyze(
    c: &Config,
    root: &Path,
    dav: &Dav,
    media: &Media,
    cancel: &Arc<AtomicBool>,
    force: bool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Saved> {
    if media.is_still() {
        return crate::still_ocr::analyze(c, root, dav, media, cancel, force, progress);
    }
    let mut effective;
    let interval = c.ocr_interval(media);
    let c = if interval != c.sample_interval_ms {
        effective = c.clone();
        effective.sample_interval_ms = interval;
        &effective
    } else {
        c
    };
    let started = Instant::now();
    ensure!(
        (100..=60_000).contains(&c.sample_interval_ms),
        "OCR interval must be 100–60000 ms"
    );
    safety::free(root, c.min_free_gib, 0)?;
    dav.verify(media, cancel)?;
    ensure!(
        !c.direct_stream || c.mounted_source.is_empty(),
        "Choose either direct streaming or mounted input"
    );
    if c.direct_stream {
        ensure!(
            media.reliable && media.bytes.is_some_and(|n| n > 0),
            "Direct OCR requires a strong source ETag and known size"
        );
    }
    let (input, hash) = if c.direct_stream {
        (None, None)
    } else if c.mounted_source.is_empty() {
        let (path, hash) = webdav::cached_input(c, root, dav, media, cancel, |n| {
            progress(n * 0.15, "Downloading video")
        })?;
        (Some(path), Some(hash))
    } else {
        let path = webdav::mounted(c, media)?;
        ensure!(!path.starts_with(root), "Input overlaps output root");
        let hash = safety::hash_file(&path, cancel)?;
        (Some(path), Some(hash))
    };
    if !c.mounted_source.is_empty() {
        let (_, expected) =
            dav.original_hashes(media, cancel, |n| progress(n * 0.15, "Verifying mount"))?;
        ensure!(
            hash.as_ref() == Some(&expected),
            "Mounted original differs from WebDAV original"
        );
    }
    let identity = hash
        .clone()
        .unwrap_or_else(|| format!("strong-etag:{}", media.revision));
    let tool_profile = ToolProfile::read(c, cancel)?;
    let fingerprint = tool_profile.fingerprint(c, media, &hash)?;
    let ToolProfile {
        helper,
        ffmpeg,
        ffprobe,
        os,
        revision,
    } = tool_profile;
    if !force {
        if let Some(s) = pipeline::reusable(root, media, Stage::Ocr, None, &fingerprint, cancel)? {
            progress(1., "Reused validated text");
            return Ok(s);
        }
    }
    let prep_ms = started.elapsed().as_millis();
    let processing = Instant::now();
    let mut run = safety::new_media_run(root, Stage::Ocr.folder(), media)?;
    let native_error = if let Some(input) = input.as_ref().filter(|_| !c.ocr_file_extraction) {
        match native(c, input, media, &run, cancel, &mut progress) {
            Ok(result) => Ok(Some(result)),
            Err(error) if error.is::<crate::thermal::Interrupted>() => return Err(error),
            Err(error) => Err(format!("{error:#}")),
        }
    } else {
        Ok(None)
    };
    let (p, missing, timing, native_error) = match native_error {
        Ok(Some((p, missing, timing))) => (p, missing, timing, None),
        other => {
            let native_error = other.err();
            let attempt = |run: &Path, hardware, normalize, progress: &mut _| {
                let bridge = if input.is_none() {
                    Some(crate::stream::Bridge::start(dav, media, cancel.clone())?)
                } else {
                    None
                };
                let path = match &bridge {
                    Some(bridge) => bridge.url.as_str(),
                    None => input
                        .as_deref()
                        .and_then(Path::to_str)
                        .context("Non-UTF8 video path")?,
                };
                let result = fallback(
                    c,
                    path,
                    bridge.as_ref().map(|b| b.port),
                    run,
                    cancel,
                    &os,
                    &revision,
                    hardware,
                    normalize,
                    progress,
                )?;
                if let Some(bridge) = bridge {
                    bridge.finish()?;
                }
                Ok::<_, anyhow::Error>(result)
            };
            let retries = [(true, false), (false, false), (false, true)];
            let mut changed_layout = false;
            let mut failed = None;
            let mut completed = None;
            for (hardware, normalize) in retries {
                if (changed_layout && !normalize) || (!changed_layout && normalize) {
                    continue;
                }
                safety::check_cancel(cancel)?;
                safety::free(root, c.min_free_gib, 0)?;
                if native_error.is_some() || failed.is_some() {
                    run = safety::new_media_run(root, Stage::Ocr.folder(), media)?;
                }
                progress(
                    0.2,
                    if normalize {
                        "Video dimensions changed; retrying OCR with a fixed canvas"
                    } else if hardware {
                        "Trying FFmpeg with VideoToolbox"
                    } else {
                        "Trying FFmpeg with software decoding"
                    },
                );
                match attempt(&run, hardware, normalize, &mut progress) {
                    Ok(result) => {
                        completed = Some(result);
                        break;
                    }
                    Err(error) if error.is::<crate::thermal::Interrupted>() => return Err(error),
                    Err(error) => {
                        changed_layout = error.is::<ChangedFrameLayout>();
                        failed = Some(error);
                    }
                }
            }
            let (p, missing, timing) = match completed {
                Some(result) => result,
                None => {
                    return Err(failed.context("No FFmpeg OCR attempt ran")?).with_context(|| {
                        format!(
                            "OCR decoding failed{}",
                            native_error.as_ref().map_or_else(String::new, |e| format!(
                                " after native decoding failed: {e}"
                            ))
                        )
                    })
                }
            };
            (p, missing, timing, native_error)
        }
    };
    ensure!(
        revision["revision"].as_u64() == Some(p.revision as u64),
        "Vision revision changed"
    );
    let process_ms = processing.elapsed().as_millis();
    progress(0.94, "Validating OCR artifacts");
    dav.verify(media, cancel)?;
    if let Some(input) = &input {
        ensure!(
            Some(safety::hash_file(input, cancel)?) == hash,
            "Video changed during OCR"
        );
    }
    ensure!(
        safety::executable_hash(&c.native_helper, cancel)? == helper
            && safety::executable_hash(&c.ffmpeg, cancel)? == ffmpeg
            && safety::executable_hash(&c.ffprobe, cancel)? == ffprobe,
        "OCR tools changed during processing"
    );
    pipeline::commit(
        root,
        run,
        media,
        Stage::Ocr,
        fingerprint,
        identity,
        p.duration_ms / 1000.,
        if c.ocr_file_extraction {
            SCREENSHOT_FILES
        } else {
            FILES
        },
        serde_json::json!({"algorithm":if c.ocr_file_extraction { FILE_VERSION } else { VERSION },"keep_screenshots":c.ocr_file_extraction && c.ocr_keep_screenshots,"source_sha256":hash,"verification":if c.direct_stream {"strong-etag-conditional-range"} else {"local-sha256"},"profile":p,"missing_samples":missing,"helper_sha256":helper,"ffmpeg_sha256":ffmpeg,"ffprobe_sha256":ffprobe,"os_build":os.trim(),"native_error":native_error,"decoder_batches":{"videotoolbox_requested_success":timing.videotoolbox_attempt_successes,"software":timing.software_batches},"language_correction":c.ocr_language_correction,"screenshot_storage":timing.screenshot_storage,"normalized_canvas_px":timing.normalized_canvas_px,"png_encoding":if c.ocr_file_extraction { Some(if c.ocr_selected_png_encoding { "selected-png-v1" } else { "all-decoded-png" }) } else { None },"timing_ms":{"prepare":prep_ms,"decode":timing.decode_ms,"recognition":timing.recognition_ms,"processing_wall":process_ms,"total_before_commit":started.elapsed().as_millis()}}),
        cancel,
    )
}

// FFprobe reads container metadata only. FFmpeg decodes sequentially once per
// attempt, pairing unmodified source PTS with BGRA frames over bounded pipes.
// The previous frame is held until the next presentation boundary is known.
struct DecodedFrame {
    id: u64,
    pts: f64,
    pts_ticks: i64,
    time_base: (i64, i64),
    origin: f64,
    duration: Option<f64>,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}
fn number(v: &serde_json::Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|x| x.is_finite())
}
fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split_once(name)?.1.split_whitespace().next()
}
#[derive(Debug)]
struct ChangedFrameLayout;

impl std::fmt::Display for ChangedFrameLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FFmpeg video dimensions changed")
    }
}

impl std::error::Error for ChangedFrameLayout {}

fn source_dimensions(line: &str) -> Result<(u32, u32)> {
    let (w, h) = field(line, " s:")
        .context("Missing frame dimensions")?
        .split_once('x')
        .context("Invalid frame dimensions")?;
    Ok((w.parse()?, h.parse()?))
}

fn frame_info(
    tb: &str,
    line: &str,
    pixels: Vec<u8>,
    origin: f64,
    expected_id: u64,
    showinfo_offset: u64,
    previous_dimensions: Option<(u32, u32)>,
    canvas: Option<u32>,
) -> Result<(DecodedFrame, u64)> {
    let (num, den) = tb.split_once('/').context("Invalid FFmpeg time base")?;
    let num: i64 = num.parse()?;
    let den: i64 = den.parse()?;
    ensure!(num > 0 && den > 0, "Invalid FFmpeg time base");
    let showinfo_id: u64 = field(line, " n:")
        .context("Missing frame number")?
        .parse()?;
    let pts_ticks: i64 = field(line, " pts:")
        .context("Missing decoded PTS")?
        .parse()?;
    let scale = num as f64 / den as f64;
    let pts = pts_ticks as f64 * scale - origin;
    // ffprobe prints container origin to microsecond precision. Snap only
    // sub-microsecond rounding errors at integer-millisecond boundaries.
    let rounded_ms = (pts * 1000.).round() / 1000.;
    let pts = if (pts - rounded_ms).abs() <= 0.0000005 {
        rounded_ms
    } else {
        pts
    };
    let duration = field(line, " duration:")
        .and_then(|x| x.parse::<i64>().ok())
        .filter(|&x| x > 0)
        .map(|x| x as f64 * scale);
    let (width, height) = source_dimensions(line)?;
    let showinfo_offset = if showinfo_id.checked_add(showinfo_offset) == Some(expected_id) {
        showinfo_offset
    } else if showinfo_id == 0 && previous_dimensions.is_some_and(|old| old != (width, height)) {
        expected_id
    } else {
        anyhow::bail!("FFmpeg frame number discontinuity")
    };
    ensure!(
        pts.is_finite()
            && width > 0
            && height > 0
            && width <= 16384
            && height <= 16384
            && (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|n| n <= 128 * 1024 * 1024),
        "FFmpeg frame layout changed"
    );
    let (width, height) = canvas.map_or((width, height), |edge| (edge, edge));
    match field(line, " fmt:") {
        Some("bgra") => ensure!(
            (width as usize) * (height as usize) * 4 == pixels.len(),
            "Invalid raw image length"
        ),
        Some("rgba") => {
            ensure!(
                pixels.len() >= 33
                    && pixels.starts_with(b"\x89PNG\r\n\x1a\n")
                    && &pixels[12..16] == b"IHDR",
                "Invalid screenshot PNG"
            );
            ensure!(
                u32::from_be_bytes(pixels[16..20].try_into()?) == width
                    && u32::from_be_bytes(pixels[20..24].try_into()?) == height,
                "Screenshot dimensions differ from showinfo"
            );
        }
        _ => anyhow::bail!("Unsupported decoded frame format"),
    }
    Ok((
        DecodedFrame {
            id: expected_id,
            pts,
            pts_ticks,
            time_base: (num, den),
            origin,
            duration,
            width,
            height,
            pixels,
        },
        showinfo_offset,
    ))
}
/// End of an observed presentation window, not a claim that the next frame
/// fills an explicit gap. Bound by both declared duration and next PTS.
fn presentation_end(
    pts: f64,
    duration: Option<f64>,
    next: Option<f64>,
    track_end: Option<f64>,
) -> f64 {
    let explicit = duration
        .filter(|d| d.is_finite() && *d > 0.)
        .map(|d| pts + d);
    [explicit, next, track_end]
        .into_iter()
        .flatten()
        .reduce(f64::min)
        .unwrap_or(pts)
}

/// Hold one frame until the following PTS is known; recognize only frames covering a requested slot.
struct FrameSampler<'a> {
    writer: Writer,
    profile: &'a Profile,
    c: &'a Config,
    cancel: &'a AtomicBool,
    previous: Option<DecodedFrame>,
    next_id: u64,
    showinfo_offset: u64,
    source_dimensions: Option<(u32, u32)>,
    canvas: Option<u32>,
    image_cache: Option<(String, u32, u32, Vec<Line>)>,
    recognition_ms: f64,
    worker: Option<crate::process::RawOcrWorker>,
    run: &'a Path,
    frame_map: Option<BufWriter<safety::GuardedFile>>,
    sample_csv: Option<BufWriter<safety::GuardedFile>>,
    screenshot_storage: ScreenshotStorage,
    encoder: Option<crate::process::PngEncoder>,
}
impl FrameSampler<'_> {
    fn consume(
        &mut self,
        frame: DecodedFrame,
        next: Option<f64>,
        final_end: Option<f64>,
        progress: &mut impl FnMut(f32, &str),
    ) -> Result<()> {
        // Respect explicit presentation gaps and clamp overlapping frames at the next PTS.
        // At EOF, use video-track timing rather than extending into an audio-only tail.
        let end = presentation_end(frame.pts, frame.duration, next, final_end);
        let mut pixels = Some(frame.pixels);
        let mut encoded = !(self.c.ocr_file_extraction && self.c.ocr_selected_png_encoding);
        let mut lines: Option<Vec<Line>> = None;
        while self.writer.count < self.profile.expected_samples {
            safety::check_cancel(self.cancel)?;
            let requested_ms = self.writer.count * self.profile.sample_interval_ms;
            let t = requested_ms as f64 / 1000.;
            if next.is_some_and(|n| t >= n) {
                break;
            }
            let mut mapping = FrameRecord::missing(requested_ms);
            let sample = if frame.pts >= 0. && frame.pts <= t && (t < end || t == frame.pts) {
                let mut scratch = None;
                let mut image_path = None;
                if self.frame_map.is_some() {
                    if !encoded {
                        let dimensions = (frame.width, frame.height);
                        if self
                            .encoder
                            .as_ref()
                            .is_some_and(|encoder| encoder.dimensions != dimensions)
                        {
                            self.encoder.take().unwrap().finish(self.cancel)?;
                        }
                        if self.encoder.is_none() {
                            self.encoder = Some(crate::process::PngEncoder::start(
                                &self.c.ffmpeg,
                                frame.width,
                                frame.height,
                                self.cancel,
                            )?);
                        }
                        let image = self
                            .encoder
                            .as_mut()
                            .context("Missing PNG encoder")?
                            .encode(
                                pixels.take().context("Missing selected frame")?,
                                self.cancel,
                            )?;
                        pixels = Some(image);
                        encoded = true;
                    }
                    let data = pixels.as_ref().context("Missing screenshot bytes")?;
                    let path = FrameRecord::path(self.run, requested_ms);
                    safety::free(self.run, self.c.min_free_gib, data.len() as u64)?;
                    let mut output = safety::create_new(&path)?;
                    output.write_all(data)?;
                    output.sync_all()?;
                    self.screenshot_storage.wrote(data.len() as u64)?;
                    mapping = FrameRecord {
                        requested_ms,
                        timestamp_ms: Some((frame.pts * 1000.).round() as u64),
                        frame_id: Some(frame.id),
                        pts_ticks: Some(frame.pts_ticks),
                        time_base: Some(frame.time_base),
                        origin_seconds: Some(frame.origin),
                        image_bytes: Some(data.len() as u64),
                        image_sha256: Some(safety::hash_bytes(data)),
                        retained: self.c.ocr_keep_screenshots,
                    };
                    scratch = Some(output);
                    image_path = Some(path);
                }
                if lines.is_none() {
                    let digest =
                        safety::hash_bytes(pixels.as_ref().context("Missing sampled image")?);
                    if let Some((old, w, h, cached)) = &self.image_cache {
                        if old == &digest && *w == frame.width && *h == frame.height {
                            lines = Some(cached.clone());
                        }
                    }
                    if lines.is_none() {
                        let start = Instant::now();
                        if self.worker.is_none() {
                            self.worker = Some(if self.frame_map.is_some() {
                                crate::process::RawOcrWorker::start_images(
                                    &self.c.native_helper,
                                    mode(self.c),
                                    self.cancel,
                                )?
                            } else {
                                crate::process::RawOcrWorker::start(
                                    &self.c.native_helper,
                                    mode(self.c),
                                    self.cancel,
                                )?
                            });
                        }
                        let worker = self.worker.as_mut().context("Missing OCR worker")?;
                        let guard = || {
                            crate::thermal::check_active(
                                &self.c.native_helper,
                                &self.c.thermal_policy,
                                self.cancel,
                                false,
                            )
                        };
                        let output = if let Some(path) = &image_path {
                            worker.recognize_file(path, self.cancel, guard)?
                        } else {
                            worker.recognize(
                                frame.width,
                                frame.height,
                                pixels.take().context("Missing sampled pixels")?,
                                self.cancel,
                                guard,
                            )?
                        };
                        self.recognition_ms += start.elapsed().as_secs_f64() * 1000.;
                        let recognized: Vec<Line> = serde_json::from_str(&output)?;
                        self.image_cache =
                            Some((digest, frame.width, frame.height, recognized.clone()));
                        lines = Some(recognized);
                    }
                }
                let sample = Sample {
                    requested_ms,
                    timestamp_ms: Some((frame.pts * 1000.).round() as u64),
                    frame_id: Some(frame.id),
                    status: "ok".into(),
                    text: lines.as_ref().unwrap().clone(),
                };
                validate_sample(
                    &sample,
                    self.writer.count,
                    self.writer.prev.as_ref(),
                    self.profile.sample_interval_ms,
                )?;
                if let Some(path) = image_path {
                    ensure!(
                        safety::hash_artifact(&path, self.cancel)?
                            == mapping.image_sha256.as_deref().unwrap(),
                        "Screenshot changed during recognition"
                    );
                }
                if let Some(file) = scratch {
                    if !self.c.ocr_keep_screenshots {
                        file.remove_scratch()?;
                        self.screenshot_storage.removed(
                            mapping
                                .image_bytes
                                .context("Missing screenshot byte count")?,
                        )?;
                    }
                }
                sample
            } else {
                Sample {
                    requested_ms,
                    timestamp_ms: None,
                    frame_id: None,
                    status: "missing".into(),
                    text: vec![],
                }
            };
            if let Some(map) = &mut self.frame_map {
                serde_json::to_writer(&mut *map, &mapping)?;
                map.write_all(b"\n")?;
            }
            if let Some(csv) = &mut self.sample_csv {
                csv.write_all(sample_csv_row(&sample)?.as_bytes())?;
            }
            self.writer.add(sample)?;
            progress(
                0.2 + 0.7 * self.writer.count as f32 / self.profile.expected_samples as f32,
                &format!(
                    "Text from video · {}/{} samples (FFmpeg)",
                    self.writer.count, self.profile.expected_samples
                ),
            );
        }
        Ok(())
    }
    fn push(
        &mut self,
        tb: &str,
        info: &str,
        pixels: Vec<u8>,
        origin: f64,
        progress: &mut impl FnMut(f32, &str),
    ) -> Result<()> {
        let dimensions = source_dimensions(info)?;
        if self.canvas.is_none() && self.source_dimensions.is_some_and(|old| old != dimensions) {
            return Err(ChangedFrameLayout.into());
        }
        let (current, offset) = frame_info(
            tb,
            info,
            pixels,
            origin,
            self.next_id,
            self.showinfo_offset,
            self.source_dimensions,
            self.canvas,
        )?;
        self.source_dimensions = Some(dimensions);
        self.showinfo_offset = offset;
        self.next_id += 1;
        if let Some(old) = self.previous.take() {
            ensure!(current.pts >= old.pts, "Nonmonotonic FFmpeg PTS");
            self.consume(old, Some(current.pts), None, progress)?;
        }
        self.previous = Some(current);
        Ok(())
    }
}
fn fallback(
    c: &Config,
    path: &str,
    bridge_port: Option<u16>,
    run: &Path,
    cancel: &AtomicBool,
    os: &str,
    revision: &serde_json::Value,
    hardware: bool,
    normalize: bool,
    progress: &mut impl FnMut(f32, &str),
) -> Result<(Profile, u64, Timing)> {
    let meta = pipeline::probe_input(c, path, bridge_port, cancel)?;
    let streams = meta["streams"].as_array().context("Missing streams")?;
    let stream = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .context("No video stream")?;
    let index = stream["index"]
        .as_u64()
        .context("Video stream index missing")?;
    let origin = number(&meta["format"]["start_time"]).unwrap_or(0.);
    let track_end = number(&stream["duration"])
        .map(|duration| number(&stream["start_time"]).unwrap_or(origin) - origin + duration)
        .filter(|end| *end > 0.);
    let duration = track_end
        .or_else(|| number(&meta["format"]["duration"]))
        .context("Video duration missing")?;
    let p = Profile {
        duration_ms: duration * 1000.,
        expected_samples: (duration * 1000. / c.sample_interval_ms as f64).ceil() as u64,
        sample_interval_ms: c.sample_interval_ms,
        revision: revision["revision"]
            .as_u64()
            .context("OCR revision missing")?
            .try_into()?,
        os_version: os.trim().into(),
        decoder: "ffmpeg".into(),
    };
    validate_profile(&p)?;
    let w = stream["width"].as_u64().context("Missing video width")?;
    let h = stream["height"].as_u64().context("Missing video height")?;
    ensure!(
        w > 0 && h > 0 && w <= 16384 && h <= 16384,
        "Unsupported video dimensions"
    );
    let frame_bytes: usize = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .context("Invalid raw frame size")?
        .try_into()?;
    ensure!(
        frame_bytes <= 128 * 1024 * 1024,
        "Decoded frame exceeds 128 MiB limit"
    );
    let canvas = normalize.then(|| w.max(h).min(4096) as u32);
    let frame_bytes = canvas.map_or(frame_bytes, |edge| edge as usize * edge as usize * 4);
    let end = track_end
        .or_else(|| (!streams.iter().any(|s| s["codec_type"] == "audio")).then_some(duration));
    let protocol = if bridge_port.is_some() {
        "http,tcp"
    } else {
        "file,pipe"
    };
    // Each hardware/software attempt gets a separate immutable run directory.
    // The caller publishes only the successfully validated one.
    fallback_decode(
        c,
        path,
        bridge_port,
        run,
        cancel,
        progress,
        &p,
        index,
        origin,
        end,
        frame_bytes,
        canvas,
        protocol,
        hardware,
    )
}
/// One FFmpeg reader per attempt, one lazy Vision worker per video; file mode
/// optionally encodes only sampled raw frames using a persistent PNG worker.
fn fallback_decode(
    c: &Config,
    path: &str,
    bridge_port: Option<u16>,
    run: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32, &str),
    p: &Profile,
    index: u64,
    origin: f64,
    end: Option<f64>,
    frame_bytes: usize,
    canvas: Option<u32>,
    protocol: &str,
    hardware: bool,
) -> Result<(Profile, u64, Timing)> {
    let start = Instant::now();
    let all_frame_png = c.ocr_file_extraction && !c.ocr_selected_png_encoding;
    let mut args = [
        "-nostdin",
        "-v",
        "info",
        "-nostats",
        "-xerror",
        "-copyts",
        "-protocol_whitelist",
        protocol,
    ]
    .map(str::to_owned)
    .to_vec();
    if bridge_port.is_some() {
        args.extend(["-format_whitelist".into(), pipeline::STREAM_FORMATS.into()]);
    }
    if hardware {
        args.extend(["-hwaccel".into(), "videotoolbox".into()]);
    }
    let pix_fmt = if all_frame_png { "rgba" } else { "bgra" };
    let mut filter = format!("format={pix_fmt},showinfo=checksum=0");
    // Log original dimensions and PTS before padding the transport to a fixed size.
    if let Some(edge) = canvas {
        filter.push_str(&format!(
            ",scale=w='min(iw,{edge})':h='min(ih,{edge})':force_original_aspect_ratio=decrease,pad={edge}:{edge}:(ow-iw)/2:(oh-ih)/2,format={pix_fmt}"
        ));
    }
    args.extend(
        [
            "-i",
            path,
            "-map",
            &format!("0:{index}"),
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &filter,
            "-fps_mode",
            "passthrough",
            "-threads:v",
            "1",
            "-c:v",
            if all_frame_png { "png" } else { "rawvideo" },
            "-pix_fmt",
            pix_fmt,
            "-f",
            if all_frame_png {
                "image2pipe"
            } else {
                "rawvideo"
            },
            "pipe:1",
        ]
        .map(str::to_owned),
    );
    let frame_map = if c.ocr_file_extraction {
        safety::dir(run, Path::new("frames"))?;
        Some(BufWriter::new(safety::create_new(
            &run.join("frames.jsonl"),
        )?))
    } else {
        None
    };
    let sample_csv = if c.ocr_file_extraction {
        let mut csv = BufWriter::new(safety::create_new(&run.join("samples.csv"))?);
        csv.write_all(SAMPLE_CSV_HEADER.as_bytes())?;
        Some(csv)
    } else {
        None
    };
    let mut sampler = FrameSampler {
        writer: Writer::new(run, p.sample_interval_ms)?,
        profile: p,
        c,
        cancel,
        previous: None,
        next_id: 0,
        showinfo_offset: 0,
        source_dimensions: None,
        canvas,
        image_cache: None,
        recognition_ms: 0.,
        worker: None,
        run,
        frame_map,
        sample_csv,
        screenshot_storage: ScreenshotStorage::default(),
        encoder: None,
    };
    MediaSandbox {
        bridge_port,
        ..Default::default()
    }
    .stream_frames(
        &c.ffmpeg,
        &args,
        frame_bytes,
        all_frame_png,
        cancel,
        Duration::from_secs(86400),
        |tb, info, pixels| sampler.push(tb, info, pixels, origin, progress),
        || {
            crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)?;
            safety::free(run, c.min_free_gib, 0).map(|_| ())
        },
    )?;
    let last = sampler.previous.take().context("No decoded frames")?;
    sampler.consume(last, None, end, progress)?;
    if let Some(encoder) = sampler.encoder.take() {
        encoder.finish(cancel)?;
    }
    if let Some(worker) = sampler.worker.take() {
        worker.finish(cancel)?;
    }
    if let Some(mut map) = sampler.frame_map.take() {
        map.flush()?;
        map.get_ref().sync_all()?;
    }
    if let Some(mut csv) = sampler.sample_csv.take() {
        csv.flush()?;
        csv.get_ref().sync_all()?;
    }
    let recognition_ms = sampler.recognition_ms;
    let screenshot_storage = if c.ocr_file_extraction {
        ensure!(
            c.ocr_keep_screenshots || sampler.screenshot_storage.live_bytes == 0,
            "Temporary screenshot storage not released"
        );
        Some(sampler.screenshot_storage)
    } else {
        None
    };
    let missing = sampler.writer.finish(p)?;
    Ok((
        p.clone(),
        missing,
        Timing {
            completed: true,
            decode_ms: (start.elapsed().as_secs_f64() * 1000. - recognition_ms).max(0.),
            recognition_ms,
            videotoolbox_attempt_successes: if hardware { 1 } else { 0 },
            software_batches: if hardware { 0 } else { 1 },
            screenshot_storage,
            normalized_canvas_px: canvas,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screenshot_usage_distinguishes_peak_and_total_writes() {
        let mut usage = ScreenshotStorage::default();
        usage.wrote(12).unwrap();
        usage.removed(12).unwrap();
        usage.wrote(7).unwrap();
        usage.removed(7).unwrap();
        assert_eq!(
            (
                usage.files_written,
                usage.cumulative_bytes,
                usage.peak_live_bytes,
                usage.live_bytes
            ),
            (2, 19, 12, 0)
        );
        assert!(usage.removed(1).is_err());
        let mut retained = ScreenshotStorage::default();
        retained.wrote(12).unwrap();
        retained.wrote(7).unwrap();
        assert_eq!(
            (
                retained.cumulative_bytes,
                retained.peak_live_bytes,
                retained.live_bytes
            ),
            (19, 19, 19)
        );
    }
    fn sample(n: u64, text: &[&str]) -> Sample {
        Sample {
            requested_ms: n * 1000,
            timestamp_ms: Some(n * 1000),
            frame_id: Some(n),
            status: "ok".into(),
            text: text
                .iter()
                .map(|s| Line {
                    label: s.to_string(),
                    normalized: s.to_string(),
                    score: 0.99,
                    bbox: [0.1, 0.2, 0.8, 0.1],
                    alternatives: vec![],
                })
                .collect(),
        }
    }
    #[test]
    fn custom_interval_and_text_preserve_actual_time() {
        let mut s = sample(0, &["ALPHA 101"]);
        s.requested_ms = 700;
        s.timestamp_ms = Some(683);
        assert!(validate_sample(&s, 1, None, 700).is_ok());
        assert!(validate_sample(&s, 1, None, 1000).is_err());
        assert_eq!(
            sample_text(&s),
            "[00:00:00.683 (sample 00:00:00.700)] ALPHA 101\n"
        );
        let p = Profile {
            duration_ms: 2100.,
            expected_samples: 3,
            sample_interval_ms: 700,
            revision: 1,
            os_version: "test".into(),
            decoder: "ffmpeg".into(),
        };
        assert!(validate_profile(&p).is_ok());
    }
    #[test]
    fn changes_and_reappearances_stay_separate() {
        let mut m = Merger::default();
        let mut out = vec![];
        for (n, t) in [
            (0, vec!["ALPHA 100"]),
            (1, vec!["ALPHA 100"]),
            (2, vec!["ALPHA 101"]),
            (3, vec![]),
            (4, vec!["ALPHA 100"]),
            (5, vec!["ALPHA 100"]),
        ] {
            out.extend(m.add(&sample(n, &t)));
        }
        out.extend(m.finish());
        assert_eq!(out.len(), 3);
        assert_eq!(
            (out[0].first_observed_ms, out[0].last_observed_ms),
            (0, 1000)
        );
        assert_eq!(out[1].text, "ALPHA 101");
        assert_eq!(out[2].first_observed_ms, 4000);
    }
    #[test]
    fn csv_is_inert() {
        assert_eq!(csv_text("=1+1"), "\"'=1+1\"");
        assert_eq!(csv_text("a,\"b"), "\"a,\"\"b\"");
    }
    #[test]
    fn rejects_invalid_sample() {
        let mut s = sample(0, &["hello"]);
        s.timestamp_ms = Some(1);
        assert!(validate_sample(&s, 0, None, 1000).is_err());
    }
    #[test]
    fn presentation_boundaries_preserve_explicit_gaps() {
        assert_eq!(presentation_end(0., Some(0.2), Some(2.), None), 0.2);
        assert_eq!(presentation_end(0., Some(3.), Some(2.), None), 2.);
        assert_eq!(presentation_end(0., None, Some(2.), None), 2.);
        assert_eq!(presentation_end(3., None, None, None), 3.);
        assert_eq!(presentation_end(3., Some(2.), None, Some(4.)), 4.);
    }
    #[test]
    fn raw_pts_uses_integer_ticks_not_rounded_display_time() {
        let row = "[Parsed_showinfo_1] n: 17 pts: 900001 pts_time:900.0 fmt:bgra s:2x3";
        let (f, _) = frame_info("1/1000", row, vec![0; 24], 0., 17, 0, None, None).unwrap();
        assert!((f.pts - 900.001).abs() < 1e-9);
        let negative = row.replace("pts: 900001", "pts: -2000");
        let (f, _) = frame_info("1/1000", &negative, vec![0; 24], -2., 17, 0, None, None).unwrap();
        assert_eq!(f.pts, 0.);
        assert_eq!(f.pts_ticks, -2000);
        assert!(frame_info("1/1000", row, vec![0; 24], 0., 16, 0, None, None).is_err());
        assert!(frame_info("1/1000", row, vec![0; 20], 0., 17, 0, None, None).is_err());
        assert!(frame_info("1/0", row, vec![0; 24], 0., 17, 0, None, None).is_err());
        let reset = "[Parsed_showinfo_0] n: 0 pts: 901000 pts_time:901 fmt:bgra s:3x2";
        let (_, offset) = frame_info(
            "1/1000",
            reset,
            vec![0; 24],
            900.,
            18,
            0,
            Some((2, 3)),
            None,
        )
        .unwrap();
        assert_eq!(offset, 18);
        let continued = reset
            .replace("n: 0", "n: 1")
            .replace("pts: 901000", "pts: 902000");
        let (f, offset) = frame_info(
            "1/1000",
            &continued,
            vec![0; 24],
            900.,
            19,
            offset,
            Some((3, 2)),
            None,
        )
        .unwrap();
        assert_eq!(f.id, 19);
        assert_eq!(offset, 18);
    }
    #[test]
    fn raw_sampler_keeps_repeated_observations_and_missing_tail() {
        let root = std::env::temp_dir().join(format!("ocr-raw-test-{}", safety::id()));
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let c = Config::default();
        let cancel = AtomicBool::new(false);
        let p = Profile {
            duration_ms: 4000.,
            expected_samples: 4,
            sample_interval_ms: 1000,
            revision: 1,
            os_version: "test".into(),
            decoder: "ffmpeg".into(),
        };
        let pixels = vec![0; 16];
        let hash = safety::hash_bytes(&pixels);
        let lines = sample(0, &["ALPHA"]).text;
        let mut sampler = FrameSampler {
            writer: Writer::new(&root, p.sample_interval_ms).unwrap(),
            profile: &p,
            c: &c,
            cancel: &cancel,
            previous: None,
            next_id: 0,
            showinfo_offset: 0,
            source_dimensions: None,
            canvas: None,
            image_cache: Some((hash, 2, 2, lines)),
            recognition_ms: 0.,
            worker: None,
            run: &root,
            frame_map: None,
            sample_csv: None,
            screenshot_storage: ScreenshotStorage::default(),
            encoder: None,
        };
        // First decoded frame is presented at 0 and held until 2.5; second
        // is only known to cover 2.5–2.7, so slot 3 is missing.
        sampler
            .push(
                "1/10",
                "[Parsed_showinfo] n: 0 pts: 0 pts_time:0 fmt:bgra s:2x2",
                pixels.clone(),
                0.,
                &mut |_, _| {},
            )
            .unwrap();
        sampler
            .push(
                "1/10",
                "[Parsed_showinfo] n: 1 pts: 25 pts_time:2.5 duration:2 fmt:bgra s:2x2",
                pixels,
                0.,
                &mut |_, _| {},
            )
            .unwrap();
        let last = sampler.previous.take().unwrap();
        sampler.consume(last, None, None, &mut |_, _| {}).unwrap();
        assert_eq!(sampler.writer.finish(&p).unwrap(), 1);
        let rows: Vec<Sample> =
            BufReader::new(safety::open_artifact(&root.join("samples.jsonl")).unwrap())
                .lines()
                .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
                .collect();
        assert_eq!(
            rows.iter().map(|s| s.timestamp_ms).collect::<Vec<_>>(),
            vec![Some(0), Some(0), Some(0), None]
        );
    }
}

#[cfg(test)]
mod artifact_tests {
    use super::*;
    use crate::index::{self, Scope};

    #[test]
    fn validated_artifact_search_separates_sources_and_reuses_index() {
        let root = std::env::temp_dir().join(format!("ocr-artifact-test-{}", safety::id()));
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let cancel = AtomicBool::new(false);
        let url = "http://127.0.0.1/synthetic/captions.mp4".to_owned();
        let media = Media {
            kind: crate::webdav::MediaKind::Video,
            key: safety::hash_bytes(url.as_bytes()),
            url,
            relative: "captions.mp4".into(),
            etag: String::new(),
            modified: String::new(),
            bytes: None,
            revision: safety::hash_bytes(b"ocr-test"),
            reliable: false,
        };
        let p = Profile {
            duration_ms: 6000.,
            expected_samples: 6,
            sample_interval_ms: 1000,
            revision: 3,
            os_version: "synthetic".into(),
            decoder: "avfoundation".into(),
        };
        let path = safety::new_media_run(&root, Stage::Ocr.folder(), &media).unwrap();
        let mut writer = Writer::new(&path, p.sample_interval_ms).unwrap();
        for (slot, text) in [
            "ALPHA 100",
            "ALPHA 100",
            "ALPHA 101",
            "",
            "ALPHA 100",
            "ALPHA 100",
        ]
        .into_iter()
        .enumerate()
        {
            let mut detections = if text.is_empty() {
                vec![]
            } else {
                vec![Line {
                    label: text.into(),
                    normalized: text.into(),
                    score: 0.99,
                    bbox: [0.1, 0.2, 0.8, 0.1],
                    alternatives: if slot == 2 {
                        vec![Candidate {
                            label: "alpha_101".into(),
                            score: 0.8,
                        }]
                    } else {
                        vec![]
                    },
                }]
            };
            if slot == 2 {
                detections.push(Line {
                    label: "Preheat the oven to 350°F".into(),
                    normalized: "Preheat the oven to 350°F".into(),
                    score: 0.99,
                    bbox: [0.1, 0.4, 0.8, 0.1],
                    alternatives: vec![],
                });
            }
            writer
                .add(Sample {
                    requested_ms: slot as u64 * 1000,
                    timestamp_ms: Some(if slot == 2 { 1980 } else { slot as u64 * 1000 }),
                    frame_id: Some(slot as u64),
                    status: "ok".into(),
                    text: detections,
                })
                .unwrap();
        }
        let missing = writer.finish(&p).unwrap();
        let saved = pipeline::commit(
            &root,
            path,
            &media,
            Stage::Ocr,
            "test".into(),
            "test-source".into(),
            6.,
            FILES,
            serde_json::json!({"algorithm":VERSION,"profile":p,"missing_samples":missing}),
            &cancel,
        )
        .unwrap();
        let review = crate::review::inspect(&root, &media, &cancel).unwrap();
        let food = review.food_ocr.unwrap();
        assert_eq!(review.id, saved.artifact.id);
        assert_eq!(food.interval_ms, 1000);
        assert_eq!(food.cues, vec![(1980, "Preheat the oven to 350°F".into())]);
        assert!(crate::review::latest(&root, &media, &cancel).is_err());
        {
            let _lock = safety::lock_root(&root).unwrap();
            for (ocr_id, should_save) in [("stale-ocr", false), (food.id.as_str(), true)] {
                assert_eq!(
                    crate::review::save_category_locked(
                        &root,
                        &media,
                        (&review.id, Some(ocr_id)),
                        Some("Food"),
                        "",
                        "",
                        &cancel,
                    )
                    .is_ok(),
                    should_save,
                );
            }
        }
        let approved = crate::review::latest(&root, &media, &cancel).unwrap();
        assert_eq!(approved.category.as_deref(), Some("Food"));
        assert_eq!(approved.ocr_id.as_deref(), Some(food.id.as_str()));
        let audio_path = safety::new_media_run(&root, Stage::Audio.folder(), &media).unwrap();
        safety::write_new(
            &audio_path.join("audio.wav"),
            include_bytes!("../fixtures/silence.wav"),
        )
        .unwrap();
        safety::json_new(
            &audio_path.join("source.json"),
            &serde_json::json!({"synthetic":true}),
        )
        .unwrap();
        let audio = pipeline::commit(
            &root,
            audio_path,
            &media,
            Stage::Audio,
            "test".into(),
            String::new(),
            2.,
            &["audio.wav", "source.json"],
            serde_json::json!({}),
            &cancel,
        )
        .unwrap();
        let speech_path = safety::new_media_run(&root, Stage::Transcript.folder(), &media).unwrap();
        let srt = b"1\n00:00:00,500 --> 00:00:01,500\nSpoken message\n";
        safety::write_new(&speech_path.join("transcript.srt"), srt).unwrap();
        safety::write_new(&speech_path.join("transcript.txt"), b"Spoken message\n").unwrap();
        let speech = pipeline::commit(
            &root,
            speech_path,
            &media,
            Stage::Transcript,
            "test".into(),
            audio.artifact.id,
            2.,
            &["transcript.srt", "transcript.txt"],
            serde_json::json!({}),
            &cancel,
        )
        .unwrap();
        let classification_path =
            safety::new_media_run(&root, Stage::Classification.folder(), &media).unwrap();
        safety::json_new(
            &classification_path.join("classification.json"),
            &serde_json::json!({}),
        )
        .unwrap();
        safety::write_new(&classification_path.join("sound-events.jsonl"),b"{\"start\":0.5,\"duration\":1.0,\"label\":\"music\",\"confidence\":0.95}\n{\"completed\":true}\n").unwrap();
        pipeline::commit(
            &root,
            classification_path,
            &media,
            Stage::Classification,
            "test".into(),
            speech.artifact.id,
            2.,
            &["classification.json", "sound-events.jsonl"],
            serde_json::json!({}),
            &cancel,
        )
        .unwrap();
        let query = |scope, text: &str, key: Option<&str>, tracks| {
            index::search_evidence(
                &root,
                std::slice::from_ref(&media),
                None,
                scope,
                text,
                key,
                None,
                tracks,
                0,
                &cancel,
                |_, _| {},
            )
            .unwrap()
        };
        let (matches, count) = query(Scope::Ocr, "ALPHA 100", None, [true; 3]);
        assert_eq!(count, 2);
        assert_eq!(matches[1].start, 4000);
        let (matches, count) = query(Scope::Ocr, "alpha_101", None, [true; 3]);
        assert_eq!(count, 1);
        assert_eq!(matches[0].source, "ocr_alt");
        assert_eq!(matches[0].start, 1980);
        assert_eq!(query(Scope::Speech, "Spoken message", None, [true; 3]).1, 1);
        assert_eq!(query(Scope::Ocr, "Spoken message", None, [true; 3]).1, 0);
        let (timeline, _) = query(Scope::All, "", Some(media.key.as_str()), [true; 3]);
        assert!(timeline.iter().any(|e| e.source == "speech"));
        assert!(timeline.iter().any(|e| e.source == "sound"));
        assert_eq!(
            query(
                Scope::All,
                "",
                Some(media.key.as_str()),
                [true, false, false]
            )
            .1,
            4
        );
        assert_eq!(
            std::fs::read_dir(root.join("content-index/snapshots"))
                .unwrap()
                .count(),
            1
        );
        assert_eq!(
            std::fs::read(speech.path.join("transcript.srt"))
                .unwrap()
                .as_slice(),
            srt
        );
        // Corrupt only this test-owned artifact; a production run never overwrites one.
        std::fs::write(saved.path.join("ocr.csv"), b"corrupt").unwrap();
        assert!(pipeline::validate_saved(&root, &saved, &cancel).is_err());
        assert!(
            pipeline::latest(&root, &media, Stage::Ocr, None, None, &cancel)
                .unwrap()
                .is_none()
        );
        assert_eq!(query(Scope::Ocr, "ALPHA 100", None, [true; 3]).1, 0);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(pipeline::validate_saved(&root, &saved, &cancel).is_err());
    }

    #[test]
    #[ignore = "requires macOS Vision helper and generated fixture directory"]
    fn real_native_ocr_ffmpeg_fallback() {
        let root = std::env::temp_dir().join(format!("ocr-fallback-test-{}", safety::id()));
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let c = Config {
            native_helper: std::env::var("ORGANIZER_NATIVE_HELPER").unwrap(),
            min_free_gib: 0,
            ocr_language_correction: false,
            ..Config::default()
        };
        let fixtures = std::path::PathBuf::from(std::env::var("ORGANIZER_OCR_FIXTURES").unwrap());
        let cancel = AtomicBool::new(false);
        let revision: serde_json::Value = serde_json::from_str(
            &MediaSandbox::default()
                .short(&c.native_helper, &["ocr-profile"], &cancel)
                .unwrap()
                .stdout,
        )
        .unwrap();
        for name in [
            "captions.mkv",
            "captions.avi",
            "captions.webm",
            "audio-tail.mp4",
        ] {
            let run = root.join(name);
            std::fs::create_dir(&run).unwrap();
            let (p, missing, _) = fallback(
                &c,
                fixtures.join(name).to_str().unwrap(),
                None,
                &run,
                &cancel,
                "test",
                &revision,
                false,
                false,
                &mut |_, _| {},
            )
            .unwrap();
            assert_eq!(p.expected_samples, 6);
            assert_eq!(missing, 0);
            let intervals: Vec<Interval> =
                BufReader::new(safety::open_artifact(&run.join("intervals.jsonl")).unwrap())
                    .lines()
                    .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
                    .collect();
            assert_eq!(
                intervals
                    .iter()
                    .filter(|i| i.text.contains("ALPHA 100"))
                    .count(),
                2
            );
            assert!(intervals
                .iter()
                .any(|i| i.text.contains("ALPHA 101") && i.first_requested_ms == 2000));
            println!("{name}: six sample slots, recognized captions, no missing frames");
        }
    }
}

/// Pre-independent-stage OCR records from the older Mac checkout. Keep these
/// read-only; do not manufacture decoded PTS or publish a modern OCR manifest.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacySample {
    pub timestamp_ms: u64,
    pub text: Vec<Candidate>,
}

pub(crate) fn legacy_samples(
    s: &Saved,
    cancel: &AtomicBool,
    mut visit: impl FnMut(LegacySample) -> Result<()>,
) -> Result<u64> {
    ensure!(
        s.artifact.stage == "vision" && s.artifact.files.contains_key("ocr.jsonl"),
        "Not a legacy OCR artifact"
    );
    let expected = s.artifact.detail["ocr_frames_examined"]
        .as_u64()
        .context("Missing legacy OCR count")?;
    ensure!(
        (1..=31_536_000).contains(&expected),
        "Invalid legacy OCR count"
    );
    let mut count = 0u64;
    for line in BufReader::new(safety::open_artifact(&s.path.join("ocr.jsonl"))?).lines() {
        safety::check_cancel(cancel)?;
        let sample: LegacySample = serde_json::from_str(&line?)?;
        ensure!(
            count < expected && sample.timestamp_ms == count * 1000,
            "Invalid legacy OCR timestamp"
        );
        ensure!(
            sample
                .text
                .iter()
                .all(|t| valid_label(&t.label) && (0. ..=1.).contains(&t.score)),
            "Invalid legacy OCR detection"
        );
        visit(sample)?;
        count += 1;
    }
    ensure!(count == expected, "Incomplete legacy OCR observations");
    Ok(count)
}

/// Prefer modern OCR; callers use this only when no validated modern run exists.
/// An older selected-frame run can remain searchable after a newer Vision run.
pub(crate) fn latest_legacy(root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Option<Saved>> {
    for saved in pipeline::artifacts(root, m, Stage::Vision)?
        .into_iter()
        .rev()
    {
        safety::check_cancel(cancel)?;
        if saved.artifact.files.contains_key("ocr.jsonl")
            && pipeline::validate_saved(root, &saved, cancel).is_ok()
            && legacy_samples(&saved, cancel, |_| Ok(())).is_ok()
        {
            return Ok(Some(saved));
        }
    }
    safety::check_cancel(cancel)?;
    Ok(None)
}
