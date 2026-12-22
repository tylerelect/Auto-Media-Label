//! Stage execution, dependency lineage, fingerprints and immutable artifact publication. A successful stage requires validation before reuse.

use crate::{
    config::Config,
    process::MediaSandbox,
    safety,
    webdav::{Dav, Media},
};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Artifact {
    pub stage: String,
    pub key: String,
    pub revision: String,
    pub fingerprint: String,
    pub parent: String,
    pub id: String,
    pub duration: f64,
    pub files: BTreeMap<String, String>,
    pub detail: Value,
}
#[derive(Clone, Debug)]
pub struct Saved {
    pub path: PathBuf,
    pub artifact: Artifact,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Audio,
    Transcript,
    Classification,
    Vision,
    Ocr,
}
impl Stage {
    pub fn applies_to(self, kind: crate::webdav::MediaKind) -> bool {
        kind == crate::webdav::MediaKind::Video || matches!(self, Self::Ocr | Self::Classification)
    }
    pub fn folder(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Transcript => "transcripts",
            Self::Classification => "metadata",
            Self::Vision => "vision",
            Self::Ocr => "ocr",
        }
    }
}
fn string(p: &Path) -> Result<String> {
    Ok(p.to_str().context("Non-UTF8 path")?.into())
}
fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}
/// Discover immutable runs for this media revision; consumers must validate a candidate before use.
pub fn artifacts(root: &Path, m: &Media, stage: Stage) -> Result<Vec<Saved>> {
    safety::validate_media(m)?;
    let mut out = Vec::new();
    if !stage.applies_to(m.kind) {
        return Ok(out);
    }
    for relative in [
        Path::new(stage.folder()).join(&m.key),
        safety::mirrored_parent(stage.folder(), m)?,
    ] {
        let Some(p) = safety::existing_dir(root, &relative)? else {
            continue;
        };
        for e in fs::read_dir(p)? {
            let e = e?;
            if !e.file_type()?.is_dir() {
                continue;
            }
            let f = e.path().join("manifest.json");
            if !f.is_file() {
                continue;
            }
            if let Ok(a) = safety::read_json::<Artifact>(&f) {
                if a.key == m.key
                    && a.revision == m.revision
                    && a.stage == stage.folder()
                    && (stage != Stage::Ocr
                        || (a.detail["algorithm"].as_str() == Some(crate::still_ocr::VERSION))
                            == m.is_still())
                    && (stage != Stage::Classification
                        || (a.detail["algorithm"].as_str() == Some(STILL_CLASSIFICATION_VERSION))
                            == m.is_still())
                    && e.file_name().to_string_lossy() == a.id
                {
                    out.push(Saved {
                        path: e.path(),
                        artifact: a,
                    });
                }
            }
        }
    }
    out.sort_by_key(|s| {
        (
            fs::metadata(s.path.join("manifest.json"))
                .and_then(|m| m.modified())
                .ok(),
            s.artifact.id.clone(),
        )
    });
    Ok(out)
}
/// Validate paths, identity, checksums and stage-specific required files before use.
pub fn validate_saved(root: &Path, s: &Saved, cancel: &AtomicBool) -> Result<()> {
    ensure!(
        s.path.canonicalize()?.starts_with(root),
        "Artifact outside output root"
    );
    ensure!(
        s.path.file_name().and_then(|x| x.to_str()) == Some(s.artifact.id.as_str()),
        "Artifact identity mismatch"
    );
    for (name, hash) in &s.artifact.files {
        ensure!(
            Path::new(name).components().count() == 1
                && safety::safe_relative(Path::new(name)).is_ok(),
            "Invalid artifact filename"
        );
        let p = s.path.join(name);
        let meta = fs::symlink_metadata(&p)?;
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "Invalid artifact file"
        );
        ensure!(
            safety::hash_artifact(&p, cancel)? == *hash,
            "Artifact hash mismatch: {}",
            p.display()
        );
    }
    let still = s.artifact.stage == "ocr"
        && s.artifact.detail["algorithm"].as_str() == Some(crate::still_ocr::VERSION);
    let required = if still {
        crate::still_ocr::FILES
    } else {
        crate::inventory::required(&s.artifact.stage).context("Invalid artifact stage")?
    };
    ensure!(
        required.iter().all(|n| s.artifact.files.contains_key(*n)),
        "Required artifact files missing"
    );
    if s.artifact.stage == "ocr" {
        if still {
            crate::still_ocr::validate_saved(s, cancel)?;
        } else {
            crate::ocr::validate_saved(s, cancel)?;
        }
    }
    if s.artifact.stage == "metadata"
        && s.artifact.detail["algorithm"].as_str() == Some(STILL_CLASSIFICATION_VERSION)
    {
        validate_still_classification(s)?;
    }
    Ok(())
}
/// Return the newest valid run in the requested lineage, not simply the newest directory.
pub(crate) fn latest(
    root: &Path,
    m: &Media,
    stage: Stage,
    parent: Option<&str>,
    fingerprint: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Option<Saved>> {
    for s in artifacts(root, m, stage)?.into_iter().rev() {
        if parent.is_some_and(|p| s.artifact.parent != p)
            || fingerprint.is_some_and(|p| s.artifact.fingerprint != p)
        {
            continue;
        }
        if validate_saved(root, &s, cancel).is_ok() {
            return Ok(Some(s));
        }
        safety::check_cancel(cancel)?;
    }
    Ok(None)
}
/// Only reuse the current valid run for the relevant lineage. Selecting an
/// older compatible run would leave downstream stages using a different, newer
/// parent and leave the library/timeline showing the wrong result.
pub(crate) fn reusable(
    root: &Path,
    m: &Media,
    stage: Stage,
    parent: Option<&str>,
    fingerprint: &str,
    cancel: &AtomicBool,
) -> Result<Option<Saved>> {
    Ok(latest(root, m, stage, parent, None, cancel)?
        .filter(|s| s.artifact.fingerprint == fingerprint))
}
/// Publish a success manifest only after stage outputs are complete and hashed.
pub(crate) fn commit(
    root: &Path,
    path: PathBuf,
    m: &Media,
    stage: Stage,
    fingerprint: String,
    parent: String,
    duration: f64,
    names: &[&str],
    detail: Value,
    cancel: &AtomicBool,
) -> Result<Saved> {
    safety::check_output_path(&path, None)?;
    let mut files = BTreeMap::new();
    for n in names {
        let p = path.join(n);
        files.insert(n.to_string(), safety::hash_artifact(&p, cancel)?);
    }
    let artifact = Artifact {
        stage: stage.folder().into(),
        key: m.key.clone(),
        revision: m.revision.clone(),
        fingerprint,
        parent,
        id: path.file_name().unwrap().to_string_lossy().into_owned(),
        duration,
        files,
        detail,
    };
    let s = Saved { path, artifact };
    validate_saved(root, &s, cancel)?;
    safety::check_cancel(cancel)?;
    safety::check_output_path(&s.path, None)?;
    safety::json_new(&s.path.join("manifest.json"), &s.artifact)?;
    Ok(s)
}
pub const STILL_CLASSIFICATION_VERSION: &str = "still-metadata-v1";

pub fn still_classification_fingerprint(m: &Media, hash: &str) -> Result<String> {
    Ok(safety::hash_bytes(&serde_json::to_vec(&(
        STILL_CLASSIFICATION_VERSION,
        &m.revision,
        hash,
    ))?))
}

fn validate_still_classification(s: &Saved) -> Result<()> {
    let report: Value = safety::read_json(&s.path.join("classification.json"))?;
    let metadata: crate::webdav::StillMetadata =
        serde_json::from_value(report["image_metadata"].clone())?;
    metadata.validate()?;
    let tags = crate::classification::still_tags(&metadata);
    ensure!(
        s.artifact.duration == 0.
            && s.artifact.parent.len() == 64
            && s.artifact.parent.bytes().all(|b| b.is_ascii_hexdigit())
            && report["source_sha256"].as_str() == Some(&s.artifact.parent)
            && report["tags"] == serde_json::to_value(&tags)?
            && s.artifact.detail["tags"]
                == json!(tags.iter().map(|t| &t.label).collect::<Vec<_>>())
            && report["primary_category"] == "Unknown"
            && s.artifact.detail["primary_category"] == "Unknown",
        "Invalid still-image classification evidence"
    );
    Ok(())
}

/// Classify still-image form independently of OCR or any vision/language model.
pub fn classify_still(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    force: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Saved> {
    let (input, hash, _) =
        crate::webdav::verified_still_input(c, root, dav, m, cancel, &mut progress)?;
    let fingerprint = still_classification_fingerprint(m, &hash)?;
    if !force {
        if let Some(saved) = reusable(root, m, Stage::Classification, None, &fingerprint, cancel)? {
            dav.verify(m, cancel)?;
            progress(1., "Reused image classification");
            return Ok(saved);
        }
    }
    progress(0.3, "Reading image metadata");
    let helper_hash = safety::executable_hash(&c.native_helper, cancel)?;
    let output = MediaSandbox::default().short(
        &c.native_helper,
        &["image-metadata", &string(&input)?],
        cancel,
    )?;
    let metadata: crate::webdav::StillMetadata = serde_json::from_str(&output.stdout)?;
    metadata.validate()?;
    ensure!(
        safety::hash_file(&input, cancel)? == hash
            && safety::executable_hash(&c.native_helper, cancel)? == helper_hash,
        "Image or metadata helper changed during classification"
    );
    dav.verify(m, cancel)?;
    let tags = crate::classification::still_tags(&metadata);
    let path = safety::new_media_run(root, Stage::Classification.folder(), m)?;
    safety::json_new(
        &path.join("classification.json"),
        &json!({
            "primary_category": "Unknown",
            "image_metadata": metadata,
            "source_sha256": hash,
            "tags": tags,
        }),
    )?;
    let saved = commit(
        root,
        path,
        m,
        Stage::Classification,
        fingerprint,
        hash,
        0.,
        &["classification.json"],
        json!({"algorithm": STILL_CLASSIFICATION_VERSION, "primary_category": "Unknown",
            "tags": tags.iter().map(|t| &t.label).collect::<Vec<_>>(),
            "review_required": true, "helper_sha256": helper_hash}),
        cancel,
    )?;
    progress(1., "Validated image classification");
    Ok(saved)
}

pub fn probe(c: &Config, p: &Path, cancel: &AtomicBool) -> Result<Value> {
    probe_input(c, &string(p)?, None, cancel)
}
pub(crate) const STREAM_FORMATS: &str =
    "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpegts,mpeg,flv,asf";
pub(crate) fn probe_input(
    c: &Config,
    p: &str,
    bridge_port: Option<u16>,
    cancel: &AtomicBool,
) -> Result<Value> {
    let stream = bridge_port.is_some();
    let mut a = args(&[
        "-v",
        "error",
        "-protocol_whitelist",
        if stream { "http,tcp" } else { "file,pipe" },
    ]);
    if stream {
        a.extend(args(&["-format_whitelist", STREAM_FORMATS]));
    }
    a.extend(args(&["-show_format", "-show_streams", "-of", "json", p]));
    let result = MediaSandbox {
        bridge_port,
        ..Default::default()
    }
    .run(&c.ffprobe, &a, cancel, Duration::from_secs(120))?;
    ensure!(
        result.stderr.trim().is_empty(),
        "FFprobe reported errors: {}",
        result.stderr
    );
    serde_json::from_str(&result.stdout).context("Invalid FFprobe JSON")
}
fn numeric(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.)
}
fn audio_stream(v: &Value) -> Option<&Value> {
    v["streams"]
        .as_array()?
        .iter()
        .find(|s| s["codec_type"] == "audio")
}
fn duration(v: &Value) -> Option<f64> {
    audio_stream(v)
        .and_then(|s| numeric(&s["duration"]))
        .or_else(|| numeric(&v["format"]["duration"]))
}
pub fn validate_wav(
    c: &Config,
    p: &Path,
    expected: Option<f64>,
    cancel: &AtomicBool,
    guard: impl FnMut() -> Result<()>,
) -> Result<f64> {
    let samples = crate::wav::samples(p)?;
    let v = probe(c, p, cancel)?;
    let s = audio_stream(&v).context("WAV has no audio stream")?;
    ensure!(
        v["format"]["format_name"].as_str() == Some("wav")
            && s["codec_name"] == "pcm_s16le"
            && s["sample_rate"].as_str() == Some("16000")
            && s["channels"].as_u64() == Some(1),
        "WAV must be mono 16 kHz PCM s16le"
    );
    let d = duration(&v).context("Missing WAV duration")?;
    ensure!(
        d > 0. && (d - samples as f64 / 16000.).abs() <= 0.002,
        "WAV sample count disagrees with FFprobe duration"
    );
    if let Some(x) = expected {
        ensure!(
            (d - x).abs() <= 0.25_f64.max(x * 0.002),
            "WAV duration mismatch: expected {x:.3}s, got {d:.3}s"
        );
    }
    let decoded = MediaSandbox::default().run_guarded(
        &c.ffmpeg,
        &args(&[
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
            &string(p)?,
            "-map",
            "0:a:0",
            "-f",
            "null",
            "-",
        ]),
        cancel,
        Duration::from_secs(86400),
        |_| {},
        guard,
    )?;
    ensure!(
        decoded.stderr.trim().is_empty(),
        "FFmpeg decode reported errors: {}",
        decoded.stderr
    );
    Ok(d)
}
pub(crate) fn audio_profile(c: &Config, cancel: &AtomicBool) -> Result<(String, String)> {
    let ffmpeg = safety::executable_hash(&c.ffmpeg, cancel)?;
    let ffprobe = safety::executable_hash(&c.ffprobe, cancel)?;
    let version = MediaSandbox::default()
        .short(&c.ffmpeg, &["-version"], cancel)?
        .stdout;
    let probe_version = MediaSandbox::default()
        .short(&c.ffprobe, &["-version"], cancel)?
        .stdout;
    let mut fp = safety::hash_bytes(&serde_json::to_vec(&(
        "pcm16-mono-16k-v3",
        &ffmpeg,
        &ffprobe,
        &version,
        &probe_version,
        &c.mounted_source,
        c.direct_stream,
    ))?);
    if c.keep_source_audio {
        fp = safety::hash_bytes(format!("{fp}:source-pcm-v1").as_bytes());
    }
    ensure!(
        safety::executable_hash(&c.ffmpeg, cancel)? == ffmpeg
            && safety::executable_hash(&c.ffprobe, cancel)? == ffprobe,
        "Audio tools changed during capability checks"
    );
    Ok((version, fp))
}
/// Extract the first audio stream to validated PCM WAV. No audio is distinct from a decoder error.
pub fn audio(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    force: bool,
    cancel: &Arc<AtomicBool>,
    mut progress: impl FnMut(f32, &str),
    mut guard: impl FnMut() -> Result<()>,
) -> Result<Saved> {
    ensure!(
        !c.direct_stream || c.mounted_source.is_empty(),
        "Select one source mode"
    );
    let (version, fp) = audio_profile(c, cancel)?;
    dav.verify(m, cancel)?;
    let mounted = if c.mounted_source.is_empty() {
        None
    } else {
        let path = crate::webdav::mounted(c, m)?;
        ensure!(!path.starts_with(root), "Input overlaps output root");
        let hash = safety::hash_file(&path, cancel)?;
        let (_, remote_hash) = dav.original_hashes(m, cancel, |p| {
            progress(p * 0.25, "Verifying mounted original against WebDAV")
        })?;
        ensure!(
            hash == remote_hash,
            "Mounted original differs from the WebDAV original"
        );
        Some((path, hash))
    };
    if !force && m.reliable {
        if let Some(s) = reusable(root, m, Stage::Audio, None, &fp, cancel)? {
            if mounted
                .as_ref()
                .is_none_or(|(_, hash)| s.artifact.detail["source_hash"].as_str() == Some(hash))
            {
                return Ok(s);
            }
        }
    }
    let path = safety::new_media_run(root, "audio", m)?;
    let bridge = if c.direct_stream {
        Some(crate::stream::Bridge::start(dav, m, cancel.clone())?)
    } else {
        None
    };
    let (local, source_hash) = if let Some((path, hash)) = mounted {
        (Some(path), Some(hash))
    } else if bridge.is_none() {
        let (path, hash) = crate::webdav::cached_input(c, root, dav, m, cancel, |p| {
            progress(p * 0.25, "Receiving source from WebDAV")
        })?;
        (Some(path), Some(hash))
    } else {
        (None, None)
    };
    let input = match (&bridge, &local) {
        (Some(b), _) => b.url.clone(),
        (_, Some(p)) => string(p)?,
        _ => bail!("No source input"),
    };
    let bridge_port = bridge.as_ref().map(|b| b.port);
    let meta = probe_input(c, &input, bridge_port, cancel)?;
    if let Some(b) = &bridge {
        b.check()?;
    }
    let stream = audio_stream(&meta)
        .context("NO_AUDIO_STREAM: source has no audio; retained, no transcription scheduled")?;
    let expected = numeric(&stream["duration"]);
    let est = (expected.unwrap_or(0.) * 32000.) as u64;
    safety::free(root, c.min_free_gib, est)?;
    safety::json_new(
        &path.join("source.json"),
        &json!({"media":m,"sha256":source_hash,"verification":if bridge.is_some(){"strong-etag-conditional-range"}else{"local-sha256"},"ffprobe":meta}),
    )?;
    let output = path.join("audio.wav");
    ensure!(
        matches!(fs::symlink_metadata(&output),Err(ref e) if e.kind()==std::io::ErrorKind::NotFound),
        "WAV output already exists or cannot be checked"
    );
    let mut a = args(&[
        "-nostdin",
        "-n",
        "-v",
        "error",
        "-xerror",
        "-progress",
        "pipe:1",
        "-nostats",
        "-protocol_whitelist",
        if bridge.is_some() {
            "http,tcp"
        } else {
            "file,pipe"
        },
    ]);
    if bridge.is_some() {
        a.extend(args(&["-format_whitelist", STREAM_FORMATS]));
    }
    a.extend(args(&[
        "-i",
        &input,
        "-map",
        "0:a:0",
        "-vn",
        "-ac",
        "1",
        "-ar",
        "16000",
        "-c:a",
        "pcm_s16le",
        "-rf64",
        "auto",
        &string(&output)?,
    ]));
    let converted = MediaSandbox {
        outputs: &[&output],
        bridge_port,
    }
    .run_guarded(
        &c.ffmpeg,
        &a,
        cancel,
        Duration::from_secs(86400),
        |line| {
            if let (Some(x), Some(d)) = (
                line.strip_prefix("out_time_us=")
                    .and_then(|s| s.parse::<f64>().ok()),
                expected.filter(|x| *x > 0.),
            ) {
                progress(
                    (0.25 + 0.60 * (x / 1e6 / d).clamp(0., 1.)) as f32,
                    "Extracting WAV",
                );
            }
        },
        || {
            guard()?;
            safety::free(root, c.min_free_gib, 0).map(|_| ())
        },
    )?;
    ensure!(
        converted.stderr.trim().is_empty(),
        "FFmpeg conversion reported errors: {}",
        converted.stderr
    );
    progress(0.87, "Full decoding and output validation");
    let d = validate_wav(c, &output, expected, cancel, guard)?;
    let mut files = crate::inventory::AUDIO.to_vec();
    let mut source_audio = None;
    if c.keep_source_audio {
        let rate = numeric(&stream["sample_rate"]).context("Unknown source sample rate")?;
        let channels = numeric(&stream["channels"]).context("Unknown source channels")?;
        ensure!(
            rate >= 1. && rate <= 768000. && channels >= 1. && channels <= 64.,
            "Invalid source audio format"
        );
        let codec = if stream["sample_fmt"]
            .as_str()
            .is_some_and(|s| s.starts_with("flt") || s.starts_with("dbl"))
        {
            "pcm_f64le"
        } else {
            "pcm_s32le"
        };
        let target = path.join("source-audio.wav");
        safety::free(
            root,
            c.min_free_gib,
            (d * rate * channels * if codec == "pcm_f64le" { 8. } else { 4. }) as u64,
        )?;
        let mut argv = args(&[
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            if bridge.is_some() {
                "http,tcp"
            } else {
                "file,pipe"
            },
        ]);
        if bridge.is_some() {
            argv.extend(args(&["-format_whitelist", STREAM_FORMATS]));
        }
        argv.extend(args(&[
            "-i",
            &input,
            "-map",
            "0:a:0",
            "-vn",
            "-c:a",
            codec,
            "-rf64",
            "auto",
            &string(&target)?,
        ]));
        progress(0.88, "Extracting source fidelity audio");
        let result = MediaSandbox {
            outputs: &[&target],
            bridge_port,
        }
        .run_guarded(
            &c.ffmpeg,
            &argv,
            cancel,
            Duration::from_secs(86400),
            |_| {},
            || safety::free(root, c.min_free_gib, 0).map(|_| ()),
        )?;
        ensure!(
            result.stderr.trim().is_empty(),
            "Source fidelity extraction failed: {}",
            result.stderr
        );
        let probe = probe(c, &target, cancel)?;
        let actual = audio_stream(&probe).context("Source fidelity audio missing")?;
        ensure!(
            actual["codec_name"] == codec
                && numeric(&actual["sample_rate"]) == Some(rate)
                && numeric(&actual["channels"]) == Some(channels)
                && duration(&probe).is_some_and(|v| (v - d).abs() <= 0.25_f64.max(d * 0.002)),
            "Source fidelity audio format or duration mismatch"
        );
        let decoded = MediaSandbox::default().run_guarded(
            &c.ffmpeg,
            &args(&[
                "-nostdin",
                "-v",
                "error",
                "-xerror",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
                &string(&target)?,
                "-map",
                "0:a:0",
                "-f",
                "null",
                "-",
            ]),
            cancel,
            Duration::from_secs(86400),
            |_| {},
            || safety::free(root, c.min_free_gib, 0).map(|_| ()),
        )?;
        ensure!(
            decoded.stderr.trim().is_empty(),
            "Source fidelity decode failed"
        );
        source_audio = Some(probe);
        files.push("source-audio.wav");
    }
    if let Some(p) = &local {
        ensure!(
            Some(safety::hash_file(p, cancel)?) == source_hash,
            "Input changed during conversion"
        );
    }
    if let Some(b) = bridge {
        b.finish()?;
    }
    dav.verify(m, cancel)?;
    ensure!(
        audio_profile(c, cancel)?.1 == fp,
        "Audio tools changed during processing"
    );
    commit(
        root,
        path,
        m,
        Stage::Audio,
        fp,
        String::new(),
        d,
        &files,
        json!({"ffmpeg":version.lines().next(),"source_hash":source_hash,"source_audio_probe":source_audio}),
        cancel,
    )
}
pub use crate::subtitles::validate as validate_srt;
pub fn whisper_preflight(c: &Config, cancel: &AtomicBool) -> Result<String> {
    safety::model_file(&c.whisper_settings.model)?;
    if c.whisper_settings.vad {
        safety::model_file(&c.whisper_settings.vad_model)?;
    }
    whisper_options(c, cancel)?;
    if c.whisper_settings.beam.max(c.whisper_settings.best_of) > 8 {
        let (_, fingerprint, _) = whisper_profile(c, cancel)?;
        verify_decoder_capacity(c, &fingerprint, cancel)?;
        return Ok(format!(
            "Whisper --help passed; actual fixture inference verified requested decoder count {}",
            c.whisper_settings.beam.max(c.whisper_settings.best_of)
        ));
    }
    Ok("Model files found and Whisper --help passed. Model integrity is checked when a job starts.".into())
}
fn whisper_options(c: &Config, cancel: &AtomicBool) -> Result<(Vec<String>, String)> {
    c.whisper_verification.validate()?;
    let a = c.whisper_settings.args()?;
    let h = MediaSandbox::default().short(&c.whisper, &["--help"], cancel)?;
    let h = format!("{}\n{}", h.stdout, h.stderr);
    let switches = [
        "--no-gpu",
        "--flash-attn",
        "--no-flash-attn",
        "--translate",
        "--no-fallback",
        "--split-on-word",
        "--suppress-nst",
        "--vad",
        "--carry-initial-prompt",
    ];
    let mut flags = a.iter();
    while let Some(flag) = flags.next() {
        if !switches.contains(&flag.as_str()) {
            flags.next().context("Missing flag value")?;
        }
        ensure!(
            h.split_whitespace()
                .any(|x| x.trim_end_matches(',') == flag.as_str()),
            "Installed Whisper CLI does not advertise {flag}"
        );
    }
    for flag in [
        "--file",
        "--output-txt",
        "--output-srt",
        "--output-file",
        "--print-progress",
        "--duration",
    ] {
        ensure!(
            h.split_whitespace()
                .any(|x| x.trim_end_matches(',') == flag),
            "Missing Whisper flag {flag}"
        );
    }
    Ok((a, h))
}
pub fn whisper_profile(c: &Config, cancel: &AtomicBool) -> Result<(Vec<String>, String, String)> {
    let executable = safety::executable_hash(&c.whisper, cancel)?;
    let model = safety::model(
        &c.whisper_settings.model,
        &c.whisper_settings.expected_sha256,
        cancel,
    )?;
    let vad = if c.whisper_settings.vad {
        safety::model(
            &c.whisper_settings.vad_model,
            &c.whisper_settings.vad_sha256,
            cancel,
        )?
    } else {
        String::new()
    };
    let (a, h) = whisper_options(c, cancel)?;
    // Upstream whisper-cli builds do not necessarily implement --version.
    // The executable digest identifies all builds and detects replacement,
    // including two executables with identical version strings.
    let v = if h
        .split_whitespace()
        .any(|x| x.trim_end_matches(',') == "--version")
    {
        let v = MediaSandbox::default().short(&c.whisper, &["--version"], cancel)?;
        let text = format!("{}{}", v.stdout, v.stderr);
        ensure!(!text.trim().is_empty(), "Whisper version response empty");
        format!("{}; executable SHA-256 {executable}", text.trim())
    } else {
        format!("Whisper CLI executable SHA-256 {executable}; --version not advertised")
    };
    ensure!(
        safety::executable_hash(&c.whisper, cancel)? == executable,
        "Whisper executable changed during capability checks"
    );
    let mut fp = safety::hash_bytes(&serde_json::to_vec(&(
        &a,
        &model,
        &vad,
        &v,
        &h,
        &c.whisper_verification,
        c.punctuation_style,
    ))?);
    if c.whisper_settings.processors == 1 {
        if let Some(worker) = crate::whisper_worker::executable(&executable) {
            fp = safety::hash_bytes(&serde_json::to_vec(&(
                fp,
                safety::hash_file(&worker, cancel)?,
            ))?);
        }
    }
    Ok((a, fp, v))
}
/// For requests beyond the common upstream ceiling, require actual inference on the configured local backend.
/// Cache by the verified executable/model/settings fingerprint only for the current process.
fn verify_decoder_capacity(c: &Config, fingerprint: &str, cancel: &AtomicBool) -> Result<()> {
    if c.whisper_settings.beam.max(c.whisper_settings.best_of) <= 8 {
        return Ok(());
    }
    static VERIFIED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let mut verified = VERIFIED
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| anyhow::anyhow!("Decoder capability cache unavailable"))?;
    if verified.contains(fingerprint) {
        return Ok(());
    }
    safety::check_cancel(cancel)?;
    ensure!(Path::new(&c.fixture).is_file(), "Decoder capability unknown; local diagnostic WAV missing. Select compatible beam/best-of 8 or provide a fixture.");
    let mut profile = c.whisper_settings.clone();
    // A silent fixture would otherwise be skipped by VAD before testing the decoder allocation.
    profile.vad = false;
    profile.prompt.clear();
    profile.carry_prompt = false;
    profile.no_context = true;
    profile.max_context = 0;
    let args = profile.args()?;
    let cpu = crate::thermal::dispatch(
        &c.native_helper,
        &c.thermal_policy,
        cancel,
        profile.gpu,
        || {},
    )? == crate::thermal::Decision::CpuFallback;
    ensure!(
        !cpu,
        "Decoder capability probe postponed during GPU cooling; retry after recovery"
    );
    let guard = || crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false);
    let failure = || {
        format!("Requested decoder count {} is unverified. Use a supported beam/best-of setting (8 or below) or verify the installed build.",profile.beam.max(profile.best_of))
    };
    let mut cli_args = args.clone();
    cli_args.extend(crate::pipeline::args(&[
        "--file",
        &c.fixture,
        "--duration",
        "1000",
    ]));
    let output = MediaSandbox::default()
        .run_guarded(
            &c.whisper,
            &cli_args,
            cancel,
            Duration::from_secs(120),
            |_| {},
            guard,
        )
        .with_context(failure)?;
    let cli_log = format!("{}\n{}", output.stdout, output.stderr);
    let check = |log: &str| -> Result<()> {
        let lower = log.to_lowercase();
        ensure!(
            lower.contains("whisper_print_timings")
                && !lower.contains("error:")
                && !lower.contains("failed to")
                && !lower.contains("too many decoders requested"),
            "{}",
            failure()
        );
        ensure!(
            !profile.gpu || gpu_confirmed(log),
            "Decoder capability probe did not confirm Metal"
        );
        Ok(())
    };
    check(&cli_log)?;
    if profile.processors == 1 {
        if let Some(exe) =
            crate::whisper_worker::executable(&safety::executable_hash(&c.whisper, cancel)?)
        {
            let mut session = crate::whisper_worker::Session::default();
            let (_, _, _, log, _) = session
                .transcribe(
                    crate::whisper_worker::Profile {
                        exe: &exe,
                        args: &args,
                        key: fingerprint,
                    },
                    &c.fixture,
                    cancel,
                    |_| {},
                    guard,
                )
                .with_context(failure)?;
            check(&log)?;
        }
    }
    verified.insert(fingerprint.into());
    Ok(())
}
pub fn gpu_confirmed(log: &str) -> bool {
    let log = log.to_lowercase();
    // Silero VAD creates a separate CPU-only backend. Its "no GPU found"
    // message must not invalidate the main Whisper model's Metal backend.
    let main = log
        .split("whisper_vad_init_from_file_with_params:")
        .next()
        .unwrap_or("");
    let selected = main.lines().any(|line| {
        line.starts_with("whisper_backend_init_gpu:")
            && (line.contains("using mtl") || line.contains("using metal"))
    });
    selected && !main.contains("no gpu found") && !main.contains("failed to initialize metal")
}

