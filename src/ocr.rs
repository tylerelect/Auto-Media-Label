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

const VERSION: &str = "video-ocr-1hz-v4";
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
}
fn mode(c: &Config) -> &str {
    if c.ocr_language_correction {
        "corrected"
    } else {
        "raw"
    }
}
const FILES: &[&str] = crate::inventory::OCR;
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
            && p.expected_samples == (p.duration_ms / 1000.).ceil() as u64
            && p.revision > 0
            && !p.os_version.is_empty()
            && matches!(p.decoder.as_str(), "avfoundation" | "ffmpeg"),
        "Invalid OCR profile"
    );
    Ok(())
}
/// Reject malformed timestamps, invalid confidence/boxes and inconsistent repeats before writing or indexing.
fn validate_sample(s: &Sample, index: u64, prev: Option<&Sample>) -> Result<()> {
    ensure!(s.requested_ms == index * 1000, "Invalid OCR sample slot");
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
            for l in &s.text {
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
        }
        _ => anyhow::bail!("Unknown OCR sample status"),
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
fn csv_text(s: &str) -> String {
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
const CSV_HEADER: &str = "first_observed_ms,last_observed_ms,first_requested_ms,last_requested_ms,observation_count,text\n";
/// Raw observations, merged JSONL and CSV are produced together and synced before a successful manifest.
struct Writer {
    samples: BufWriter<std::fs::File>,
    intervals: BufWriter<std::fs::File>,
    csv: BufWriter<std::fs::File>,
    merger: Merger,
    count: u64,
    missing: u64,
    prev: Option<Sample>,
}
impl Writer {
    fn new(run: &Path) -> Result<Self> {
        let mut csv = BufWriter::new(safety::create_new(&run.join("ocr.csv"))?);
        csv.write_all(CSV_HEADER.as_bytes())?;
        Ok(Self {
            samples: BufWriter::new(safety::create_new(&run.join("samples.jsonl"))?),
            intervals: BufWriter::new(safety::create_new(&run.join("intervals.jsonl"))?),
            csv,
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
        validate_sample(&s, self.count, self.prev.as_ref())?;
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
        validate_sample(&sample, n, prev.as_ref())?;
        check(merger.add(&sample))?;
        if sample.status == "missing" {
            missing += 1;
        } else {
            prev = Some(sample);
        }
    }
    check(merger.finish())?;
    drop(check);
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
    run: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32, &str),
) -> Result<(Profile, u64, Timing)> {
    let mut writer = Writer::new(run)?;
    let mut profile: Option<Profile> = None;
    let mut complete: Option<Timing> = None;
    let args = vec![
        "video-ocr".into(),
        input.to_str().context("Non-UTF8 video path")?.into(),
        mode(c).into(),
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
                ensure!(p.decoder == "avfoundation", "Unexpected decoder");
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
        || safety::free(run, c.min_free_gib, 0).map(|_| ()),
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
        Ok(safety::hash_bytes(&serde_json::to_vec(&(
            VERSION,
            &identity,
            &media.revision,
            &self.helper,
            &self.ffmpeg,
            &self.ffprobe,
            &self.os,
            &self.revision,
            c.ocr_language_correction,
        ))?))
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
    let started = Instant::now();
    safety::free(root, c.min_free_gib, 0)?;
    dav.verify(media)?;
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
    let input = if c.direct_stream {
        None
    } else if c.mounted_source.is_empty() {
        Some(webdav::cached_input(c, root, dav, media, cancel, |n| {
            progress(n * 0.15, "Downloading video")
        })?)
    } else {
        let p = webdav::mounted(c, media)?;
        ensure!(!p.starts_with(root), "Input overlaps output root");
        Some(p)
    };
    let hash = input
        .as_ref()
        .map(|p| safety::hash_file(p, cancel))
        .transpose()?;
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
    let (p, missing, timing, native_error) = if let Some(input) = &input {
        match native(c, input, &run, cancel, &mut progress) {
            Ok((p, m, t)) => (p, m, t, None),
            Err(e) => {
                safety::check_cancel(cancel)?;
                safety::free(root, c.min_free_gib, 0)?;
                progress(0.2, "Native OCR unavailable; trying FFmpeg");
                run = safety::new_media_run(root, Stage::Ocr.folder(), media)?;
                let path = input.to_str().context("Non-UTF8 video path")?;
                let (p, m, t) = match fallback(
                    c,
                    path,
                    None,
                    &run,
                    cancel,
                    &os,
                    &revision,
                    true,
                    &mut progress,
                ) {
                    Ok(result) => result,
                    Err(hw) => {
                        safety::check_cancel(cancel)?;
                        progress(0.2, "VideoToolbox attempt failed; trying software");
                        run = safety::new_media_run(root, Stage::Ocr.folder(), media)?;
                        fallback(
                            c,
                            path,
                            None,
                            &run,
                            cancel,
                            &os,
                            &revision,
                            false,
                            &mut progress,
                        )
                        .with_context(|| {
                            format!("Native OCR failed: {e:#}; VideoToolbox attempt failed: {hw:#}")
                        })?
                    }
                };
                (p, m, t, Some(format!("{e:#}")))
            }
        }
    } else {
        // A failed decoder must not leave a failed-range flag or partial
        // report in the next attempt. Reverify and create a new bridge/run.
        let attempt =
            |run: &Path, hardware: bool, progress: &mut _| -> Result<(Profile, u64, Timing)> {
                let bridge = crate::stream::Bridge::start(dav, media, cancel.clone())?;
                let result = fallback(
                    c,
                    &bridge.url,
                    Some(bridge.port),
                    run,
                    cancel,
                    &os,
                    &revision,
                    hardware,
                    progress,
                )?;
                bridge.finish()?;
                Ok(result)
            };
        let (p, m, t) = match attempt(&run, true, &mut progress) {
            Ok(result) => result,
            Err(hw) => {
                safety::check_cancel(cancel)?;
                progress(0.2, "VideoToolbox stream attempt failed; trying software");
                run = safety::new_media_run(root, Stage::Ocr.folder(), media)?;
                attempt(&run, false, &mut progress)
                    .with_context(|| format!("VideoToolbox stream attempt failed: {hw:#}"))?
            }
        };
        (p, m, t, None)
    };
    ensure!(
        revision["revision"].as_u64() == Some(p.revision as u64),
        "Vision revision changed"
    );
    let process_ms = processing.elapsed().as_millis();
    progress(0.94, "Validating OCR artifacts");
    dav.verify(media)?;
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
        FILES,
        serde_json::json!({"algorithm":VERSION,"source_sha256":hash,"verification":if c.direct_stream {"strong-etag-conditional-range"} else {"local-sha256"},"profile":p,"missing_samples":missing,"helper_sha256":helper,"ffmpeg_sha256":ffmpeg,"ffprobe_sha256":ffprobe,"os_build":os.trim(),"native_error":native_error,"decoder_batches":{"videotoolbox_requested_success":timing.videotoolbox_attempt_successes,"software":timing.software_batches},"language_correction":c.ocr_language_correction,"timing_ms":{"prepare":prep_ms,"decode":timing.decode_ms,"recognition":timing.recognition_ms,"processing_wall":process_ms,"total_before_commit":started.elapsed().as_millis()}}),
        cancel,
    )
}

// FFprobe reads container metadata only. FFmpeg decodes sequentially once per
// attempt, pairing unmodified source PTS with BGRA frames over bounded pipes.
// The previous frame is held until the next presentation boundary is known.
struct DecodedFrame {
    id: u64,
    pts: f64,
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
fn frame_info(
    tb: &str,
    line: &str,
    pixels: Vec<u8>,
    origin: f64,
    expected_id: u64,
) -> Result<DecodedFrame> {
    let (num, den) = tb.split_once('/').context("Invalid FFmpeg time base")?;
    let num: i64 = num.parse()?;
    let den: i64 = den.parse()?;
    ensure!(num > 0 && den > 0, "Invalid FFmpeg time base");
    let id: u64 = field(line, " n:")
        .context("Missing frame number")?
        .parse()?;
    ensure!(id == expected_id, "FFmpeg frame number discontinuity");
    let pts: i64 = field(line, " pts:")
        .context("Missing decoded PTS")?
        .parse()?;
    let scale = num as f64 / den as f64;
    let pts = pts as f64 * scale - origin;
    // ffprobe prints container origin to microsecond precision. Snap only
    // sub-microsecond rounding errors at integer sampling boundaries.
    let pts = if (pts - pts.round()).abs() <= 0.0000005 {
        pts.round()
    } else {
        pts
    };
    let duration = field(line, " duration:")
        .and_then(|x| x.parse::<i64>().ok())
        .filter(|&x| x > 0)
        .map(|x| x as f64 * scale);
    let (w, h) = field(line, " s:")
        .context("Missing frame dimensions")?
        .split_once('x')
        .context("Invalid frame dimensions")?;
    let width: u32 = w.parse()?;
    let height: u32 = h.parse()?;
    ensure!(
        pts.is_finite()
            && width > 0
            && height > 0
            && width <= 16384
            && height <= 16384
            && (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                == Some(pixels.len())
            && field(line, " fmt:") == Some("bgra"),
        "FFmpeg frame layout changed"
    );
    Ok(DecodedFrame {
        id,
        pts,
        duration,
        width,
        height,
        pixels,
    })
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
    image_cache: Option<(String, u32, u32, Vec<Line>)>,
    recognition_ms: f64,
    worker: Option<crate::process::RawOcrWorker>,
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
        let mut lines: Option<Vec<Line>> = None;
        while self.writer.count < self.profile.expected_samples {
            safety::check_cancel(self.cancel)?;
            let t = self.writer.count as f64;
            if next.is_some_and(|n| t >= n) {
                break;
            }
            let requested_ms = self.writer.count * 1000;
            let sample = if frame.pts >= 0. && frame.pts <= t && (t < end || t == frame.pts) {
                if lines.is_none() {
                    let data = pixels.take().context("Missing sampled pixels")?;
                    let digest = safety::hash_bytes(&data);
                    if let Some((old, w, h, cached)) = &self.image_cache {
                        if old == &digest && *w == frame.width && *h == frame.height {
                            lines = Some(cached.clone());
                        }
                    }
                    if lines.is_none() {
                        let start = Instant::now();
                        if self.worker.is_none() {
                            self.worker = Some(crate::process::RawOcrWorker::start(
                                &self.c.native_helper,
                                mode(self.c),
                                self.cancel,
                            )?);
                        }
                        let output = self
                            .worker
                            .as_mut()
                            .context("Missing OCR worker")?
                            .recognize(frame.width, frame.height, data, self.cancel)?;
                        self.recognition_ms += start.elapsed().as_secs_f64() * 1000.;
                        let recognized: Vec<Line> = serde_json::from_str(&output)?;
                        self.image_cache =
                            Some((digest, frame.width, frame.height, recognized.clone()));
                        lines = Some(recognized);
                    }
                }
                Sample {
                    requested_ms,
                    timestamp_ms: Some((frame.pts * 1000.).round() as u64),
                    frame_id: Some(frame.id),
                    status: "ok".into(),
                    text: lines.as_ref().unwrap().clone(),
                }
            } else {
                Sample {
                    requested_ms,
                    timestamp_ms: None,
                    frame_id: None,
                    status: "missing".into(),
                    text: vec![],
                }
            };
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
        let current = frame_info(tb, info, pixels, origin, self.next_id)?;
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
    let duration = number(&meta["format"]["duration"])
        .or_else(|| number(&stream["duration"]))
        .context("Video duration missing")?;
    let p = Profile {
        duration_ms: duration * 1000.,
        expected_samples: (duration * 1000. / 1000.).ceil() as u64,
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
    let end = number(&stream["duration"])
        .map(|d| number(&stream["start_time"]).unwrap_or(origin) - origin + d)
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
        protocol,
        hardware,
    )
}
/// One FFmpeg reader per attempt; one lazy Vision worker per video. No intermediate image files.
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
    protocol: &str,
    hardware: bool,
) -> Result<(Profile, u64, Timing)> {
    let start = Instant::now();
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
            "format=bgra,showinfo=checksum=0",
            "-fps_mode",
            "passthrough",
            "-threads:v",
            "1",
            "-c:v",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-f",
            "rawvideo",
            "pipe:1",
        ]
        .map(str::to_owned),
    );
    let mut sampler = FrameSampler {
        writer: Writer::new(run)?,
        profile: p,
        c,
        cancel,
        previous: None,
        next_id: 0,
        image_cache: None,
        recognition_ms: 0.,
        worker: None,
    };
    MediaSandbox {
        bridge_port,
        ..Default::default()
    }
    .stream_frames(
        &c.ffmpeg,
        &args,
        frame_bytes,
        cancel,
        Duration::from_secs(86400),
        |tb, info, pixels| sampler.push(tb, info, pixels, origin, progress),
        || safety::free(run, c.min_free_gib, 0).map(|_| ()),
    )?;
    let last = sampler.previous.take().context("No decoded frames")?;
    sampler.consume(last, None, end, progress)?;
    if let Some(worker) = sampler.worker.take() {
        worker.finish(cancel)?;
    }
    let recognition_ms = sampler.recognition_ms;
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
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(validate_sample(&s, 0, None).is_err());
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
        let f = frame_info("1/1000", row, vec![0; 24], 0., 17).unwrap();
        assert!((f.pts - 900.001).abs() < 1e-9);
        assert!(frame_info("1/1000", row, vec![0; 24], 0., 16).is_err());
        assert!(frame_info("1/1000", row, vec![0; 20], 0., 17).is_err());
        assert!(frame_info("1/0", row, vec![0; 24], 0., 17).is_err());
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
            revision: 1,
            os_version: "test".into(),
            decoder: "ffmpeg".into(),
        };
        let pixels = vec![0; 16];
        let hash = safety::hash_bytes(&pixels);
        let lines = sample(0, &["ALPHA"]).text;
        let mut sampler = FrameSampler {
            writer: Writer::new(&root).unwrap(),
            profile: &p,
            c: &c,
            cancel: &cancel,
            previous: None,
            next_id: 0,
            image_cache: Some((hash, 2, 2, lines)),
            recognition_ms: 0.,
            worker: None,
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
            revision: 3,
            os_version: "synthetic".into(),
            decoder: "avfoundation".into(),
        };
        let path = safety::new_media_run(&root, Stage::Ocr.folder(), &media).unwrap();
        let mut writer = Writer::new(&path).unwrap();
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
            let detections = if text.is_empty() {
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
            writer
                .add(Sample {
                    requested_ms: slot as u64 * 1000,
                    timestamp_ms: Some(slot as u64 * 1000),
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
        assert_eq!(matches[0].start, 2000);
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
            3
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
        let (p, missing, _) = fallback(
            &c,
            fixtures.join("captions.mkv").to_str().unwrap(),
            None,
            &root,
            &cancel,
            "test",
            &revision,
            false,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(p.expected_samples, 6);
        assert_eq!(missing, 0);
        let intervals: Vec<Interval> =
            BufReader::new(safety::open_artifact(&root.join("intervals.jsonl")).unwrap())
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