pub fn cpu_confirmed(log: &str) -> bool {
    let main = log
        .split("whisper_vad_init_from_file_with_params:")
        .next()
        .unwrap_or("");
    !gpu_confirmed(main)
        && main.lines().any(|line| {
            line.starts_with("whisper_init_with_params_no_state:")
                && line.split_once('=').is_some_and(|(name, value)| {
                    name.trim_end().ends_with("use gpu")
                        && value.split_whitespace().next() == Some("0")
                })
        })
}

#[cfg(test)]
mod gpu_tests {
    use super::{cpu_confirmed, gpu_confirmed};
    #[test]
    fn distinguishes_whisper_metal_from_cpu_vad() {
        assert!(cpu_confirmed(
            "whisper_init_with_params_no_state: use gpu    = 0\n"
        ));
        assert!(!cpu_confirmed("whisper_vad_init_from_file_with_params: loading model\nwhisper_init_with_params_no_state: use gpu = 0"));
        let metal = "whisper_backend_init_gpu: using MTL0 backend\nggml_metal_init: found device: Apple M3 Max\n";
        assert!(gpu_confirmed(metal));
        assert!(gpu_confirmed(&format!("{metal}whisper_vad_init_from_file_with_params: loading VAD model\nwhisper_backend_init_gpu: no GPU found")));
        assert!(!gpu_confirmed("ggml_metal_device_init: found device"));
        assert!(!gpu_confirmed(&format!(
            "{metal}whisper_backend_init_gpu: no GPU found"
        )));
        assert!(!gpu_confirmed(&format!("whisper_backend_init_gpu: no GPU found\nwhisper_vad_init_from_file_with_params: loading VAD model\n{metal}")));
        assert!(!gpu_confirmed(&format!(
            "{metal}failed to initialize metal"
        )));
    }
}

pub const WHISPER_BATCH_LIMIT: usize = 4;

pub fn whisper_batch_supported(c: &Config, cancel: &AtomicBool) -> Result<bool> {
    // Upstream's parallel VAD path can retain segments from the prior input if
    // the next input has no speech. Keep multi-processor jobs in fresh processes.
    if c.whisper_settings.processors != 1 {
        return Ok(false);
    }
    let (_, help) = whisper_options(c, cancel)?;
    Ok(help.lines().any(|line| line.contains("file0 file1 ...")))
}

pub fn transcript(
    c: &Config,
    root: &Path,
    m: &Media,
    force: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Saved> {
    transcripts(c, root, &[m], force, cancel, |_, fraction, label| {
        progress(fraction, label);
    })?
    .pop()
    .context("Missing transcript result")?
}

struct TranscriptInput<'a> {
    index: usize,
    media: &'a Media,
    audio: Saved,
    output: PathBuf,
    wav: String,
}

fn prepare_transcript(
    root: &Path,
    m: &Media,
    fingerprint: &str,
    force: bool,
    cancel: &AtomicBool,
) -> Result<(Saved, Option<Saved>)> {
    let audio = latest(root, m, Stage::Audio, None, None, cancel)?
        .context("No validated WAV for this source revision")?;
    let existing = if force {
        None
    } else {
        reusable(
            root,
            m,
            Stage::Transcript,
            Some(&audio.artifact.id),
            fingerprint,
            cancel,
        )?
    };
    Ok((audio, existing))
}

/// Transcribe validated WAV inputs; preserve their lineage in each successful transcript artifact.
pub fn transcripts(
    c: &Config,
    root: &Path,
    media: &[&Media],
    force: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, f32, &str),
) -> Result<Vec<Result<Saved>>> {
    ensure!(
        (1..=WHISPER_BATCH_LIMIT).contains(&media.len()),
        "Invalid Whisper batch size"
    );
    ensure!(
        media.len() == 1 || whisper_batch_supported(c, cancel)?,
        "Whisper multi-input mode requires a compatible single-processor profile"
    );
    let (mut args_out, fingerprint, version) = whisper_profile(c, cancel)?;
    verify_decoder_capacity(c, &fingerprint, cancel)?;
    let worker_args = args_out.clone();
    let (_, help) = whisper_options(c, cancel)?;
    let full_json = help
        .split_whitespace()
        .any(|flag| flag.trim_end_matches(',') == "--output-json-full");
    let worker = if c.whisper_settings.processors == 1 {
        crate::whisper_worker::executable(&safety::executable_hash(&c.whisper, cancel)?)
    } else {
        None
    };
    let mut results: Vec<_> = media.iter().map(|_| None).collect();
    let mut pending = Vec::new();
    for (index, &item) in media.iter().enumerate() {
        match prepare_transcript(root, item, &fingerprint, force, cancel) {
            Ok((_, Some(existing))) => results[index] = Some(Ok(existing)),
            Err(error) => results[index] = Some(Err(error)),
            Ok((audio, None)) => {
                let output = safety::new_media_run(root, "transcripts", item)?;
                let wav = string(&audio.path.join("audio.wav"))?;
                args_out.extend(args(&[
                    "--file",
                    &wav,
                    "--output-file",
                    &string(&output.join("raw"))?,
                ]));
                pending.push(TranscriptInput {
                    index,
                    media: item,
                    audio,
                    output,
                    wav,
                });
            }
        }
    }
    if !pending.is_empty() {
        safety::free(root, c.min_free_gib, 0)?;
        args_out.extend(args(&["--output-txt", "--output-srt", "--print-progress"]));
        let allowed: Vec<_> = pending
            .iter()
            .flat_map(|item| {
                let mut paths = vec![item.output.join("raw.txt"), item.output.join("raw.srt")];
                if full_json {
                    paths.push(item.output.join("raw.json"));
                }
                paths
            })
            .collect();
        let markers: Vec<_> = pending
            .iter()
            .map(|item| format!("processing '{}' (", item.wav))
            .collect();
        let mut observed = Vec::new();
        let mut active = (pending.len() == 1).then_some(0);
        progress(pending[0].index, 0., "Loading Whisper model");
        let mut retained = vec![false; media.len()];
        let mut thermal_cpu = vec![false; media.len()];
        let using_worker = worker.is_some();
        let output = if let Some(exe) = worker {
            let mut session = crate::whisper_worker::SESSION
                .lock()
                .map_err(|_| anyhow::anyhow!("Whisper worker lock failed"))?;
            let mut combined = String::new();
            for (index, item) in pending.iter().enumerate() {
                let cpu_fallback = crate::thermal::dispatch(
                    &c.native_helper,
                    &c.thermal_policy,
                    cancel,
                    c.whisper_settings.gpu,
                    || {
                        progress(
                            item.index,
                            0.,
                            "Paused: thermal pressure or monitor unavailable",
                        );
                    },
                )? == crate::thermal::Decision::CpuFallback;
                thermal_cpu[item.index] = cpu_fallback;
                let thermal_args = if cpu_fallback {
                    let mut args = worker_args.clone();
                    args.push("--no-gpu".into());
                    args
                } else {
                    worker_args.clone()
                };
                let worker_key = if cpu_fallback {
                    format!("{fingerprint}:thermal-cpu")
                } else {
                    fingerprint.clone()
                };
                if cpu_fallback {
                    progress(item.index, 0., "Thermal pressure: CPU fallback");
                }
                progress(item.index, 0., "Transcribing");
                let (txt, srt, evidence, log, reused) = session.transcribe(
                    crate::whisper_worker::Profile {
                        exe: &exe,
                        args: &thermal_args,
                        key: &worker_key,
                    },
                    &item.wav,
                    cancel,
                    |fraction| progress(item.index, fraction, "Transcribing"),
                    || {
                        crate::thermal::check_active(
                            &c.native_helper,
                            &c.thermal_policy,
                            cancel,
                            cpu_fallback,
                        )?;
                        safety::free(root, c.min_free_gib, 0).map(|_| ())
                    },
                )?;
                ensure!(
                    log.contains("whisper_print_timings")
                        && !log.to_lowercase().contains("error:")
                        && !log.to_lowercase().contains("failed to")
                        && (if cpu_fallback {
                            cpu_confirmed(&log)
                        } else {
                            !c.whisper_settings.gpu || gpu_confirmed(&log)
                        }),
                    "Whisper backend or timing verification failed"
                );
                safety::write_new(&item.output.join("raw.txt"), &txt)?;
                safety::write_new(&item.output.join("raw.srt"), &srt)?;
                safety::write_new(&item.output.join("raw.json"), &evidence)?;
                safety::write_new(&item.output.join("whisper.log"), log.as_bytes())?;
                retained[item.index] = reused;
                observed.push(index);
                if combined.is_empty() {
                    combined = log;
                }
            }
            crate::process::Output {
                stdout: String::new(),
                stderr: combined,
                truncated: false,
            }
        } else {
            crate::whisper_worker::release()?;
            if full_json {
                args_out.push("--output-json-full".into());
            }
            let cpu_fallback = crate::thermal::dispatch(
                &c.native_helper,
                &c.thermal_policy,
                cancel,
                c.whisper_settings.gpu,
                || {
                    progress(
                        pending[0].index,
                        0.,
                        "Paused: thermal pressure or monitor unavailable",
                    );
                },
            )? == crate::thermal::Decision::CpuFallback;
            if cpu_fallback {
                args_out.push("--no-gpu".into());
                for item in &pending {
                    thermal_cpu[item.index] = true;
                }
            }
            let result = MediaSandbox {
                outputs: &allowed.iter().map(PathBuf::as_path).collect::<Vec<_>>(),
                ..Default::default()
            }
            .run_guarded(
                &c.whisper,
                &args_out,
                cancel,
                Duration::from_secs(86400 * pending.len() as u64),
                |line| {
                    if let Some(index) = markers.iter().position(|marker| line.contains(marker)) {
                        observed.push(index);
                        active = Some(index);
                        progress(pending[index].index, 0., "Transcribing");
                    }
                    if let (Some(index), Some(fraction)) = (
                        active,
                        line.split("progress =")
                            .nth(1)
                            .and_then(|part| {
                                part.trim().trim_end_matches('%').trim().parse::<f32>().ok()
                            })
                            .filter(|progress| progress.is_finite()),
                    ) {
                        progress(
                            pending[index].index,
                            (fraction / 100.).clamp(0., 0.99),
                            "Transcribing",
                        );
                    }
                },
                || {
                    crate::thermal::check_active(
                        &c.native_helper,
                        &c.thermal_policy,
                        cancel,
                        cpu_fallback,
                    )?;
                    safety::free(root, c.min_free_gib, 0).map(|_| ())
                },
            )?;
            for item in &pending {
                safety::write_new(&item.output.join("whisper.log"), result.stderr.as_bytes())?;
            }
            result
        };
        let log = output.stderr.to_lowercase();
        ensure!(
            !log.contains("failed to") && !log.contains("error:"),
            "Whisper reported error; inspect retained log"
        );
        ensure!(
            log.contains("whisper_print_timings")
                || output.stdout.contains("whisper_print_timings"),
            "Whisper completion timings not observed"
        );
        if pending.len() > 1 {
            ensure!(
                observed.into_iter().eq(0..pending.len()),
                "Whisper did not confirm each batch input in order"
            );
        }
        if !using_worker && thermal_cpu[pending[0].index] {
            ensure!(
                cpu_confirmed(&log),
                "Thermal CPU execution not confirmed by Whisper logs"
            );
        }
        if c.whisper_settings.gpu && !using_worker && !thermal_cpu[pending[0].index] {
            ensure!(
                gpu_confirmed(&log),
                "Metal execution not confirmed by logs; no silent CPU fallback accepted"
            );
        }
        let (_, after, _) = whisper_profile(c, cancel)?;
        ensure!(
            after == fingerprint,
            "Whisper executable or model/settings changed during inference"
        );
        let group_size = pending.len();
        for item in pending {
            safety::check_cancel(cancel)?;
            let index = item.index;
            let result = (|| {
                let txt =
                    std::io::read_to_string(safety::open_artifact(&item.output.join("raw.txt"))?)?;
                let srt =
                    std::io::read_to_string(safety::open_artifact(&item.output.join("raw.srt"))?)?;
                let cues = validate_srt(&txt, &srt, item.audio.artifact.duration)?;
                progress(item.index, 0.99, "Verifying transcript");
                let speech_evidence =
                    if c.whisper_verification.enabled && c.whisper_verification.detect_gaps {
                        match saved_speech_evidence(root, &item, cancel)? {
                            Some(evidence) => Some(evidence),
                            None => fresh_speech_evidence(c, root, &item, cancel)?,
                        }
                    } else {
                        None
                    };
                let mut report = crate::transcript_verification::inspect(
                    &srt,
                    item.audio.artifact.duration,
                    speech_evidence.as_deref().unwrap_or_default(),
                    &c.whisper_verification,
                )?;
                report.speech_evidence_available = speech_evidence.is_some();
                let mut names = crate::inventory::SPEECH.to_vec();
                names.extend(["raw.txt", "raw.srt", "verification.json"]);
                if using_worker || full_json {
                    let evidence: serde_json::Value = serde_json::from_reader(
                        safety::open_artifact(&item.output.join("raw.json"))?,
                    )?;
                    crate::transcript_verification::apply_token_evidence(
                        &mut report,
                        &evidence,
                        item.audio.artifact.duration,
                        &c.whisper_verification,
                    );
                    names.push("raw.json");
                }
                let retry_files = verify_ranges(c, root, &item, &mut report, cancel, |label| {
                    progress(item.index, 0.99, label)
                })?;
                names.extend(retry_files.iter().map(String::as_str));
                safety::json_new(&item.output.join("verification.json"), &report)?;
                let formatted = crate::transcript_format::format(
                    &txt,
                    &srt,
                    item.audio.artifact.duration,
                    c.punctuation_style,
                )?;
                safety::write_new(&item.output.join("transcript.txt"), formatted.0.as_bytes())?;
                safety::write_new(&item.output.join("transcript.srt"), formatted.1.as_bytes())?;
                validate_saved(root, &item.audio, cancel)?;
                commit(
                    root,
                    item.output,
                    item.media,
                    Stage::Transcript,
                    fingerprint.clone(),
                    item.audio.artifact.id,
                    item.audio.artifact.duration,
                    &names,
                    json!({"version":version,"settings":c.whisper_settings,"cue_count":cues,
                        "empty_requires_review":cues==0,"verification_requires_review":report.requires_review(),"verification_ranges":report.ranges.len(),"punctuation_style":c.punctuation_style,"model_load_group_size":group_size,"retained_context":retained[item.index],"thermal_cpu_fallback":thermal_cpu[item.index],"effective_gpu":c.whisper_settings.gpu && !thermal_cpu[item.index]}),
                    cancel,
                )
            })();
            results[index] = Some(result);
        }
    }
    results
        .into_iter()
        .map(|result| result.context("Missing transcript result"))
        .collect()
}
/// Use existing, validated SoundAnalysis evidence for the same immutable WAV lineage.
fn saved_speech_evidence(
    root: &Path,
    item: &TranscriptInput<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<(u64, u64)>>> {
    for saved in artifacts(root, item.media, Stage::Classification)?
        .into_iter()
        .rev()
    {
        safety::check_cancel(cancel)?;
        if !saved.artifact.files.contains_key("sound-summary.json")
            || validate_saved(root, &saved, cancel).is_err()
        {
            continue;
        }
        let classification: Value = safety::read_json(&saved.path.join("classification.json"))?;
        if classification["audio_id"].as_str() != Some(&item.audio.artifact.id)
            || classification["audio_engine"] != "complete"
        {
            continue;
        }
        let summary: Value = safety::read_json(&saved.path.join("sound-summary.json"))?;
        let sounds: Vec<crate::classification::Sound> =
            serde_json::from_value(summary["sounds"].clone())?;
        let duration = (item.audio.artifact.duration * 1000.).round() as u64;
        return Ok(Some(
            sounds
                .iter()
                .filter(|sound| sound.label == "speech")
                .flat_map(|sound| &sound.sustained)
                .map(|interval| {
                    (
                        (interval.start * 1000.).round() as u64,
                        ((interval.end * 1000.).round() as u64).min(duration),
                    )
                })
                .filter(|(start, end)| start < end)
                .collect(),
        ));
    }
    Ok(None)
}
/// Obtain independent speech hints without gating or changing the source WAV.
fn fresh_speech_evidence(
    c: &Config,
    root: &Path,
    item: &TranscriptInput<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Vec<(u64, u64)>>> {
    let mut intervals = Vec::new();
    let mut complete = false;
    let duration = item.audio.artifact.duration;
    let result = MediaSandbox::default().stream_stdout(
        &c.native_helper,
        &["analyze".into(), item.wav.clone()],
        cancel,
        Duration::from_secs(86400),
        &mut |line| {
            if line == r#"{"completed":true}"# {
                complete = true;
                return Ok(());
            }
            let value: Value = serde_json::from_str(line)?;
            if value.get("classifier").is_some() {
                return Ok(());
            }
            let event: SoundEvent = serde_json::from_value(value)?;
            ensure!(
                event.start.is_finite()
                    && event.duration.is_finite()
                    && event.start >= 0.
                    && event.duration > 0.
                    && event.start < duration
                    && event.start + event.duration <= duration + 3.
                    && (0.0..=1.0).contains(&event.confidence),
                "Invalid speech evidence"
            );
            if event.label == "speech" && event.confidence >= 0.65 {
                intervals.push((
                    (event.start * 1000.).round() as u64,
                    ((event.start + event.duration).min(duration) * 1000.).round() as u64,
                ));
            }
            Ok(())
        },
        || {
            crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)?;
            safety::free(root, c.min_free_gib, 0).map(|_| ())
        },
    );
    safety::check_cancel(cancel)?;
    Ok((result.is_ok() && complete).then_some(intervals))
}
/// Retry bounded suspicious windows with fresh CLI contexts. Candidates stay separate until an explicit review accepts them.
fn verify_ranges(
    c: &Config,
    root: &Path,
    item: &TranscriptInput<'_>,
    report: &mut crate::transcript_verification::Report,
    cancel: &AtomicBool,
    mut progress: impl FnMut(&str),
) -> Result<Vec<String>> {
    let windows = report.retry_windows(
        &c.whisper_verification,
        (item.audio.artifact.duration * 1000.).round() as u64,
    );
    let mut files = Vec::new();
    if windows.is_empty() {
        return Ok(files);
    }
    let (_, help) = whisper_options(c, cancel)?;
    if !help
        .split_whitespace()
        .any(|flag| flag.trim_end_matches(',') == "--offset-t")
    {
        return Ok(files);
    }
    crate::whisper_worker::release()?;
    let alternate_vad = c.whisper_verification.alternate_vad
        && safety::model_file(&c.whisper_settings.vad_model).is_ok();
    if alternate_vad {
        safety::model(
            &c.whisper_settings.vad_model,
            &c.whisper_settings.vad_sha256,
            cancel,
        )?;
    }
    let enhanced = if c.whisper_verification.enhanced_audio {
        let path = item.output.join("verification-enhanced.wav");
        let argv = args(&[
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
            &item.wav,
            "-map",
            "0:a:0",
            "-af",
            "highpass=f=80,lowpass=f=7000,volume=0.9",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            "-rf64",
            "auto",
            "-f",
            "wav",
            &string(&path)?,
        ]);
        progress("Preparing optional enhanced audio");
        let output = MediaSandbox {
            outputs: &[&path],
            ..Default::default()
        }
        .run_guarded(
            &c.ffmpeg,
            &argv,
            cancel,
            Duration::from_secs(86400),
            |_| {},
            || {
                crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)?;
                safety::free(root, c.min_free_gib, 0).map(|_| ())
            },
        )?;
        ensure!(
            output.stderr.trim().is_empty(),
            "Enhanced audio: {}",
            output.stderr
        );
        validate_wav(c, &path, Some(item.audio.artifact.duration), cancel, || {
            crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)?;
            safety::free(root, c.min_free_gib, 0).map(|_| ())
        })?;
        ensure!(
            crate::wav::samples(&path)? == crate::wav::samples(Path::new(&item.wav))?,
            "Enhanced audio changed the sample count"
        );
        safety::json_new(
            &item.output.join("verification-enhanced.json"),
            &json!({
                "arguments": argv,
                "source_audio_id": item.audio.artifact.id,
                "source_sha256": item.audio.artifact.files.get("audio.wav"),
                "enhanced_sha256": safety::hash_artifact(&path, cancel)?,
                "filter": "highpass=f=80,lowpass=f=7000,volume=0.9",
                "sample_rate": 16000, "channels": 1
            }),
        )?;
        files.extend([
            "verification-enhanced.wav".into(),
            "verification-enhanced.json".into(),
        ]);
        Some(string(&path)?)
    } else {
        None
    };
    for (index, (start, end)) in windows.into_iter().enumerate() {
        if end > i32::MAX as u64 {
            continue;
        }
        for attempt in 0..c.whisper_verification.max_attempts {
            safety::check_cancel(cancel)?;
            safety::free(root, c.min_free_gib, 0)?;
            let cpu = crate::thermal::dispatch(
                &c.native_helper,
                &c.thermal_policy,
                cancel,
                c.whisper_settings.gpu,
                || progress("Waiting for thermal recovery"),
            )? == crate::thermal::Decision::CpuFallback;
            let mut profile = c.whisper_settings.clone();
            profile.no_context = true;
            profile.max_context = 0;
            profile.carry_prompt = false;
            profile.prompt.clear();
            // Keep the source time axis; only alternate VAD when a local model is configured.
            profile.vad = alternate_vad && attempt % 2 == 1;
            profile.no_speech = if attempt % 2 == 0 { 0.60 } else { 0.70 };
            if cpu {
                profile.gpu = false;
            }
            let prefix = format!("retry-{index}-{attempt}");
            let txt = format!("{prefix}.txt");
            let srt = format!("{prefix}.srt");
            let log = format!("{prefix}.log");
            let txt_path = item.output.join(&txt);
            let srt_path = item.output.join(&srt);
            let mut argv = profile.args()?;
            let use_enhanced = enhanced.is_some()
                && (attempt % 2 == 1 || c.whisper_verification.max_attempts == 1);
            argv.extend(args(&[
                "--file",
                if use_enhanced {
                    enhanced.as_deref().unwrap()
                } else {
                    &item.wav
                },
                "--offset-t",
                &start.to_string(),
                "--duration",
                &(end - start).to_string(),
                "--output-file",
                &string(&item.output.join(&prefix))?,
                "--output-txt",
                "--output-srt",
                "--print-progress",
            ]));
            progress("Retrying flagged transcript range");
            let mut receipt = crate::transcript_verification::Attempt {
                start_ms: start,
                end_ms: end,
                args: argv.clone(),
                txt: None,
                srt: None,
                log: None,
                error: None,
                enhanced_audio: use_enhanced,
            };
            let result = MediaSandbox {
                outputs: &[&txt_path, &srt_path],
                ..Default::default()
            }
            .run_guarded(
                &c.whisper,
                &argv,
                cancel,
                Duration::from_secs(300),
                |_| {},
                || {
                    crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, cpu)?;
                    safety::free(root, c.min_free_gib, 0).map(|_| ())
                },
            );
            match result {
                Ok(output) => {
                    safety::write_new(&item.output.join(&log), output.stderr.as_bytes())?;
                    files.push(log.clone());
                    receipt.log = Some(log);
                    let validated = (|| -> Result<()> {
                        ensure!(
                            !output.stderr.to_lowercase().contains("error:")
                                && !output.stderr.to_lowercase().contains("failed to"),
                            "Whisper retry reported an error"
                        );
                        ensure!(
                            !profile.gpu || gpu_confirmed(&output.stderr),
                            "Whisper retry GPU execution unconfirmed"
                        );
                        let candidate_txt =
                            std::io::read_to_string(safety::open_artifact(&txt_path)?)?;
                        let candidate_srt =
                            std::io::read_to_string(safety::open_artifact(&srt_path)?)?;
                        validate_srt(&candidate_txt, &candidate_srt, item.audio.artifact.duration)?;
                        let cues =
                            crate::subtitles::cues(&candidate_srt, item.audio.artifact.duration)?;
                        ensure!(
                            cues.iter().all(|cue| cue.start >= start.saturating_sub(200)
                                && cue.end <= end.saturating_add(1500)),
                            "Retry timestamps do not match the requested recording range"
                        );
                        Ok(())
                    })();
                    if let Err(error) = validated {
                        receipt.error = Some(format!("{error:#}"));
                    } else {
                        let candidate_srt =
                            std::io::read_to_string(safety::open_artifact(&srt_path)?)?;
                        let original = std::io::read_to_string(safety::open_artifact(
                            &item.output.join("raw.srt"),
                        )?)?;
                        report
                            .comparisons
                            .push(crate::transcript_verification::compare(
                                &original,
                                &candidate_srt,
                                item.audio.artifact.duration,
                                report.attempts.len(),
                                start,
                                end,
                            )?);
                        receipt.txt = Some(txt.clone());
                        receipt.srt = Some(srt.clone());
                        files.extend([txt, srt]);
                    }
                }
                Err(error) => {
                    safety::check_cancel(cancel)?;
                    safety::free(root, c.min_free_gib, 0)?;
                    receipt.error = Some(format!("{error:#}"));
                }
            }
            report.attempts.push(receipt);
        }
    }
    Ok(files)
}

/// Verify an existing transcript using its validated WAV. A requested range
/// restricts decoding to that interval; no primary transcription is rerun.
pub(crate) fn verify_transcript(
    c: &Config,
    root: &Path,
    m: &Media,
    expected_id: &str,
    range: Option<(u64, u64)>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(&str),
) -> Result<Saved> {
    let audio = latest(root, m, Stage::Audio, None, None, cancel)?.context("No validated WAV")?;
    let current = latest(
        root,
        m,
        Stage::Transcript,
        Some(&audio.artifact.id),
        None,
        cancel,
    )?
    .context("No validated transcript")?;
    ensure!(
        current.artifact.id == expected_id,
        "Transcript changed. Reload review."
    );
    ensure!(
        current.artifact.files.contains_key("raw.srt"),
        "This legacy transcript has no raw subtitles; transcribe it first."
    );
    let duration = audio.artifact.duration;
    let duration_ms = (duration * 1000.).round() as u64;
    if let Some((start, end)) = range {
        ensure!(
            start < end && end <= duration_ms,
            "Invalid verification range"
        );
    }
    safety::free(root, c.min_free_gib, 0)?;
    let output = safety::new_media_run(root, "transcripts", m)?;
    let mut names = Vec::new();
    for name in [
        "transcript.txt",
        "transcript.srt",
        "raw.txt",
        "raw.srt",
        "raw.json",
        "whisper.log",
        "manual-selection.json",
    ] {
        if !current.artifact.files.contains_key(name) {
            continue;
        }
        safety::check_cancel(cancel)?;
        safety::free(root, c.min_free_gib, 0)?;
        let mut input = safety::open_artifact(&current.path.join(name))?;
        let mut dest = safety::create_new(&output.join(name))?;
        std::io::copy(&mut input, &mut dest)?;
        names.push(name.to_owned());
    }
    let item = TranscriptInput {
        index: 0,
        media: m,
        wav: string(&audio.path.join("audio.wav"))?,
        audio,
        output,
    };
    let raw = std::io::read_to_string(safety::open_artifact(&item.output.join("raw.srt"))?)?;
    let speech = if c.whisper_verification.detect_gaps {
        match saved_speech_evidence(root, &item, cancel)? {
            Some(evidence) => Some(evidence),
            None => fresh_speech_evidence(c, root, &item, cancel)?,
        }
    } else {
        None
    };
    let mut settings = c.clone();
    settings.whisper_verification.enabled = true;
    settings.whisper_verification.auto_retry = true;
    let mut report = crate::transcript_verification::inspect(
        &raw,
        duration,
        speech.as_deref().unwrap_or_default(),
        &settings.whisper_verification,
    )?;
    report.speech_evidence_available = speech.is_some();
    if current.artifact.files.contains_key("raw.json") {
        let evidence: serde_json::Value =
            serde_json::from_reader(safety::open_artifact(&item.output.join("raw.json"))?)?;
        crate::transcript_verification::apply_token_evidence(
            &mut report,
            &evidence,
            duration,
            &settings.whisper_verification,
        );
    }
    if let Some((start_ms, end_ms)) = range {
        report.ranges = vec![crate::transcript_verification::FlaggedRange {
            start_ms,
            end_ms,
            reasons: vec!["User requested range".into()],
        }];
    }
    let extra = verify_ranges(&settings, root, &item, &mut report, cancel, &mut progress)?;
    ensure!(
        range.is_none() || !report.attempts.is_empty(),
        "Whisper cannot retry this range; check offset support and range limits"
    );
    names.extend(extra);
    safety::json_new(&item.output.join("verification.json"), &report)?;
    names.push("verification.json".into());
    safety::json_new(
        &item.output.join("verification-source.json"),
        &json!({
            "previous_transcript_id": current.artifact.id, "requested_range": range
        }),
    )?;
    names.push("verification-source.json".into());
    let mut detail = current.artifact.detail.clone();
    detail["verification_requires_review"] = json!(report.requires_review());
    detail["verification_ranges"] = json!(report.ranges.len());
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    validate_saved(root, &item.audio, cancel)?;
    commit(
        root,
        item.output,
        m,
        Stage::Transcript,
        current.artifact.fingerprint,
        item.audio.artifact.id,
        duration,
        &names,
        detail,
        cancel,
    )
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoundEvent {
    pub start: f64,
    pub duration: f64,
    pub label: String,
    pub confidence: f64,
}
/// Times describe overlapping classifier windows, not exact track boundaries.
#[derive(Debug, Serialize, Deserialize)]
pub struct MusicWindow {
    pub start: f64,
    pub end: f64,
    pub peak_confidence: f64,
    pub evidence_count: usize,
}

pub fn music_windows(events: &[SoundEvent], duration: f64) -> Vec<MusicWindow> {
    let mut windows: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.label.as_str(), "music" | "background_music"))
        .filter(|e| e.confidence >= 0.65 && e.start >= 0. && e.start < duration && e.duration > 0.)
        .map(|e| MusicWindow {
            start: e.start,
            end: (e.start + e.duration).min(duration),
            peak_confidence: e.confidence,
            evidence_count: 1,
        })
        .collect();
    windows.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<MusicWindow> = Vec::new();
    let mut last_start = None;
    for window in windows {
        if let Some(previous) = merged.last_mut().filter(|p| window.start <= p.end) {
            previous.end = previous.end.max(window.end);
            previous.peak_confidence = previous.peak_confidence.max(window.peak_confidence);
            if last_start != Some(window.start) {
                previous.evidence_count += 1;
            }
        } else {
            last_start = Some(window.start);
            merged.push(window);
            continue;
        }
        last_start = Some(window.start);
    }
    merged
}

pub const MUSIC_TRANSCRIPT_FILES: [&str; 2] =
    ["transcript-with-music.txt", "transcript-with-music.srt"];

pub fn write_music_transcript(
    directory: &Path,
    transcript: &Saved,
    windows: &[MusicWindow],
) -> Result<bool> {
    use std::io::Read;
    if windows.iter().all(|window| window.evidence_count < 2) {
        return Ok(false);
    }
    let mut txt = String::new();
    let mut srt = String::new();
    safety::open_artifact(&transcript.path.join("transcript.txt"))?.read_to_string(&mut txt)?;
    safety::open_artifact(&transcript.path.join("transcript.srt"))?.read_to_string(&mut srt)?;
    let Some((txt, srt)) =
        crate::subtitles::annotate(&txt, &srt, transcript.artifact.duration, windows)?
    else {
        return Ok(false);
    };
    safety::write_new(&directory.join(MUSIC_TRANSCRIPT_FILES[0]), txt.as_bytes())?;
    safety::write_new(&directory.join(MUSIC_TRANSCRIPT_FILES[1]), srt.as_bytes())?;
    Ok(true)
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Tag {
    pub label: String,
    pub confidence: Option<f64>,
    pub evidence: String,
}
pub(crate) fn ollama_digest(c: &Config) -> Result<String> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()?;
    let v: Value = client
        .get("http://127.0.0.1:11434/api/tags")
        .send()?
        .error_for_status()?
        .json()?;
    let digest = v["models"]
        .as_array()
        .and_then(|a| {
            a.iter().find(|m| {
                m["name"].as_str() == Some(c.ollama_model.as_str())
                    || m["model"].as_str() == Some(c.ollama_model.as_str())
            })
        })
        .and_then(|m| m["digest"].as_str())
        .context("Missing local Ollama model digest")?;
    ensure!(!digest.is_empty(), "Empty model digest");
    Ok(digest.into())
}
fn sound_markers(sounds: &[crate::classification::Sound]) -> Vec<crate::subtitles::Marker> {
    let mut markers = Vec::new();
    for sound in sounds {
        let (onset, end) = match sound.label.as_str() {
            "music" => ("[music]", "[music ends]"),
            "piano" => ("[piano sound]", "[piano sound ends]"),
            "electric_piano" => ("[electric piano sound]", "[electric piano sound ends]"),
            "organ" => ("[organ sound]", "[organ sound ends]"),
            "electronic_organ" => ("[electronic organ sound]", "[electronic organ sound ends]"),
            _ => continue,
        };
        for interval in &sound.sustained {
            markers.push(crate::subtitles::Marker {
                at_ms: (interval.start * 1000.).round() as u64,
                label: onset,
            });
            markers.push(crate::subtitles::Marker {
                at_ms: (interval.end * 1000.).round() as u64,
                label: end,
            });
        }
    }
    markers
}

pub(crate) fn classification_fingerprint(
    c: &Config,
    audio: Option<&Saved>,
    vision: Option<&Saved>,
    model_digest: &str,
    cancel: &AtomicBool,
) -> Result<(String, String)> {
    let sound_enabled = c.sound && audio.is_some();
    if sound_enabled {
        c.sound_settings.validate()?;
    }
    let helper_hash = if sound_enabled {
        safety::executable_hash(&c.native_helper, cancel)?
    } else {
        String::new()
    };
    let os = if sound_enabled {
        MediaSandbox::default()
            .short("/usr/bin/sw_vers", &["-buildVersion"], cancel)?
            .stdout
    } else {
        String::new()
    };
    let fp = safety::hash_bytes(&serde_json::to_vec(&(
        sound_enabled,
        &c.ollama_model,
        &helper_hash,
        model_digest,
        audio.map(|a| &a.artifact.id),
        vision.map(|v| &v.artifact.id),
        &c.sound_settings,
        c.estimate_tone,
        os.trim(),
        "classification-v17-session-evidence",
    ))?);
    Ok((helper_hash, fp))
}
/// Consume validated audio/transcript/selected-frame evidence. OCR does not become speech or an approved tag.
pub fn classify(
    c: &Config,
    root: &Path,
    m: &Media,
    force: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Saved> {
    let audio = latest(root, m, Stage::Audio, None, None, cancel)?;
    let vision = latest(root, m, Stage::Vision, None, None, cancel)?;
    ensure!(
        audio.is_some() || vision.is_some(),
        "Extract audio or analyze frames first"
    );
    let duration = audio
        .as_ref()
        .or(vision.as_ref())
        .unwrap()
        .artifact
        .duration;
    let sound_enabled = c.sound && audio.is_some();
    if sound_enabled {
        c.sound_settings.validate()?;
    }
    let tr = match &audio {
        Some(audio) => latest(
            root,
            m,
            Stage::Transcript,
            Some(&audio.artifact.id),
            None,
            cancel,
        )?,
        None => None,
    };
    let use_ollama = !c.ollama_model.is_empty() && tr.is_some();
    ensure!(
        sound_enabled || use_ollama || vision.is_some(),
        "Enable a classification engine or analyze frames first"
    );
    let parent = tr
        .as_ref()
        .or(audio.as_ref())
        .or(vision.as_ref())
        .unwrap()
        .artifact
        .id
        .clone();
    let (mut visual, vision_transcript_id) = if let Some(vision) = &vision {
        let report: Value = safety::read_json(&vision.path.join("vision.json"))?;
        let evidence = report
            .get("evidence")
            .map(|evidence| serde_json::from_value(evidence.clone()))
            .transpose()?
            .unwrap_or_default();
        (
            evidence,
            report["transcript_id"].as_str().map(str::to_owned),
        )
    } else {
        (crate::vision::VisualEvidence::default(), None)
    };
    let model_lookup = use_ollama.then(|| ollama_digest(c)).transpose();
    let model_digest = model_lookup
        .as_ref()
        .ok()
        .and_then(|result| result.as_deref())
        .unwrap_or("");
    let (helper_hash, fp) =
        classification_fingerprint(c, audio.as_ref(), vision.as_ref(), model_digest, cancel)?;
    if !force && model_lookup.is_ok() {
        if let Some(s) = reusable(root, m, Stage::Classification, Some(&parent), &fp, cancel)? {
            if s.artifact.detail["semantic_status"] != "unavailable" {
                return Ok(s);
            }
        }
    }
    let p = safety::new_media_run(root, "metadata", m)?;
    let (coverage, sounds) = if sound_enabled {
        progress(0.15, "Running SoundAnalysis");
        let mut last_progress = 0.15;
        let sound_progress_span = if !use_ollama { 0.75 } else { 0.49 };
        let wav = audio
            .as_ref()
            .context("No validated audio")?
            .path
            .join("audio.wav");
        let (coverage, sounds) =
            crate::sound::analyze(c, root, &p, &wav, duration, cancel, |fraction| {
                let next = 0.15 + sound_progress_span * fraction;
                if next - last_progress >= 0.01 {
                    last_progress = next;
                    progress(next, "Analyzing sound and music");
                }
            })?;
        (Some(coverage), sounds)
    } else {
        (None, Vec::new())
    };
    let mut tags: Vec<Tag> = sounds
        .iter()
        .filter(|sound| !sound.sustained.is_empty())
        .map(|sound| Tag {
            label: sound.label.clone(),
            confidence: None,
            evidence: format!(
                "{:.1} s of sustained detection ({:.0}% coverage)",
                sound.seconds,
                sound.coverage * 100.
            ),
        })
        .collect();
    let srt = if use_ollama {
        tr.as_ref()
            .map(|t| fs::read_to_string(t.path.join("transcript.srt")))
            .transpose()?
    } else {
        None
    };
    let semantic = match model_lookup.as_ref() {
        Ok(_) => crate::classification::classify(
            srt.as_deref(),
            duration,
            c,
            &sounds,
            cancel,
            |fraction| progress(0.65 + 0.25 * fraction, "Classifying recording"),
        ),
        Err(error) => Err(anyhow::anyhow!("{error:#}")),
    };
    safety::check_cancel(cancel)?;
    let semantic = match semantic {
        Ok(result) => result,
        Err(error) if sound_enabled || vision.is_some() => crate::classification::Semantic {
            status: "unavailable".into(),
            category: "Unknown".into(),
            chunks_completed: 0,
            input_tokens: 0,
            output_tokens: 0,
            issue: Some(format!("{error:#}")),
            evidence: Vec::new(),
        },
        Err(error) => return Err(error),
    };
    let has_speech = tr.as_ref().is_some_and(|transcript| {
        vision_transcript_id
            .as_ref()
            .is_none_or(|id| *id == transcript.artifact.id)
            && transcript.artifact.detail["cue_count"]
                .as_u64()
                .is_some_and(|count| count > 0)
    });
    crate::classification::resolve_keyboard(&sounds, &mut visual);
    let primary_category = crate::classification::fuse_topic(&semantic, &visual, has_speech);
    let sf_status = crate::classification::short_form_status(primary_category, visual.sf_status);
    let sf_basis = if crate::classification::session_category(&semantic.category).is_some() {
        Some(format!("Transcript evidence of {}", semantic.category))
    } else {
        visual.sf_basis.clone()
    };
    let apparent_tone = crate::classification::apparent_tone(&semantic);
    tags.extend(crate::classification::signal_tags(&sounds, &visual));
    tags.push(crate::ocr_policy::propose(
        &semantic,
        &visual,
        primary_category,
    ));
    for evidence in &semantic.evidence {
        for label in &evidence.tags {
            if !tags.iter().any(|tag| tag.label.eq_ignore_ascii_case(label)) {
                tags.push(Tag {
                    label: label.clone(),
                    confidence: None,
                    evidence: format!(
                        "Semantic suggestion from transcript cue {}",
                        evidence.cue + 1
                    ),
                });
            }
        }
    }
    if sound_enabled {
        safety::json_new(
            &p.join("sound-summary.json"),
            &json!({"schema_version":2,"settings":c.sound_settings,"coverage":coverage,"source":m,"engine":"Apple SoundAnalysis","helper_sha256":helper_hash,"duration":duration,"sounds":sounds}),
        )?;
    }
    safety::check_cancel(cancel)?;
    let music = sound_enabled.then(|| {
        sounds
            .iter()
            .filter(|sound| sound.label == "music")
            .flat_map(|sound| &sound.sustained)
            .map(|interval| MusicWindow {
                start: interval.start,
                end: interval.end,
                peak_confidence: interval.peak_confidence,
                evidence_count: interval.distinct_windows,
            })
            .collect::<Vec<_>>()
    });
    let event_count = coverage.as_ref().map_or(0, |coverage| coverage.event_count);
    let audio_assessed = coverage
        .as_ref()
        .is_some_and(|coverage| coverage.analyzed_seconds > 0.);
    let assessment = crate::classification::assessment(&tags, &visual, audio_assessed);
    safety::json_new(
        &p.join("classification.json"),
        &json!({"media":m,"tags":tags,"event_count":event_count,"music_windows":music,"schema_version":2,"primary_category":primary_category,"apparent_transcript_tone":apparent_tone,"semantic":semantic,"audio_engine":if audio_assessed {"complete"} else if sound_enabled {"no_windows"} else {"disabled"},"tag_assessment":assessment,"vision_engine":if vision.is_some() {"complete"} else {"not_assessed"},"visual":visual,"sf_status":sf_status,"sf_basis":sf_basis,"vision_id":vision.as_ref().map(|v| &v.artifact.id),"model_digest":model_digest,"audio_id":audio.as_ref().map(|a| &a.artifact.id),"transcript_id":tr.as_ref().map(|t| &t.artifact.id),"review_required":true}),
    )?;
    if let Some(audio) = &audio {
        validate_saved(root, audio, cancel)?;
    }
    if let Some(vision) = &vision {
        validate_saved(root, vision, cancel)?;
    }
    if let Some(t) = &tr {
        validate_saved(root, t, cancel)?;
    }
    if sound_enabled {
        ensure!(
            safety::executable_hash(&c.native_helper, cancel)? == helper_hash,
            "SoundAnalysis helper changed"
        );
    }
    if use_ollama && semantic.issue.is_none() {
        ensure!(
            ollama_digest(c)? == model_digest,
            "Ollama model changed during classification"
        );
    }
    let mut names = crate::inventory::CLASSIFICATION.to_vec();
    if sound_enabled {
        names.extend_from_slice(crate::inventory::SOUND);
    }
    if let Some(transcript) = &tr {
        if let Some(windows) = &music {
            if write_music_transcript(&p, transcript, windows)? {
                names.extend(MUSIC_TRANSCRIPT_FILES);
            }
        }
        let markers = sound_markers(&sounds);
        if !markers.is_empty() {
            let txt = std::io::read_to_string(safety::open_artifact(
                &transcript.path.join("transcript.txt"),
            )?)?;
            let srt = std::io::read_to_string(safety::open_artifact(
                &transcript.path.join("transcript.srt"),
            )?)?;
            let (text, subtitles, timeline) =
                crate::subtitles::annotate_events(&txt, &srt, duration, markers)?;
            safety::write_new(&p.join("transcript.annotated.txt"), text.as_bytes())?;
            safety::write_new(&p.join("transcript.annotated.srt"), subtitles.as_bytes())?;
            safety::json_new(
                &p.join("transcript.timeline.json"),
                &json!({"transcript_id":transcript.artifact.id,"timestamps":"sound window boundaries","markers":timeline}),
            )?;
            names.extend_from_slice(crate::inventory::ANNOTATED);
        }
    }
    commit(
        root,
        p,
        m,
        Stage::Classification,
        fp,
        parent,
        duration,
        &names,
        json!({"review_required":true,"primary_category":primary_category,"semantic_status":semantic.status,"vision_id":vision.as_ref().map(|v| &v.artifact.id),"sf_status":sf_status,"tags":tags.iter().map(|t| &t.label).collect::<Vec<_>>()}),
        cancel,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srt_checks() {
        assert_eq!(
            validate_srt("hi", "1\n00:00:00,000 --> 00:00:01,000\nhi\n", 2.).unwrap(),
            1
        );
        assert!(validate_srt("hi", "1\n00:00:02,000 --> 00:00:01,000\nhi", 2.).is_err());
        assert_eq!(validate_srt("", "", 2.).unwrap(), 0);
        assert!(validate_srt("hi", "", 2.).is_err());
    }
}
/// Benchmark one prefix with the current model/settings. It cannot become a transcript artifact.
pub fn benchmark(
    c: &Config,
    root: &Path,
    m: &Media,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32, &str),
) -> Result<PathBuf> {
    ensure!(
        (1..=600).contains(&c.benchmark_seconds),
        "Benchmark length must be 1–600 seconds"
    );
    crate::whisper_worker::release()?;
    let audio = latest(root, m, Stage::Audio, None, None, cancel)?
        .context("Benchmark requires a validated WAV")?;
    let seconds = audio.artifact.duration.min(c.benchmark_seconds as f64);
    safety::free(root, c.min_free_gib, 0)?;
    let directory = safety::new_media_run(root, "benchmarks", m)?;
    let mut profiles = vec![("current", c.clone())];
    if !c.benchmark_profile.is_empty() {
        let path = Path::new(&c.benchmark_profile);
        ensure!(
            path.is_absolute(),
            "Benchmark profile path must be absolute"
        );
        let mut alternate = c.clone();
        let content = fs::read_to_string(path)?;
        let settings: toml::Table = toml::from_str(&content)?;
        ensure!(
            settings
                .get("model")
                .and_then(toml::Value::as_str)
                .is_some(),
            "Alternate Whisper profile requires an explicit model path"
        );
        alternate.whisper_settings = toml::from_str(&content)
            .context("Benchmark profile must be a TOML file with Whisper settings")?;
        profiles.push(("alternate", alternate));
    }
    let count = profiles.len();
    let mut reports = Vec::new();
    for (index, (name, config)) in profiles.into_iter().enumerate() {
        let folder = if count == 1 {
            directory.clone()
        } else {
            safety::dir(&directory, Path::new(name))?
        };
        let report = benchmark_profile(
            &config,
            root,
            &folder,
            &audio,
            seconds,
            cancel,
            |n, label| {
                progress((index as f32 + n) / count as f32, label);
            },
        )?;
        reports.push(report);
    }
    safety::json_new(
        &directory.join("comparison.json"),
        &json!({"media":m,"audio_id":audio.artifact.id,"audio_seconds":seconds,"profiles":reports}),
    )?;
    Ok(directory)
}

fn benchmark_profile(
    c: &Config,
    root: &Path,
    p: &Path,
    audio: &Saved,
    seconds: f64,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Value> {
    let (mut a, fp, version) = whisper_profile(c, cancel)?;
    let ms = (seconds * 1000.).ceil() as u64;
    let base = string(&p.join("sample"))?;
    let wav = string(&audio.path.join("audio.wav"))?;
    a.extend(args(&[
        "--file",
        &wav,
        "--duration",
        &ms.to_string(),
        "--output-txt",
        "--output-srt",
        "--output-file",
        &base,
        "--print-progress",
    ]));
    for n in ["sample.txt", "sample.srt"] {
        ensure!(
            matches!(fs::symlink_metadata(p.join(n)),Err(ref e) if e.kind()==std::io::ErrorKind::NotFound),
            "Benchmark output collision"
        );
    }
    progress(0.05, "Benchmarking selected prefix");
    let started = std::time::Instant::now();
    let output = MediaSandbox {
        outputs: &[&p.join("sample.txt"), &p.join("sample.srt")],
        ..Default::default()
    }
    .run_guarded(
        &c.whisper,
        &a,
        cancel,
        Duration::from_secs(7200),
        |line| {
            if let Some(n) = line
                .split("progress =")
                .nth(1)
                .and_then(|s| s.trim().trim_end_matches('%').trim().parse::<f32>().ok())
            {
                progress((n / 100.).clamp(0.05, 0.99), "Benchmarking");
            }
        },
        || safety::free(root, c.min_free_gib, 0).map(|_| ()),
    )?;
    let elapsed = started.elapsed().as_secs_f64();
    safety::write_new(&p.join("whisper.log"), output.stderr.as_bytes())?;
    let l = output.stderr.to_lowercase();
    ensure!(
        !l.contains("failed to")
            && !l.contains("error:")
            && (l.contains("whisper_print_timings")
                || output.stdout.contains("whisper_print_timings")),
        "Benchmark inference did not complete cleanly"
    );
    if c.whisper_settings.gpu {
        ensure!(gpu_confirmed(&l), "Benchmark Metal backend not confirmed");
    }
    for n in ["sample.txt", "sample.srt"] {
        let meta = fs::symlink_metadata(p.join(n))?;
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "Unsafe benchmark output"
        );
    }
    let txt = fs::read_to_string(p.join("sample.txt"))?;
    let srt = fs::read_to_string(p.join("sample.srt"))?;
    let cues = validate_srt(&txt, &srt, seconds)?;
    validate_saved(root, audio, cancel)?;
    ensure!(
        whisper_profile(c, cancel)?.1 == fp,
        "Model or settings changed during benchmark"
    );
    let hashes = vec![
        (
            "sample.txt",
            safety::hash_file(&p.join("sample.txt"), cancel)?,
        ),
        (
            "sample.srt",
            safety::hash_file(&p.join("sample.srt"), cancel)?,
        ),
        (
            "whisper.log",
            safety::hash_file(&p.join("whisper.log"), cancel)?,
        ),
    ];
    let report = json!({
        "audio_id":audio.artifact.id,"profile":fp,"version":version,"settings":c.whisper_settings,
        "audio_seconds":seconds,"wall_seconds_including_model_load":elapsed,"real_time_factor":elapsed/seconds,
        "cue_count":cues,"empty_requires_review":cues==0,"files":hashes,"not_full_transcript":true
    });
    safety::json_new(&p.join("benchmark.json"), &report)?;
    progress(1., "Benchmark validated");
    Ok(report)
}
#[cfg(test)]
mod edge_tests {
    use super::*;
    #[test]
    fn inconsistent_text() {
        assert!(validate_srt("wrong", "1\n00:00:00,000 --> 00:00:01,000\nright\n", 2.).is_err());
        assert!(validate_srt("", "", f64::NAN).is_err());
        assert!(validate_srt(
            "one two",
            "1\n00:00:00,000 --> 00:00:01,000\none\n\n2\n00:00:01,000 --> 00:00:02,000\ntwo\n",
            2.
        )
        .is_ok());
    }
}
