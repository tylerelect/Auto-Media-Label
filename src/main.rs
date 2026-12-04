//! Application state, desktop UI, diagnostics, and worker orchestration. Blocking network and media operations belong on workers; stage results are committed independently.

mod classification;
mod config;
mod examples;
mod index;
#[cfg(test)]
mod integration_tests;
mod inventory;
mod journal;
mod library;
mod ocr;
mod photoprism;
mod pipeline;
mod process;
mod queue;
mod reuse_preview;
mod review;
mod ribbon;
mod safety;
mod sound;
mod stage_plan;
mod stream;
mod subtitles;
mod thermal;
mod vision;
mod vlm;
mod wav;
mod webdav;
mod whisper_worker;
use anyhow::{ensure, Context, Result};
use config::Config;
use eframe::egui;
use pipeline::Stage;
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use webdav::{Dav, Media};
#[derive(Clone)]
struct Check {
    label: String,
    ok: bool,
    detail: String,
}
#[derive(Clone)]
struct Row {
    media: Media,
    compatible: [bool; 5],
    date: Option<library::Date>,
    audio: bool,
    transcript: bool,
    tags: bool,
    category: Option<String>,
    vision_frames: Option<u64>,
    ocr_samples: Option<(u64, u64)>,
    legacy_ocr_samples: Option<u64>,
    tag_names: Vec<String>,
    review: bool,
    approval: Option<bool>,
    duration: Option<f64>,
    no_audio: bool,
}
impl Row {
    // A legacy OCR export remains searchable, but does not satisfy the new
    // independent OCR stage. A verified silent video has no WAV/speech work.
    fn saved_stages(&self) -> [bool; 5] {
        [
            self.compatible[0] || self.no_audio,
            self.compatible[1] || self.no_audio,
            self.compatible[2],
            self.compatible[3] && self.ocr_samples.is_some_and(|(ok, total)| ok == total),
            self.compatible[4],
        ]
    }
    fn processing(&self) -> library::Processing {
        let saved = self.saved_stages();
        if saved.iter().all(|x| *x) {
            library::Processing::Complete
        } else if saved.iter().any(|x| *x)
            || self.audio
            || self.transcript
            || self.tags
            || self.vision_frames.is_some()
            || self.ocr_samples.is_some()
            || self.legacy_ocr_samples.is_some()
        {
            library::Processing::Partial
        } else {
            library::Processing::Unprocessed
        }
    }
}
struct FileProgress {
    path: String,
    status: String,
    elapsed: u64,
    fraction: Option<f32>,
    detail: String,
}

enum Msg {
    Check(Check),
    Library(Vec<Row>),
    MediaRow(Box<Row>),
    ReviewLoaded(Box<(Media, review::ClassificationReview)>),
    ReviewStatus(String),
    Evidence(Vec<index::Evidence>, usize),
    EvidenceError(String),
    SyncPreview(Box<serde_json::Value>),
    Status(String),
    Progress(String, f32),
    ScanCount(usize),
    BatchStarted(Vec<String>),
    BatchProgress {
        index: usize,
        label: String,
        phase: String,
        elapsed: u64,
        overall: f32,
        stage: f32,
    },
    FileOutcome {
        index: usize,
        status: String,
        detail: String,
    },
    BatchFinished(String),
    Done(bool),
}
enum ReviewAction {
    Load,
    Approve {
        id: String,
        category: String,
        labels: String,
        note: String,
    },
    Reject {
        id: String,
        note: String,
    },
    ExportMusic {
        id: String,
    },
}

const RUNNABLE_STAGES: [(Stage, &str); 5] = [
    (Stage::Audio, "Extract WAV"),
    (Stage::Transcript, "Transcribe"),
    (Stage::Vision, "Analyze selected frames"),
    (Stage::Ocr, "Text from Video"),
    (Stage::Classification, "Classify"),
];

fn selected_stages(selected: [bool; 5]) -> Vec<Stage> {
    RUNNABLE_STAGES
        .into_iter()
        .zip(selected)
        .filter_map(|((stage, _), checked)| checked.then_some(stage))
        .collect()
}

#[derive(Clone, Copy)]
enum Job {
    Diagnose,
    Load,
    Scan,
    RefreshScan,
    Stages([bool; 5]),
    Benchmark,
    VisionBenchmark,
    SyncPreview,
    RecoverScan,
    Resume,
}
fn status(tx: &mpsc::Sender<Msg>, s: impl Into<String>) {
    let _ = tx.send(Msg::Status(s.into()));
}
fn check(tx: &mpsc::Sender<Msg>, label: &str, result: Result<String>) -> bool {
    let (ok, detail) = match result {
        Ok(s) => (true, s),
        Err(e) => (false, format!("{e:#}")),
    };
    let _ = tx.send(Msg::Check(Check {
        label: label.into(),
        ok,
        detail,
    }));
    ok
}
fn root(c: &Config) -> Result<PathBuf> {
    ensure!(
        !c.direct_stream || c.mounted_source.is_empty(),
        "Direct stream and mounted source cannot both be selected"
    );
    let root = safety::existing_root(&c.root())?;
    if c.output_require_smb {
        safety::require_smb(&root)?;
    }
    if !c.mounted_source.is_empty() {
        let s = Path::new(&c.mounted_source).canonicalize()?;
        ensure!(
            !root.starts_with(&s) && !s.starts_with(&root),
            "Source/output paths overlap"
        );
    }
    Ok(root)
}
fn whisper_preset(c: &mut Config, name: &str, save: bool) -> Result<()> {
    ensure!(
        (1..=64).contains(&name.len())
            && name.bytes().any(|b| b.is_ascii_alphanumeric())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" -_".contains(&b)),
        "Enter a preset name with 1–64 letters, digits, spaces, hyphens, or underscores"
    );
    let root = root(c)?;
    let directory = Path::new("whisper-presets");
    let file = format!("{name}.toml");
    const MAX_BYTES: usize = 256 * 1024;
    if save {
        c.whisper_settings.args()?;
        let profile = toml::to_string_pretty(&c.whisper_settings)?;
        ensure!(profile.len() <= MAX_BYTES, "Whisper preset exceeds 256 KiB");
        safety::free(&root, c.min_free_gib, profile.len() as u64)?;
        let path = safety::dir(&root, directory)?.join(file);
        safety::write_new(&path, profile.as_bytes())
            .context("Save preset. Use a new name if it already exists")?;
    } else {
        let path = root.join(directory).join(file);
        let mut profile = String::new();
        safety::open_artifact(&path)
            .context("Open preset")?
            .take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut profile)?;
        ensure!(profile.len() <= MAX_BYTES, "Whisper preset exceeds 256 KiB");
        let settings: config::Whisper = toml::from_str(&profile).context("Read preset settings")?;
        settings.args()?;
        c.whisper_settings = settings;
    }
    Ok(())
}

fn rows(
    c: &Config,
    root: &Path,
    media: &[Media],
    cancel: &AtomicBool,
    tx: &mpsc::Sender<Msg>,
) -> Result<Vec<Row>> {
    let mut result = Vec::with_capacity(media.len());
    let profiles = reuse_preview::Profiles::default();
    for (i, m) in media.iter().enumerate() {
        safety::check_cancel(cancel)?;
        if i % 16 == 0 {
            let _ = tx.send(Msg::Progress(
                format!("Checking saved results · {}/{}", i, media.len()),
                i as f32 / media.len().max(1) as f32,
            ));
        }
        result.push(media_row(c, root, m, &profiles, cancel)?);
    }
    Ok(result)
}
fn media_row(
    c: &Config,
    root: &Path,
    m: &Media,
    profiles: &reuse_preview::Profiles,
    cancel: &AtomicBool,
) -> Result<Row> {
    let audio = pipeline::latest(root, m, Stage::Audio, None, None, cancel)?;
    let last = audio.as_ref().map(|a| a.artifact.id.as_str());
    let tr = if let Some(id) = last {
        pipeline::latest(root, m, Stage::Transcript, Some(id), None, cancel)?
    } else {
        None
    };
    let latest_vision = pipeline::latest(root, m, Stage::Vision, None, None, cancel)?;
    let ocr = pipeline::latest(root, m, Stage::Ocr, None, None, cancel)?;
    let legacy = if ocr.is_none() {
        crate::ocr::latest_legacy(root, m, cancel)?
    } else {
        None
    };
    let parent = tr
        .as_ref()
        .map(|x| x.artifact.id.as_str())
        .or(last)
        .or_else(|| latest_vision.as_ref().map(|v| v.artifact.id.as_str()));
    let mut classification = None;
    for x in pipeline::artifacts(root, m, Stage::Classification)?
        .into_iter()
        .rev()
    {
        safety::check_cancel(cancel)?;
        if parent.is_some()
            && Some(x.artifact.parent.as_str()) == parent
            && x.artifact.detail["vision_id"].as_str()
                == latest_vision.as_ref().map(|v| v.artifact.id.as_str())
            && pipeline::validate_saved(root, &x, cancel).is_ok()
        {
            classification = Some(x);
            break;
        }
    }
    safety::check_cancel(cancel)?;
    let classification = classification.as_ref();
    let tr = tr.as_ref();
    let latest_vision = latest_vision.as_ref();
    let decision = classification.and_then(|item| {
        review::history(root, m)
            .ok()?
            .into_iter()
            .find(|r| r.revision == m.revision && r.classification_id == item.artifact.id)
    });
    let approved = decision.as_ref().filter(|r| r.approved);
    let mut compatible = [false; 5];
    let stages = RUNNABLE_STAGES.map(|(stage, _)| stage);
    if let Ok(preview) = reuse_preview::evaluate_status(c, root, m, &stages, profiles, cancel) {
        for (stage, _, decision) in preview.stages {
            if matches!(decision, reuse_preview::Decision::Reuse(_)) {
                if let Some(index) = stages.iter().position(|s| *s == stage) {
                    compatible[index] = true;
                }
            }
        }
    }
    safety::check_cancel(cancel)?;
    Ok(Row {
        media: m.clone(),
        compatible,
        date: library::filename_date(&m.relative),
        audio: audio.is_some(),
        transcript: tr.is_some(),
        tags: classification.is_some(),
        legacy_ocr_samples: legacy
            .as_ref()
            .and_then(|s| s.artifact.detail["ocr_frames_examined"].as_u64()),
        ocr_samples: ocr.as_ref().and_then(|s| {
            let expected = s.artifact.detail["profile"]["expected_samples"].as_u64()?;
            let missing = s.artifact.detail["missing_samples"].as_u64()?;
            Some((expected.checked_sub(missing)?, expected))
        }),
        vision_frames: latest_vision
            .and_then(|run| run.artifact.detail["frames_examined"].as_u64()),
        category: approved.and_then(|r| r.category.clone()).or_else(|| {
            classification.map(|x| {
                x.artifact.detail["primary_category"]
                    .as_str()
                    .unwrap_or("Unknown")
                    .into()
            })
        }),
        tag_names: approved.map(|r| r.labels.clone()).unwrap_or_else(|| {
            classification
                .and_then(|x| x.artifact.detail["tags"].as_array())
                .into_iter()
                .flatten()
                .filter_map(|t| t.as_str().map(str::to_owned))
                .collect()
        }),
        approval: decision.map(|r| r.approved),
        duration: audio
            .as_ref()
            .or(latest_vision)
            .or(ocr.as_ref())
            .or(legacy.as_ref())
            .map(|item| item.artifact.duration),
        review: tr.is_some_and(|x| x.artifact.detail["empty_requires_review"] == true),
        no_audio: audio.is_none()
            && m.reliable
            && journal::known_no_audio(root, m).unwrap_or(false),
    })
}
fn diagnose(c: &Config, tx: &mpsc::Sender<Msg>, cancel: &AtomicBool) -> bool {
    let mut ok = check(
        tx,
        "Platform",
        if cfg!(target_os = "macos") {
            Ok(format!("macOS {}", std::env::consts::ARCH))
        } else {
            Err(anyhow::anyhow!(
                "macOS required for production; this platform is development only"
            ))
        },
    );
    let a = check(
        tx,
        "FFmpeg",
        process::MediaSandbox::default()
            .short(&c.ffmpeg, &["-version"], cancel)
            .map(|x| {
                x.stdout
                    .lines()
                    .next()
                    .unwrap_or("Version unavailable")
                    .to_owned()
            }),
    );
    ok &= a;
    let b = check(
        tx,
        "FFprobe",
        process::MediaSandbox::default()
            .short(&c.ffprobe, &["-version"], cancel)
            .map(|x| {
                x.stdout
                    .lines()
                    .next()
                    .unwrap_or("Version unavailable")
                    .to_owned()
            }),
    );
    ok &= b;
    ok &= check(
        tx,
        "Output and free space",
        (move || {
            let r = root(c)?;
            let _lock = safety::lock_root(&r)?;
            let free = safety::free(&r, c.min_free_gib, 0)?;
            let d = safety::new_run(&r, "diagnostics", "write-probes")?;
            let p = d.join("probe.txt");
            safety::write_new(&p, b"write/read probe")?;
            ensure!(
                fs::read(&p)? == b"write/read probe",
                "Output readback mismatch"
            );
            Ok(format!(
                "{} bytes free; retained probe {}",
                free,
                p.display()
            ))
        })(),
    );
    ok &= check(
        tx,
        "WebDAV",
        Dav::connect(c, cancel)
            .and_then(|d| d.probe())
            .map(|_| "Authenticated read-only PROPFIND verified".into()),
    );
    ok &= check(
        tx,
        "FFmpeg / FFprobe fixture",
        pipeline::validate_wav(c, Path::new(&c.fixture), Some(2.), cancel)
            .map(|d| format!("{d:.2}s PCM WAV fully decoded")),
    );
    check(
        tx,
        "Apple Vision OCR",
        process::MediaSandbox::default()
            .short(&c.native_helper, &["ocr-profile"], cancel)
            .and_then(|o| {
                let v: serde_json::Value = serde_json::from_str(&o.stdout)?;
                let revision = v["revision"]
                    .as_u64()
                    .filter(|n| *n > 0)
                    .context("Invalid Vision OCR revision")?;
                ensure!(
                    v["raw_frame_protocol"].as_u64() == Some(2),
                    "Rebuild the native helper for streaming OCR protocol 2"
                );
                Ok(format!("Accurate recognition · revision {revision}"))
            }),
    );
    if c.whisper_settings.gpu {
        ok &= check(
            tx,
            "Metal",
            process::MediaSandbox::default()
                .short(&c.native_helper, &["metal"], cancel)
                .map(|o| o.stdout),
        );
    }
    let _ = tx.send(Msg::Progress(
        "Checking Whisper model files and CLI help".into(),
        0.75,
    ));
    ok &= check(
        tx,
        "Whisper configuration",
        pipeline::whisper_preflight(c, cancel),
    );
    if c.sound {
        let _ = tx.send(Msg::Progress("Checking Apple SoundAnalysis".into(), 0.9));
        ok &= check(
            tx,
            "Apple SoundAnalysis",
            c.sound_settings
                .validate()
                .and_then(|_| {
                    process::MediaSandbox::default().short(&c.native_helper, &["sound"], cancel)
                })
                .and_then(|o| {
                    let a = process::MediaSandbox::default().short(
                        &c.native_helper,
                        &["analyze", &c.fixture],
                        cancel,
                    )?;
                    ensure!(
                        a.stdout.lines().any(|x| x == "{\"completed\":true}"),
                        "Classifier smoke test did not complete"
                    );
                    Ok(o.stdout)
                }),
        );
    }
    if !c.ollama_model.is_empty() {
        ok &= check(
            tx,
            "Local Ollama model",
            pipeline::ollama_digest(c)
                .and_then(|_| classification::diagnose(&c.ollama_model, cancel)),
        );
    }
    if c.vision_model.configured() {
        check(
            tx,
            "Optional local vision model",
            vlm::diagnose(&c.vision_model, cancel),
        );
    }
    if !c.api_base.is_empty() {
        ok &= check(
            tx,
            "PhotoPrism read-only API",
            photoprism::diagnose(c, cancel),
        );
    }
    ok
}
fn report_vision_fallback(tx: &mpsc::Sender<Msg>, media: &Media, saved: &pipeline::Saved) {
    match saved.artifact.detail["local_model_status"].as_str() {
        Some("failed") => status(
            tx,
            format!(
                "{} · Apple Vision only · Local model failed. See {}",
                media.relative,
                saved.path.join("vision.json").display()
            ),
        ),
        Some("deferred") => status(
            tx,
            format!(
                "{} · Apple Vision only · Local model deferred due to memory pressure",
                media.relative
            ),
        ),
        _ => (),
    }
}

fn update_batch_progress(positions: &Mutex<(Vec<f32>, f32)>, index: usize, progress: f32) -> f32 {
    let mut state = positions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let progress = progress.max(state.0[index]);
    state.1 += progress - state.0[index];
    state.0[index] = progress;
    (state.1 / state.0.len() as f32).clamp(0., 1.)
}

fn retry_transient<T>(cancel: &AtomicBool, mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    for delay_ms in [250, 750] {
        safety::check_cancel(cancel)?;
        match attempt() {
            Err(error)
                if error.chain().any(|cause| {
                    cause.downcast_ref::<reqwest::Error>().is_some_and(|error| {
                        error.is_connect()
                            || error.is_timeout()
                            || error.status().is_some_and(|status| {
                                status.is_server_error() || status.as_u16() == 429
                            })
                    })
                }) =>
            {
                for _ in 0..delay_ms / 50 {
                    safety::check_cancel(cancel)?;
                    thread::sleep(Duration::from_millis(50));
                }
            }
            result => return result,
        }
    }
    safety::check_cancel(cancel)?;
    attempt()
}

struct WorkerControl {
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
}

fn worker(
    c: Config,
    job: Job,
    selected: HashSet<String>,
    force: bool,
    available: [bool; 4],
    tx: mpsc::Sender<Msg>,
    control: WorkerControl,
) {
    let WorkerControl { cancel, pause } = control;
    let res = (|| -> Result<()> {
        if matches!(job, Job::Diagnose) {
            ensure!(
                diagnose(&c, &tx, &cancel),
                "One or more readiness checks failed"
            );
            return Ok(());
        }
        let root = root(&c)?;
        let pinned_root = safety::pinned_directory(&root)?;
        let _lock = safety::lock_root(&root)?;
        safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
        let source_id = safety::hash_bytes(&serde_json::to_vec(&(&c.source, &c.username))?);
        let old = if matches!(job, Job::RecoverScan) {
            status(
                &tx,
                "Recovery scan: intentionally ignoring prior snapshot; all old data retained",
            );
            vec![]
        } else {
            index::load_scan(&root, &source_id)?
        };
        status(
            &tx,
            format!("Retained job history: {:?}", journal::report(&root)?),
        );
        if matches!(job, Job::Load) {
            let _ = tx.send(Msg::Library(rows(&c, &root, &old, &cancel, &tx)?));
            return Ok(());
        }
        let _ = tx.send(Msg::Progress("Connecting to WebDAV".into(), 0.));
        let dav = Dav::connect(&c, &cancel)?;
        dav.probe()?;
        let media = if matches!(job, Job::Scan | Job::RefreshScan | Job::RecoverScan) {
            let _ = tx.send(Msg::ScanCount(0));
            let mut last_count = 0;
            let fresh = dav.scan(&cancel, |n| {
                if n != last_count {
                    let _ = tx.send(Msg::ScanCount(n));
                    last_count = n;
                }
            })?;
            let _ = tx.send(Msg::Progress(
                format!("Indexing {} videos", fresh.len()),
                0.,
            ));
            let (n, m, u, r) = index::changes(&old, &fresh)?;
            safety::check_cancel(&cancel)?;
            safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
            index::save_scan(&root, &source_id, &fresh)?;
            status(
                &tx,
                if matches!(job, Job::RecoverScan) {
                    format!("Recovery scan: {} current files; prior comparison intentionally skipped; all old snapshots retained",fresh.len())
                } else {
                    format!("Scan: {n} new, {m} changed/unverified, {u} unchanged, {r} externally removed (outputs retained)")
                },
            );
            let _ = tx.send(Msg::Library(rows(&c, &root, &fresh, &cancel, &tx)?));
            fresh
        } else {
            old
        };
        if matches!(job, Job::SyncPreview) {
            ensure!(
                selected.len() == 1,
                "Select one media record for API preview"
            );
            let m = media
                .iter()
                .find(|m| selected.contains(&m.key))
                .context("Media selection missing")?;
            let p = photoprism::preview(&c, &root, &dav, m, &cancel, |n| {
                let _ = tx.send(Msg::Progress(
                    format!("{} · Verifying remote identity", m.relative),
                    n,
                ));
            })?;
            let preview = safety::read_json(&p)?;
            let _ = tx.send(Msg::SyncPreview(Box::new(preview)));
            status(&tx, format!("Read-only API preview saved: {}", p.display()));
            return Ok(());
        }
        if matches!(job, Job::VisionBenchmark) {
            ensure!(selected.len() == 1, "Select one analyzed video");
            let m = media
                .iter()
                .find(|m| selected.contains(&m.key))
                .context("Selection is stale; rescan and select again")?;
            let path = vision::benchmark(&c, &root, m, &cancel, |n, label| {
                let _ = tx.send(Msg::Progress(label.into(), n));
            })?;
            status(&tx, format!("Vision benchmark saved: {}", path.display()));
            return Ok(());
        }
        if matches!(job, Job::Benchmark) {
            ensure!(
                available[1] && selected.len() == 1,
                "Benchmark requires verified Whisper and exactly one selected recording"
            );
            let m = media
                .iter()
                .find(|m| selected.contains(&m.key))
                .context("Benchmark selection no longer present")?;
            dav.verify(m)?;
            let p = pipeline::benchmark(&c, &root, m, &cancel, |n, desc| {
                let _ = tx.send(Msg::Progress(format!("{} · {desc}", m.relative), n));
            })?;
            status(&tx, format!("Benchmark saved: {}", p.display()));
            return Ok(());
        }
        let resumed = if matches!(job, Job::Resume) {
            Some(queue::Batch::resume(&root, &c, &media)?)
        } else {
            None
        };
        let stages = match job {
            Job::Scan => stage_plan::automatic(&c),
            Job::Stages(selected) => selected_stages(selected),
            Job::Resume => resumed.as_ref().unwrap().stages().to_vec(),
            _ => vec![],
        };
        ensure!(
            resumed.is_some()
                || selected
                    .iter()
                    .all(|key| media.iter().any(|m| &m.key == key)),
            "Selection is stale; rescan and select again"
        );
        let stages = if resumed.is_some() {
            stages
        } else {
            stage_plan::resolve(stages, c.include_required_wav, c.sound)
        };
        let stage_count = stages.len();
        let audio_planned = stages.contains(&Stage::Audio);
        let stages = stages
            .into_iter()
            .filter(|s| {
                let n = match s {
                    Stage::Audio => 0,
                    Stage::Transcript => 1,
                    Stage::Classification => 2,
                    Stage::Vision => 0,
                    Stage::Ocr => 3,
                };
                let dependency_ready =
                    !audio_planned || available[0] || !matches!(s, Stage::Transcript);
                if !available[n] || !dependency_ready {
                    status(
                        &tx,
                        format!("{} blocked: diagnostics not passed", s.folder()),
                    );
                }
                available[n] && dependency_ready
            })
            .collect::<Vec<_>>();
        ensure!(
            !matches!(job, Job::Stages(_) | Job::Resume) || stages.len() == stage_count,
            "Run diagnostics successfully for every requested stage"
        );
        if stages.is_empty() {
            return Ok(());
        }
        safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
        let queue = match resumed {
            Some(batch) => batch,
            None => {
                let batch: Vec<_> = media
                    .iter()
                    .filter(|m| selected.is_empty() || selected.contains(&m.key))
                    .collect();
                if batch.is_empty() {
                    return Ok(());
                }
                queue::Batch::schedule(&root, &c, force, &stages, &batch)?
            }
        };
        let force = queue.force();
        let total = queue.items().len();
        let _ = tx.send(Msg::BatchStarted(
            queue
                .items()
                .iter()
                .map(|video| video.relative.clone())
                .collect(),
        ));
        let batch_start = Instant::now();
        ensure!(
            (1..=4).contains(&c.audio_workers),
            "Audio workers must be 1–4"
        );
        let positions = Mutex::new((vec![0.; total], 0.));
        let finished = AtomicUsize::new(0);
        let process_video = |i: usize,
                             m: &Media,
                             mut prepared: Option<(pipeline::Saved, journal::Attempt)>|
         -> Result<bool> {
            let video_start = Instant::now();
            let mut retry_required = false;
            safety::check_cancel(&cancel)?;
            safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
            let can_continue_without_audio = stages.contains(&Stage::Ocr)
                || stages.contains(&Stage::Vision)
                || (stages.contains(&Stage::Classification)
                    && pipeline::latest(&root, m, Stage::Vision, None, None, &cancel)?.is_some());
            let mut no_audio_for_file = false;
            let (mut failed_audio, mut failed_speech, mut failed_vision) = (false, false, false);
            if (stages.contains(&Stage::Audio) || stages.contains(&Stage::Transcript))
                && !force
                && m.reliable
                && c.mounted_source.is_empty()
                && journal::known_no_audio(&root, m)?
                && pipeline::latest(&root, m, Stage::Audio, None, None, &cancel)?.is_none()
            {
                status(
                    &tx,
                    format!(
                        "{} · no audio stream previously verified; force to recheck",
                        m.relative
                    ),
                );
                if !can_continue_without_audio {
                    safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
                    queue.finish(m)?;
                    return Ok(false);
                }
                no_audio_for_file = true;
            }
            for (phase, s) in stages.iter().enumerate() {
                safety::check_cancel(&cancel)?;
                safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
                if no_audio_for_file && matches!(s, Stage::Audio | Stage::Transcript) {
                    continue;
                }
                if (matches!(s, Stage::Transcript) && failed_audio)
                    || (matches!(s, Stage::Classification)
                        && (failed_audio || failed_speech || failed_vision))
                {
                    status(
                        &tx,
                        format!(
                            "{} · {} · blocked by failed requested prerequisite",
                            m.relative,
                            s.folder()
                        ),
                    );
                    retry_required = true;
                    continue;
                }
                let (saved, attempt) = match prepared.take() {
                    Some((saved, attempt)) => (Some(saved), attempt),
                    None => (None, journal::Attempt::begin(&root, m, s.folder(), force)?),
                };
                let progress = |n: f32, desc: &str| {
                    let within_file = (phase as f32 + n.clamp(0., 1.)) / stages.len() as f32;
                    let overall = update_batch_progress(&positions, i, within_file);
                    let completed = finished.load(Ordering::Relaxed);
                    let eta = if completed == 0 {
                        String::new()
                    } else {
                        let rate = batch_start.elapsed().as_secs_f64() / completed as f64;
                        let seconds = (rate * total.saturating_sub(completed) as f64).ceil() as u64;
                        format!(" · ~{seconds} s left")
                    };
                    let elapsed = video_start.elapsed().as_secs();
                    let _ = tx.send(Msg::BatchProgress {
                        index: i,
                        phase: desc.into(),
                        elapsed,
                        label: format!(
                            "Video {} of {} · {} · {desc} · {elapsed} s elapsed{eta}",
                            i + 1,
                            total,
                            m.relative
                        ),
                        overall,
                        stage: n.clamp(0., 1.),
                    });
                };
                progress(0., s.folder());
                let result = if let Some(saved) = saved {
                    retry_transient(&cancel, || dav.verify(m)).map(|_| saved)
                } else {
                    retry_transient(&cancel, || {
                        dav.verify(m).and_then(|_| match s {
                            Stage::Audio => {
                                pipeline::audio(&c, &root, &dav, m, force, &cancel, progress)
                            }
                            Stage::Transcript => {
                                pipeline::transcript(&c, &root, m, force, &cancel, progress)
                            }
                            Stage::Vision => {
                                let saved =
                                    vision::analyze(&c, &root, &dav, m, &cancel, force, progress)?;
                                report_vision_fallback(&tx, m, &saved);
                                Ok(saved)
                            }
                            Stage::Ocr => {
                                ocr::analyze(&c, &root, &dav, m, &cancel, force, progress)
                            }
                            Stage::Classification => {
                                pipeline::classify(&c, &root, m, force, &cancel, progress)
                            }
                        })
                    })
                };
                let (success, detail) = match result {
                    Ok(a) => (true, format!("Validated {}", a.path.display())),
                    Err(e) => (false, format!("{e:#}")),
                };
                let no_audio = !success && detail.contains("NO_AUDIO_STREAM");
                let state = if success {
                    "validated"
                } else if cancel.load(Ordering::Relaxed) {
                    "cancelled"
                } else if no_audio {
                    "no_audio"
                } else {
                    "failed"
                };
                safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
                attempt.finish(state, &detail)?;
                if !success {
                    let _ = tx.send(Msg::FileOutcome {
                        index: i,
                        status: if no_audio {
                            "No audio"
                        } else if state == "cancelled" {
                            "Cancelled"
                        } else {
                            "Failed"
                        }
                        .into(),
                        detail: detail.clone(),
                    });
                }
                let logdir = safety::dir(&root, Path::new("logs"))?;
                safety::json_new(
                    &logdir.join(format!("{}.json", safety::id())),
                    &serde_json::json!({"media":m,"stage":s.folder(),"success":success,"detail":detail}),
                )?;
                status(&tx, format!("{} · {} · {}", m.relative, s.folder(), detail));
                if !success {
                    if no_audio && can_continue_without_audio {
                        no_audio_for_file = true;
                        continue;
                    }
                    safety::check_cancel(&cancel)?;
                    if no_audio {
                        break;
                    }
                    retry_required = true;
                    match s {
                        Stage::Audio => failed_audio = true,
                        Stage::Transcript => failed_speech = true,
                        Stage::Vision => failed_vision = true,
                        _ => {}
                    }
                    // An unrelated failed stage must not prevent independent OCR or vision.
                    continue;
                }
                progress(1., "Validated");
            }
            safety::check_cancel(&cancel)?;
            safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
            if !retry_required {
                queue.finish(m)?;
            }
            // A failed UI refresh must not turn a committed stage into a failed job.
            match media_row(&c, &root, m, &reuse_preview::Profiles::default(), &cancel) {
                Ok(row) => {
                    let _ = tx.send(Msg::MediaRow(Box::new(row)));
                }
                Err(e) => status(
                    &tx,
                    format!("{} · saved-results refresh: {e:#}", m.relative),
                ),
            }
            Ok(retry_required)
        };
        let next = AtomicUsize::new(0);
        let errors = AtomicUsize::new(0);
        let workers = if stages == [Stage::Audio] {
            c.audio_workers
        } else {
            1
        };
        let run =
            |i: usize, media: &Media, prepared: Option<(pipeline::Saved, journal::Attempt)>| {
                match process_video(i, media, prepared) {
                    Ok(false) => {
                        let _ = tx.send(Msg::FileOutcome {
                            index: i,
                            status: "Completed".into(),
                            detail: String::new(),
                        });
                    }
                    Ok(true) => {
                        errors.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(error) => {
                        let cancelled = cancel.load(Ordering::Relaxed);
                        let _ = tx.send(Msg::FileOutcome {
                            index: i,
                            status: if cancelled { "Cancelled" } else { "Failed" }.into(),
                            detail: format!("{error:#}"),
                        });
                        if cancelled {
                            return;
                        }
                        errors.fetch_add(1, Ordering::Relaxed);
                        status(&tx, format!("{} · {error:#}", media.relative));
                    }
                }
                finished.fetch_add(1, Ordering::Relaxed);
                let fraction = update_batch_progress(&positions, i, 1.);
                let _ = tx.send(Msg::Progress(
                    format!("{} · Finished attempt", media.relative),
                    fraction,
                ));
            };
        if stages == [Stage::Transcript]
            && total > 1
            && pipeline::whisper_batch_supported(&c, &cancel)?
        {
            for (group, videos) in queue
                .items()
                .chunks(pipeline::WHISPER_BATCH_LIMIT)
                .enumerate()
            {
                if pause.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                    break;
                }
                safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
                let start = group * pipeline::WHISPER_BATCH_LIMIT;
                let started = Instant::now();
                let verified: Vec<_> = videos
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| retry_transient(&cancel, || dav.verify(m)).is_ok())
                    .collect();
                let mut prepared = std::collections::BTreeMap::new();
                if verified.len() > 1 {
                    let attempts = verified
                        .iter()
                        .map(|&(_, video)| {
                            journal::Attempt::begin(&root, video, Stage::Transcript.folder(), force)
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let media: Vec<_> = verified.iter().map(|&(_, media)| media).collect();
                    let outcomes = pipeline::transcripts(
                        &c,
                        &root,
                        &media,
                        force,
                        &cancel,
                        |i, progress, phase| {
                            let index = start + verified[i].0;
                            let _ = tx.send(Msg::BatchProgress {
                                index,
                                phase: phase.into(),
                                elapsed: started.elapsed().as_secs(),
                                label: format!("{} · {phase}", media[i].relative),
                                overall: update_batch_progress(&positions, index, progress),
                                stage: progress,
                            });
                        },
                    );
                    safety::verify_root(&root, &pinned_root, c.output_require_smb)?;
                    match outcomes {
                        Ok(results) => {
                            for (((position, video), result), attempt) in
                                verified.into_iter().zip(results).zip(attempts)
                            {
                                match result {
                                    Ok(saved) => {
                                        prepared.insert(position, (saved, attempt));
                                    }
                                    Err(error) => {
                                        let detail = format!("{error:#}");
                                        attempt.finish("failed", &detail)?;
                                        status(&tx, format!("{} · Retrying separately after Whisper batch: {detail}", video.relative));
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            let cancelled = cancel.load(Ordering::Relaxed);
                            let detail = format!("{error:#}");
                            for attempt in attempts {
                                attempt.finish(
                                    if cancelled { "cancelled" } else { "failed" },
                                    &detail,
                                )?;
                            }
                            if cancelled {
                                return Err(error);
                            }
                            status(&tx, format!("Whisper batch failed: {detail}. Retrying videos separately with the same profile."));
                        }
                    }
                }
                for (index, media) in videos.iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if pause.load(Ordering::Relaxed) && !prepared.contains_key(&index) {
                        continue;
                    }
                    run(start + index, media, prepared.remove(&index));
                }
            }
        } else {
            thread::scope(|scope| {
                for _ in 0..workers.min(total) {
                    scope.spawn(|| {
                        while !pause.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            let Some(media) = queue.items().get(i) else {
                                break;
                            };
                            run(i, media, None);
                        }
                    });
                }
            });
        }
        safety::check_cancel(&cancel)?;
        let errors = errors.load(Ordering::Relaxed);
        if pause.load(Ordering::Relaxed) && finished.load(Ordering::Relaxed) < total {
            status(&tx, "Batch paused. Resume batch to continue.");
            return Ok(());
        }
        if total > 0 {
            let summary = if errors == 0 {
                format!("Batch finished · {total} videos checked")
            } else {
                format!("Batch finished · {errors} processing errors")
            };
            status(&tx, &summary);
            let _ = tx.send(Msg::BatchFinished(summary));
        }
        ensure!(
            errors == 0,
            "{errors} processing errors; see activity and immutable logs"
        );
        Ok(())
    })();
    if let Err(e) = &res {
        status(&tx, format!("FAILED: {e:#}"));
    }
    let _ = tx.send(Msg::Done(res.is_ok()));
}
struct App {
    config: Config,
    config_path: String,
    save_path: String,
    options_open: bool,
    examples_open: bool,
    example_stages: [bool; 5],
    example_include_wav: bool,
    example_force: bool,
    example_verification: examples::Verification,
    stage_page: usize,
    tab: usize,
    whisper_tab: usize,
    whisper_preset_name: String,
    whisper_preset_status: String,
    checks: Vec<Check>,
    rows: Vec<Row>,
    selected: HashSet<String>,
    logs: Vec<String>,
    rx: Option<mpsc::Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    progress: (String, f32),
    stage_progress: Option<f32>,
    scan_count: Option<usize>,
    batch_summary: Option<String>,
    file_progress: Vec<FileProgress>,
    activity_selection: Option<usize>,
    force: bool,
    ready: bool,
    last_scan: Instant,
    active_job: Job,
    stage_ready: [bool; 4],
    stages_selected: [bool; 5],
    search: library::Search,
    library_page: usize,
    processing_filter: library::Processing,
    review_media: Option<Media>,
    review_data: Option<review::ClassificationReview>,
    sync_preview: Option<Box<serde_json::Value>>,
    transcript_query: String,
    show_annotated: bool,
    review_labels: String,
    review_note: String,
    review_status: String,
    approved_category: String,
    category_filter: String,
    tag_filter: String,
    evidence_query: String,
    evidence_scope: index::Scope,
    evidence_key: Option<String>,
    evidence_anchor: Option<u64>,
    evidence_tracks: [bool; 3],
    evidence_page: usize,
    evidence_total: usize,
    evidence: Vec<index::Evidence>,
    evidence_status: String,
    evidence_loaded: bool,
}
impl App {
    fn new() -> Self {
        let resources = bundle_resources(std::env::current_exe().ok().as_deref());
        let p = std::env::args().nth(1).unwrap_or_else(|| {
            if resources.is_some() {
                if let Some(home) = std::env::var_os("HOME") {
                    return PathBuf::from(home)
                        .join("Library/Application Support/PhotoPrism Organizer/config.toml")
                        .to_string_lossy()
                        .into_owned();
                }
            }
            "config.toml".into()
        });
        let (mut config, log) = match fs::read_to_string(&p) {
            Ok(s) => match toml::from_str(&s) {
                Ok(c) => (c, format!("Loaded {p}")),
                Err(e) => (
                    Config::default(),
                    format!("Invalid config: {e}; correct settings before processing"),
                ),
            },
            Err(e) => (Config::default(), format!("Configuration not loaded: {e}")),
        };
        if let Some(resources) = resources {
            let defaults = Config::default();
            if config.native_helper == defaults.native_helper {
                config.native_helper = resources
                    .join(&defaults.native_helper)
                    .to_string_lossy()
                    .into_owned();
            }
            if config.fixture == defaults.fixture {
                config.fixture = resources
                    .join(&defaults.fixture)
                    .to_string_lossy()
                    .into_owned();
            }
        }
        let mut app = Self::empty(config, p, log);
        app.start(Job::Diagnose);
        app
    }

    fn empty(config: Config, p: String, log: String) -> Self {
        Self {
            config,
            config_path: p.clone(),
            save_path: Path::new(&p)
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(format!("config-{}.toml", safety::id()))
                .to_string_lossy()
                .into_owned(),
            options_open: false,
            examples_open: false,
            example_stages: [true, true, false, false, true],
            example_include_wav: false,
            example_force: false,
            example_verification: examples::Verification::default(),
            stage_page: 0,
            tab: 0,
            whisper_tab: 0,
            whisper_preset_name: String::new(),
            whisper_preset_status: String::new(),
            checks: vec![],
            rows: vec![],
            selected: HashSet::new(),
            logs: vec![log],
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            progress: (String::new(), 0.),
            stage_progress: None,
            scan_count: None,
            batch_summary: None,
            file_progress: Vec::new(),
            activity_selection: None,
            force: false,
            ready: false,
            last_scan: Instant::now(),
            active_job: Job::Diagnose,
            stage_ready: [false; 4],
            stages_selected: [true, true, false, false, true],
            search: library::Search::default(),
            library_page: 0,
            processing_filter: library::Processing::All,
            review_media: None,
            review_data: None,
            sync_preview: None,
            transcript_query: String::new(),
            show_annotated: false,
            review_labels: String::new(),
            review_note: String::new(),
            review_status: String::new(),
            approved_category: String::new(),
            category_filter: String::new(),
            tag_filter: String::new(),
            evidence_query: String::new(),
            evidence_scope: index::Scope::All,
            evidence_key: None,
            evidence_anchor: None,
            evidence_tracks: [true; 3],
            evidence_page: 0,
            evidence_total: 0,
            evidence: vec![],
            evidence_status: String::new(),
            evidence_loaded: false,
        }
    }
    fn start(&mut self, j: Job) {
        if self.rx.is_some() {
            return;
        }
        self.example_verification.reset();
        self.review_media = None;
        self.evidence_loaded = false;
        self.evidence.clear();
        self.evidence_total = 0;
        self.evidence_status.clear();
        self.progress = ("Starting job".into(), 0.);
        self.stage_progress = None;
        self.scan_count = None;
        self.batch_summary = None;
        if matches!(j, Job::Diagnose) {
            self.ready = false;
            self.stage_ready = [false; 4];
            self.checks.clear();
        }
        if matches!(j, Job::Scan | Job::RefreshScan | Job::RecoverScan) {
            self.last_scan = Instant::now();
        }
        if !matches!(j, Job::Diagnose | Job::Load) && !self.ready {
            self.logs
                .push("Run successful readiness checks before processing".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let c = self.config.clone();
        let selected = if matches!(j, Job::Scan | Job::RefreshScan | Job::RecoverScan) {
            HashSet::new()
        } else {
            self.selected.clone()
        };
        let force = self.force && !matches!(j, Job::Scan | Job::RefreshScan | Job::RecoverScan);
        self.active_job = j;
        let available = self.stage_ready;
        self.pause = Arc::new(AtomicBool::new(false));
        let pause = self.pause.clone();
        thread::spawn(move || {
            worker(
                c,
                j,
                selected,
                force,
                available,
                tx,
                WorkerControl { cancel, pause },
            )
        });
        self.rx = Some(rx);
    }
    fn poll(&mut self) {
        let mut done = None;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(Msg::Check(c)) => self.checks.push(c),
                    Ok(Msg::Library(r)) => {
                        self.selected
                            .retain(|key| r.iter().any(|row| &row.media.key == key));
                        self.rows = r;
                        self.library_page = 0;
                    }
                    Ok(Msg::MediaRow(updated)) => {
                        if let Some(row) = self
                            .rows
                            .iter_mut()
                            .find(|row| row.media.key == updated.media.key)
                        {
                            *row = *updated;
                        }
                    }
                    Ok(Msg::ReviewLoaded(loaded)) => {
                        let (media, review) = *loaded;
                        let current = review.history.iter().find(|r| {
                            r.revision == media.revision && r.classification_id == review.id
                        });
                        self.approved_category = current
                            .and_then(|r| r.category.clone())
                            .unwrap_or_else(|| review.category.clone());
                        self.review_labels = current.filter(|r| r.approved).map_or_else(
                            || {
                                review
                                    .tags
                                    .iter()
                                    .map(|tag| tag.label.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            },
                            |review| review.labels.join("\n"),
                        );
                        self.review_note = current.map_or_else(String::new, |r| r.note.clone());
                        self.review_media = Some(media);
                        self.review_data = Some(review);
                    }
                    Ok(Msg::ReviewStatus(message)) => self.review_status = message,
                    Ok(Msg::Evidence(evidence, total)) => {
                        self.evidence = evidence;
                        self.evidence_total = total;
                        self.evidence_loaded = true;
                        self.evidence_status.clear();
                    }
                    Ok(Msg::EvidenceError(message)) => {
                        self.evidence_status = message;
                        self.evidence_loaded = false;
                    }
                    Ok(Msg::SyncPreview(preview)) => self.sync_preview = Some(preview),
                    Ok(Msg::Status(s)) => {
                        self.logs.push(s);
                        if self.logs.len() > 2000 {
                            self.logs.drain(..1000);
                        }
                    }
                    Ok(Msg::Progress(s, n)) => {
                        self.progress = (s, n);
                        self.scan_count = None;
                        self.stage_progress = None;
                    }
                    Ok(Msg::ScanCount(n)) => self.scan_count = Some(n),
                    Ok(Msg::BatchStarted(paths)) => {
                        self.activity_selection = None;
                        self.file_progress = paths
                            .into_iter()
                            .map(|path| FileProgress {
                                path,
                                status: "Queued".into(),
                                elapsed: 0,
                                fraction: None,
                                detail: String::new(),
                            })
                            .collect();
                    }
                    Ok(Msg::BatchProgress {
                        index,
                        label,
                        phase,
                        elapsed,
                        overall,
                        stage,
                    }) => {
                        self.progress = (label, self.progress.1.max(overall));
                        self.scan_count = None;
                        self.stage_progress = Some(stage);
                        if let Some(file) = self.file_progress.get_mut(index) {
                            file.status = phase;
                            file.elapsed = elapsed;
                            file.fraction = Some(stage);
                            file.detail.clear();
                        }
                    }
                    Ok(Msg::FileOutcome {
                        index,
                        status,
                        detail,
                    }) => {
                        if let Some(file) = self.file_progress.get_mut(index) {
                            file.fraction = (status == "Completed").then_some(1.);
                            if status != "Completed" || file.status != "No audio" {
                                file.status = status;
                            }
                            if !detail.is_empty() {
                                file.detail = detail;
                            }
                        }
                    }
                    Ok(Msg::BatchFinished(summary)) => self.batch_summary = Some(summary),
                    Ok(Msg::Done(ok)) => {
                        done = Some(ok);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.logs
                            .push("Worker disconnected without completion".into());
                        done = Some(false);
                        break;
                    }
                }
            }
        }
        if done.is_some() {
            self.rx = None;
            if matches!(self.active_job, Job::Diagnose) {
                let passed = |name: &str| self.checks.iter().any(|c| c.label == name && c.ok);
                self.ready = passed("Platform")
                    && passed("Output and free space")
                    && passed("WebDAV")
                    && !self.cancel.load(Ordering::Relaxed);
                self.stage_ready = [
                    self.ready
                        && passed("FFmpeg")
                        && passed("FFprobe")
                        && passed("FFmpeg / FFprobe fixture"),
                    self.ready
                        && passed("Whisper configuration")
                        && (!self.config.whisper_settings.gpu || passed("Metal")),
                    self.ready
                        && (self.config.sound
                            || !self.config.ollama_model.is_empty()
                            || (passed("FFmpeg") && passed("FFprobe")))
                        && (!self.config.sound || passed("Apple SoundAnalysis"))
                        && (self.config.sound
                            || self.config.ollama_model.is_empty()
                            || passed("Local Ollama model")
                            || self.config.auto_vision),
                    self.ready
                        && passed("FFmpeg")
                        && passed("FFprobe")
                        && passed("Apple Vision OCR"),
                ];
                if passed("Platform") && passed("Output and free space") {
                    self.start(Job::Load);
                }
            }
        }
    }
}
fn field(ui: &mut egui::Ui, name: &str, value: &mut String, help: &str) {
    ui.horizontal(|ui| {
        ui.label(name);
        ui.text_edit_singleline(value).on_hover_text(help);
    });
    ui.small(help);
}
fn toggle(ui: &mut egui::Ui, name: &str, v: &mut bool, help: &str) {
    ui.checkbox(v, name);
    ui.small(help);
}
fn number<T: egui::emath::Numeric>(ui: &mut egui::Ui, name: &str, v: &mut T, help: &str) {
    ui.horizontal(|ui| {
        ui.label(name);
        ui.add(egui::DragValue::new(v).speed(0.1));
    });
    ui.small(help);
}
fn whisper_ui(ui: &mut egui::Ui, c: &mut Config, tab: &mut usize) {
    let names = [
        "Model Selection",
        "Performance & Hardware",
        "Transcription Accuracy",
        "Speech & Audio Detection",
        "Text & Timestamp Formatting",
        "Decoding & Context",
    ];
    ui.horizontal_wrapped(|ui| {
        for (i, n) in names.iter().enumerate() {
            ui.selectable_value(tab, i, *n);
        }
    });
    ui.separator();
    let w = &mut c.whisper_settings;
    match *tab {
        0 => {
            field(ui,"Model file",&mut w.model,"GGML model path (--model). Larger models often improve accuracy; quantized models save memory.");
            field(
                ui,
                "Expected SHA-256",
                &mut w.expected_sha256,
                "Optional trusted checksum; if supplied, mismatch blocks inference.",
            );
            field(
                ui,
                "Language",
                &mut w.language,
                "--language; auto detects the language, or enter a code such as en.",
            );
            toggle(
                ui,
                "Translate to English",
                &mut w.translate,
                "--translate; use a multilingual model suitable for translation, not turbo.",
            );
        }
        1 => {
            toggle(
                ui,
                "Require GPU / Metal",
                &mut w.gpu,
                "--no-gpu when disabled. Logs must confirm Metal when enabled.",
            );
            toggle(
                ui,
                "Flash attention",
                &mut w.flash,
                "--flash-attn or --no-flash-attn; backend-dependent attention optimization.",
            );
            number(
                ui,
                "CPU threads",
                &mut w.threads,
                "--threads; recommended starting value 4, tune to hardware (1–256).",
            );
            number(ui,"Processors",&mut w.processors,"--processors; default 1. Additional parallel inference contexts may consume much more memory.");
        }
        2 => {
            number(
                ui,
                "Beam size",
                &mut w.beam,
                "--beam-size; default 8; explores alternative candidate sequences (1–64).",
            );
            number(
                ui,
                "Best of",
                &mut w.best_of,
                "--best-of; default 5; sampling candidates (1–64).",
            );
            number(
                ui,
                "Temperature",
                &mut w.temperature,
                "--temperature; default 0; sampling randomness (0–1).",
            );
            number(
                ui,
                "Temperature increment",
                &mut w.temperature_inc,
                "--temperature-inc; default 0.2; fallback step (0–1).",
            );
            toggle(
                ui,
                "Disable temperature fallback",
                &mut w.no_fallback,
                "--no-fallback; avoids retrying decoding at higher temperature.",
            );
            field(
                ui,
                "Initial prompt",
                &mut w.prompt,
                "--prompt; vocabulary or context, not a general-purpose instruction.",
            );
            toggle(
                ui,
                "Carry initial prompt",
                &mut w.carry_prompt,
                "--carry-initial-prompt; prepend the configured context to each decoding window.",
            );
        }
        3 => {
            toggle(
                ui,
                "Voice activity detection",
                &mut w.vad,
                "--vad; use a separate speech detection model.",
            );
            ui.add_enabled_ui(w.vad, |ui| {
                field(
                    ui,
                    "VAD model",
                    &mut w.vad_model,
                    "--vad-model; path to compatible GGML VAD model.",
                );
                field(
                    ui,
                    "VAD checksum",
                    &mut w.vad_sha256,
                    "Optional trusted SHA-256.",
                );
                number(
                    ui,
                    "Speech threshold",
                    &mut w.vad_threshold,
                    "--vad-threshold; default 0.35; range 0–1.",
                );
                number(
                    ui,
                    "Minimum speech ms",
                    &mut w.vad_min_speech,
                    "--vad-min-speech-duration-ms; default 250.",
                );
                number(
                    ui,
                    "Minimum silence ms",
                    &mut w.vad_min_silence,
                    "--vad-min-silence-duration-ms; default 400.",
                );
                number(
                    ui,
                    "Speech padding ms",
                    &mut w.vad_padding,
                    "--vad-speech-pad-ms; default 300.",
                );
                number(
                    ui,
                    "Maximum speech segment seconds",
                    &mut w.vad_max_speech_s,
                    "--vad-max-speech-duration-s; 0 leaves the CLI default (no fixed limit).",
                );
                number(
                    ui,
                    "VAD overlap seconds",
                    &mut w.vad_overlap_s,
                    "--vad-samples-overlap; default 0.10, overlap adjacent speech regions.",
                );
            });
            number(
                ui,
                "No-speech threshold",
                &mut w.no_speech,
                "--no-speech-thold; default 0.6; range 0–1.",
            );
        }
        4 => {
            number(
                ui,
                "Max segment characters",
                &mut w.max_len,
                "--max-len; default 0 for no fixed maximum.",
            );
            toggle(
                ui,
                "Split at words",
                &mut w.split_on_word,
                "--split-on-word; prefer word boundaries for segments.",
            );
            number(
                ui,
                "Word timestamp threshold",
                &mut w.word_threshold,
                "--word-thold; default 0.01; probability threshold for word timestamps.",
            );
            ui.label("TXT and SRT are always generated and verified. Speaker diarization is not implemented (mono WAV cannot provide stereo diarization).");
        }
        _ => {
            number(
                ui,
                "Audio context",
                &mut w.audio_ctx,
                "--audio-ctx; default 0 uses model default.",
            );
            number(
                ui,
                "Max text context",
                &mut w.max_context,
                "--max-context; default 128.",
            );
            number(
                ui,
                "Entropy threshold",
                &mut w.entropy,
                "--entropy-thold; default 2.4; decoder failure threshold.",
            );
            number(
                ui,
                "Log probability threshold",
                &mut w.logprob,
                "--logprob-thold; default -1; decoder failure threshold.",
            );
            toggle(
                ui,
                "Suppress non-speech tokens",
                &mut w.suppress_nst,
                "--suppress-nst; suppresses certain non-speech tokens, not sound detection.",
            );
            toggle(
                ui,
                "Disable context",
                &mut w.no_context,
                "Sets --max-context to 0; disables retained text context.",
            );
            field(
                ui,
                "Suppress token regex",
                &mut w.suppress_regex,
                "--suppress-regex; can remove real words, leave blank unless needed.",
            );
            ui.label("Inline GBNF grammar (optional, constrains the decoded text)");
            ui.text_edit_multiline(&mut w.grammar);
            field(
                ui,
                "Grammar start rule",
                &mut w.grammar_rule,
                "--grammar-rule; required if grammar is set.",
            );
            number(
                ui,
                "Grammar penalty",
                &mut w.grammar_penalty,
                "--grammar-penalty; default 100; greater values discourage non-grammar tokens.",
            );
        }
    }
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.label("Suggested presets (current model retained):");
        for (name, beam, best, temp, nf) in [
            ("Fast", 1, 1, 0.0, true),
            ("Balanced", 5, 5, 0.0, false),
            ("High accuracy", 8, 8, 0.0, false),
            ("Speech-heavy journal", 5, 5, 0.0, true),
        ] {
            if ui.button(name).clicked() {
                w.beam = beam;
                w.best_of = best;
                w.temperature = temp;
                w.no_fallback = nf;
            }
        }
    });
    if ui
        .button("Reset Whisper settings (paths retained)")
        .clicked()
    {
        let (m, ms, v, vs) = (
            w.model.clone(),
            w.expected_sha256.clone(),
            w.vad_model.clone(),
            w.vad_sha256.clone(),
        );
        *w = config::Whisper::default();
        w.model = m;
        w.expected_sha256 = ms;
        w.vad_model = v;
        w.vad_sha256 = vs;
    }
    ui.hyperlink_to(
        "Official Whisper.cpp CLI reference",
        "https://github.com/ggml-org/whisper.cpp/blob/master/examples/cli/README.md",
    );
    match w.args() {
        Ok(a) => {
            ui.collapsing("Argument vector preview (not executed)", |ui| {
                ui.monospace(format!("{}\n{}", c.whisper, a.join("\n")));
            });
        }
        Err(e) => {
            ui.colored_label(egui::Color32::RED, e.to_string());
        }
    }
}
impl App {
    fn whisper_presets(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Custom presets", |ui| {
            let mut action = None;
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Preset name");
                ui.text_edit_singleline(&mut self.whisper_preset_name)
                    .labelled_by(label.id);
                if ui.button("Save preset").clicked() {
                    action = Some(true);
                }
                if ui.button("Load preset").clicked() {
                    action = Some(false);
                }
            });
            if let Some(save) = action {
                self.whisper_preset_status =
                    match whisper_preset(&mut self.config, self.whisper_preset_name.trim(), save) {
                        Ok(()) if save => "Preset saved".into(),
                        Ok(()) => "Preset loaded".into(),
                        Err(error) => format!("{error:#}"),
                    };
            }
            if !self.whisper_preset_status.is_empty() {
                ui.label(&self.whisper_preset_status);
            }
        });
    }

    fn show_library_page(&mut self, ui: &mut egui::Ui, busy: bool) {
        const PAGE_SIZE: usize = 50;
        let mut changed = false;
        ui.collapsing("Search filters", |ui| {
            for (label, value, hint) in [
                ("Folder contains", &mut self.search.folder, "Camera Roll"),
                ("Extension", &mut self.search.extension, "mp4"),
                ("Filename date from", &mut self.search.from, "YYYY-MM-DD"),
                ("Through", &mut self.search.through, "YYYY-MM-DD"),
                ("Minimum size (MiB)", &mut self.search.min_mib, "Any"),
                ("Maximum size (MiB)", &mut self.search.max_mib, "Any"),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    changed |= ui
                        .add(egui::TextEdit::singleline(value).hint_text(hint))
                        .changed();
                });
            }
            changed |= ui
                .checkbox(
                    &mut self.search.missing_date,
                    "Only filenames without a date",
                )
                .changed();
            changed |= ui
                .checkbox(&mut self.search.needs_transcript, "Needs transcript")
                .changed();
            changed |= ui
                .checkbox(&mut self.search.needs_tags, "Needs classification")
                .changed();
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Processing");
            for state in library::Processing::ALL {
                let count = self
                    .rows
                    .iter()
                    .filter(|r| state == library::Processing::All || r.processing() == state)
                    .count();
                changed |= ui
                    .selectable_value(
                        &mut self.processing_filter,
                        state,
                        format!("{} ({count})", state.label()),
                    )
                    .changed();
            }
        });
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("library-sort")
                .selected_text(self.search.sort.label())
                .show_ui(ui, |ui| {
                    for sort in library::Sort::ALL {
                        changed |= ui
                            .selectable_value(&mut self.search.sort, sort, sort.label())
                            .changed();
                    }
                });
            if ui.button("Reset search").clicked() {
                self.search = library::Search::default();
                self.processing_filter = library::Processing::All;
                self.category_filter.clear();
                self.tag_filter.clear();
                changed = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Category");
            egui::ComboBox::from_id_salt("category-filter")
                .selected_text(if self.category_filter.is_empty() {
                    "All"
                } else {
                    &self.category_filter
                })
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(&mut self.category_filter, String::new(), "All")
                        .changed();
                    for category in classification::CATEGORIES
                        .iter()
                        .chain(classification::LEGACY_CATEGORIES)
                    {
                        changed |= ui
                            .selectable_value(
                                &mut self.category_filter,
                                (*category).to_owned(),
                                *category,
                            )
                            .changed();
                    }
                });
            ui.label("Tag contains");
            changed |= ui.text_edit_singleline(&mut self.tag_filter).changed();
        });
        if changed {
            self.library_page = 0;
        }
        let filter = match self.search.filter() {
            Ok(filter) => filter,
            Err(error) => {
                ui.colored_label(egui::Color32::YELLOW, error);
                return;
            }
        };
        let tag_query = self.tag_filter.trim().to_lowercase();
        let mut filtered: Vec<_> = self
            .rows
            .iter()
            .filter(|r| filter.matches(&r.media, r.date, r.transcript, r.tags))
            .filter(|r| {
                self.processing_filter == library::Processing::All
                    || r.processing() == self.processing_filter
            })
            .filter(|r| {
                self.category_filter.is_empty()
                    || r.category.as_deref() == Some(self.category_filter.as_str())
            })
            .filter(|r| {
                tag_query.is_empty()
                    || r.tag_names
                        .iter()
                        .any(|t| t.to_lowercase().contains(&tag_query))
            })
            .collect();
        use library::Sort;
        use std::cmp::Reverse;
        match self.search.sort {
            Sort::Path => filtered.sort_by_key(|r| r.media.relative.as_str()),
            Sort::Newest => filtered.sort_by_key(|r| (r.date.is_none(), Reverse(r.date))),
            Sort::Oldest => filtered.sort_by_key(|r| (r.date.is_none(), r.date)),
            Sort::Largest => {
                filtered.sort_by_key(|r| (r.media.bytes.is_none(), Reverse(r.media.bytes)))
            }
            Sort::Smallest => filtered.sort_by_key(|r| (r.media.bytes.is_none(), r.media.bytes)),
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy && !filtered.is_empty(),
                    egui::Button::new(format!("Select {} matches", filtered.len())),
                )
                .clicked()
            {
                self.selected = filtered.iter().map(|r| r.media.key.clone()).collect();
            }
            let unfinished = filtered
                .iter()
                .filter(|r| r.processing() != library::Processing::Complete)
                .count();
            if ui
                .add_enabled(
                    !busy && unfinished > 0,
                    egui::Button::new(format!("Select {unfinished} unfinished")),
                )
                .clicked()
            {
                self.selected = filtered
                    .iter()
                    .filter(|r| r.processing() != library::Processing::Complete)
                    .map(|r| r.media.key.clone())
                    .collect();
            }
            let hidden = self.selected.len().saturating_sub(
                filtered
                    .iter()
                    .filter(|r| self.selected.contains(&r.media.key))
                    .count(),
            );
            if hidden > 0 {
                ui.label(format!("{hidden} selected outside these filters"));
            }
        });
        let batch = self
            .rows
            .iter()
            .filter(|row| self.selected.is_empty() || self.selected.contains(&row.media.key));
        let (known_bytes, unknown_sizes) =
            library::known_source_bytes(batch.clone().map(|r| &r.media));
        ui.label(format!(
            "Listed source size · {} files · {} · {unknown_sizes} unknown",
            batch.count(),
            library::source_size(known_bytes),
        ));
        ui.label("Sizes use WebDAV listing metadata. Generated output size is unknown until processing completes.");
        if filtered.is_empty() {
            ui.label("No matching media");
            return;
        }
        let page_count = filtered.len().div_ceil(PAGE_SIZE);
        self.library_page = self.library_page.min(page_count - 1);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.library_page > 0, egui::Button::new("Previous"))
                .clicked()
            {
                self.library_page -= 1;
            }
            ui.label(format!(
                "Page {} of {} · {} recordings",
                self.library_page + 1,
                page_count,
                filtered.len()
            ));
            if ui
                .add_enabled(
                    self.library_page + 1 < page_count,
                    egui::Button::new("Next"),
                )
                .clicked()
            {
                self.library_page += 1;
            }
        });
        egui::Grid::new("library").striped(true).show(ui, |ui| {
            for label in [
                "Select",
                "Path",
                "Filename date",
                "Size",
                "Duration",
                "Processing",
                "WAV",
                "TXT/SRT",
                "Classification",
                "Category",
                "Tags",
                "Vision frames",
                "OCR slots (saved)",
            ] {
                ui.strong(label);
            }
            ui.end_row();
            for r in filtered
                .into_iter()
                .skip(self.library_page * PAGE_SIZE)
                .take(PAGE_SIZE)
            {
                let mut selected = self.selected.contains(&r.media.key);
                if ui.checkbox(&mut selected, "").changed() {
                    if selected {
                        self.selected.insert(r.media.key.clone());
                    } else {
                        self.selected.remove(&r.media.key);
                    }
                }
                ui.label(&r.media.relative);
                ui.label(
                    r.date
                        .map(|date| date.to_string())
                        .unwrap_or_else(|| "—".into()),
                );
                ui.label(
                    r.media
                        .bytes
                        .map(|bytes| format!("{:.1} MiB", bytes as f64 / 1_048_576.))
                        .unwrap_or_else(|| "—".into()),
                );
                ui.label(
                    r.duration
                        .map(|seconds| format!("{seconds:.1} s"))
                        .unwrap_or_else(|| "—".into()),
                );
                ui.label(r.processing().label());
                ui.label(if r.audio {
                    "Saved"
                } else if r.no_audio {
                    "No audio"
                } else {
                    "Pending"
                });
                ui.label(if r.review {
                    "Review empty"
                } else if r.transcript {
                    "Saved"
                } else {
                    "Pending"
                });
                ui.label(match r.approval {
                    Some(true) => "Approved",
                    Some(false) => "Rejected",
                    None if r.tags => "Suggested",
                    None => "Pending",
                });
                ui.label(r.category.as_deref().unwrap_or("Pending"));
                ui.label(r.tag_names.join(", "));
                ui.label(
                    r.vision_frames
                        .map(|count| count.to_string())
                        .unwrap_or_else(|| "—".into()),
                );
                ui.label(
                    r.ocr_samples
                        .map(|(ok, total)| format!("{ok}/{total}"))
                        .or_else(|| r.legacy_ocr_samples.map(|n| format!("Legacy · {n}")))
                        .unwrap_or_else(|| "—".into()),
                );
                ui.end_row();
            }
        });
    }
}
impl App {
    fn start_review(&mut self, media: Media, action: ReviewAction) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let config = self.config.clone();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.review_status.clear();
        if matches!(
            action,
            ReviewAction::Approve { .. } | ReviewAction::Reject { .. }
        ) {
            self.sync_preview = None;
        }
        self.active_job = Job::Load;
        self.progress = ("Reviewing selected video".into(), 0.);
        self.scan_count = None;
        self.stage_progress = None;
        self.rx = Some(rx);
        thread::spawn(move || {
            let result = (|| -> Result<()> {
                let root = root(&config)?;
                let (message, reload) = match action {
                    ReviewAction::Load => (String::new(), true),
                    ReviewAction::Approve {
                        id,
                        category,
                        labels,
                        note,
                    } => {
                        review::save_category(
                            &root,
                            &media,
                            &id,
                            Some(&category),
                            &labels,
                            &note,
                            &cancel,
                        )?;
                        ("Review approved".into(), true)
                    }
                    ReviewAction::Reject { id, note } => {
                        review::reject(&root, &media, &id, &note, &cancel)?;
                        ("Review rejected".into(), true)
                    }
                    ReviewAction::ExportMusic { id } => {
                        let path = review::export_music_transcript(&root, &media, &id, &cancel)?;
                        open_output(&path)?;
                        ("Music transcript opened".into(), false)
                    }
                };
                if reload {
                    let loaded = review::inspect(&root, &media, &cancel)?;
                    let _ = tx.send(Msg::MediaRow(Box::new(media_row(
                        &config,
                        &root,
                        &media,
                        &reuse_preview::Profiles::default(),
                        &cancel,
                    )?)));
                    let _ = tx.send(Msg::ReviewLoaded(Box::new((media, loaded))));
                }
                let _ = tx.send(Msg::ReviewStatus(message));
                Ok(())
            })();
            if let Err(error) = &result {
                let _ = tx.send(Msg::ReviewStatus(format!("{error:#}")));
            }
            let _ = tx.send(Msg::Done(result.is_ok()));
        });
    }

    fn show_classification_review(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.heading("Classification review");
        if let Some(media) = self.review_media.clone() {
            if ribbon::refresh(ui, !busy, "Refresh Review").clicked() {
                self.start_review(media, ReviewAction::Load);
            }
        }
        let local_ready = self
            .checks
            .iter()
            .any(|check| check.label == "Output and free space" && check.ok);
        if ui
            .add_enabled(
                !busy && local_ready && self.selected.len() == 1,
                egui::Button::new("Load selected classification"),
            )
            .clicked()
        {
            if let Some(media) = self
                .rows
                .iter()
                .find(|row| self.selected.contains(&row.media.key))
                .map(|row| row.media.clone())
            {
                self.start_review(media, ReviewAction::Load);
            }
        }
        if let (Some(media), Some(data)) = (&self.review_media, &self.review_data) {
            ui.label(&media.relative);
            ui.label(format!("Suggested category: {}", data.category));
            ui.label(format!("Semantic analysis: {}", data.semantic_status));
            if let Some(issue) = &data.semantic_issue {
                ui.collapsing("Semantic analysis error", |ui| {
                    ui.label(issue);
                });
            }
            if let Some(tone) = &data.apparent_tone {
                ui.label(format!("Apparent transcript tone · {tone}"));
            }
            let format = match data.sf_status {
                Some(true) => "Short form",
                Some(false) => "Non-short form",
                None => "Format unknown",
            };
            let badge = ui.label(format);
            if let Some(basis) = &data.sf_basis {
                badge.on_hover_text(basis);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open classification folder").clicked() {
                    if let Err(error) = open_output(&data.folder) {
                        self.review_status = format!("{error:#}");
                    }
                }
                if let Some(folder) = &data.transcript_folder {
                    if ui.button("Open transcript folder").clicked() {
                        if let Err(error) = open_output(folder) {
                            self.review_status = format!("{error:#}");
                        }
                    }
                }
            });
            if let Some(seconds) = data.analyzed_seconds {
                ui.label(format!(
                    "Sound coverage: {seconds:.1} of {:.1} s",
                    data.duration
                ));
            }
            let mut requested = None;
            if data.annotated_srt.is_none()
                && data
                    .music
                    .as_ref()
                    .is_some_and(|windows| windows.iter().any(|w| w.evidence_count >= 2))
                && ui
                    .add_enabled(!busy, egui::Button::new("Export music transcript"))
                    .clicked()
            {
                requested = Some(ReviewAction::ExportMusic {
                    id: data.id.clone(),
                });
            }
            ui.collapsing("Evidence", |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("review-evidence")
                    .max_height(230.)
                    .show(ui, |ui| {
                        for tag in &data.tags {
                            ui.label(format!("{} · {}", tag.label, tag.evidence));
                        }
                        for sound in data
                            .summary
                            .iter()
                            .filter(|s| !s.sustained.is_empty() || !s.incidental.is_empty())
                        {
                            ui.collapsing(&sound.label, |ui| {
                                ui.label(format!(
                                    "{:.1} s sustained · {} incidental intervals",
                                    sound.seconds,
                                    sound.incidental.len()
                                ));
                                for event in sound.sustained.iter().take(100) {
                                    ui.label(format!(
                                        "{:.2}–{:.2} s · {:.0}% peak confidence",
                                        event.start,
                                        event.end,
                                        event.peak_confidence * 100.
                                    ));
                                }
                                if sound.sustained.len() > 100 {
                                    ui.label("Open sound-summary.json for all intervals.");
                                }
                            });
                        }
                        if !data.raw_preview.is_empty() {
                            ui.collapsing("Raw detections", |ui| {
                                ui.monospace(&data.raw_preview);
                            });
                        }
                    });
            });
            if let Some(original) = &data.original_srt {
                ui.collapsing("Transcript", |ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.show_annotated, false, "Original");
                        if data.annotated_srt.is_some() {
                            ui.selectable_value(&mut self.show_annotated, true, "Annotated");
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Find in transcript");
                        ui.text_edit_singleline(&mut self.transcript_query);
                    });
                    let text = if self.show_annotated {
                        data.annotated_srt.as_ref().unwrap_or(original)
                    } else {
                        original
                    };
                    let matches = filter_transcript(text, &self.transcript_query);
                    if ui.button("Copy displayed transcript").clicked() {
                        ui.ctx().copy_text(matches.to_string());
                    }
                    let mut view = matches.as_ref();
                    egui::ScrollArea::vertical()
                        .id_salt("review-transcript")
                        .max_height(250.)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut view)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                });
            }
            if !data.history.is_empty() {
                ui.collapsing("Review history", |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("review-history")
                        .max_height(180.)
                        .show(ui, |ui| {
                            for record in &data.history {
                                let status = if record.approved {
                                    "Approved"
                                } else {
                                    "Rejected"
                                };
                                let lineage = if record.classification_id == data.id {
                                    "Current classification"
                                } else {
                                    "Earlier classification"
                                };
                                ui.label(format!(
                                    "{status} · {} · {lineage}",
                                    record.category.as_deref().unwrap_or("—")
                                ));
                                if !record.note.is_empty() {
                                    ui.label(&record.note);
                                }
                                ui.separator();
                            }
                        });
                });
            }
            ui.add_enabled_ui(!busy && local_ready, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Approved category");
                    egui::ComboBox::from_id_salt("approved-category")
                        .selected_text(&self.approved_category)
                        .show_ui(ui, |ui| {
                            for category in classification::CATEGORIES {
                                ui.selectable_value(
                                    &mut self.approved_category,
                                    (*category).to_owned(),
                                    *category,
                                );
                            }
                        });
                });
                ui.label("Approved labels (one per line)");
                ui.text_edit_multiline(&mut self.review_labels);
                ui.label("Review notes");
                ui.text_edit_multiline(&mut self.review_note);
                ui.horizontal(|ui| {
                    if ui.button("Approve").clicked() {
                        requested = Some(ReviewAction::Approve {
                            id: data.id.clone(),
                            category: self.approved_category.clone(),
                            labels: self.review_labels.clone(),
                            note: self.review_note.clone(),
                        });
                    }
                    if ui.button("Reject").clicked() {
                        requested = Some(ReviewAction::Reject {
                            id: data.id.clone(),
                            note: self.review_note.clone(),
                        });
                    }
                });
            });
            if let Some(action) = requested {
                self.start_review(media.clone(), action);
            }
        }
        if !self.review_status.is_empty() {
            ui.label(&self.review_status);
        }
    }

    fn show_diagnostics(&self, ui: &mut egui::Ui, running: bool) {
        ui.heading("Diagnostics");
        if running {
            ui.label("Checking dependencies…");
        } else {
            let state = |ready| if ready { "Ready" } else { "Unavailable" };
            ui.label(format!(
                "Audio: {} · Transcription: {} · Classification: {} · OCR: {}",
                state(self.stage_ready[0]),
                state(self.stage_ready[1]),
                state(self.stage_ready[2]),
                state(self.stage_ready[3])
            ));
        }
        for check in &self.checks {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    let (color, result) = if check.ok {
                        (egui::Color32::GREEN, "PASS")
                    } else {
                        (egui::Color32::RED, "FAIL")
                    };
                    ui.colored_label(color, result);
                    ui.strong(&check.label);
                });
                ui.label(&check.detail);
            });
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.render(ctx);
    }
}

impl App {
    fn render(&mut self, ctx: &egui::Context) {
        self.poll();
        let busy = self.rx.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.config.auto_scan && self.ready {
            ctx.request_repaint_after(Duration::from_secs(1));
            if self.last_scan.elapsed()
                >= Duration::from_secs(self.config.scan_minutes.max(1).saturating_mul(60))
            {
                self.start(Job::Scan);
            }
        }
        let busy = self.rx.is_some();
        let diagnosing = busy && matches!(self.active_job, Job::Diagnose);
        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ribbon::stages_tab(ui, !self.options_open && !self.examples_open).clicked() {
                    self.options_open = false;
                    self.examples_open = false;
                    self.example_verification.reset();
                }
                if ui
                    .selectable_label(self.examples_open, "Examples")
                    .clicked()
                {
                    if !self.examples_open {
                        // Preview edits must not change future job plans or force a run.
                        self.example_stages = self.stages_selected;
                        self.example_include_wav = self.config.include_required_wav;
                        self.example_force = self.force;
                    }
                    self.options_open = false;
                    self.examples_open = true;
                }
                if ui.selectable_label(self.options_open, "Options").clicked() {
                    self.options_open = true;
                    self.examples_open = false;
                    self.example_verification.reset();
                }
            });
            ui.separator();
            if self.options_open {
                ui.horizontal_wrapped(|ui| {
                    ribbon::navigation(ui, &mut self.tab);
                    ui.separator();
                    ribbon::appearance_toggle(ui);
                });
            } else if self.examples_open {
                ui.horizontal_wrapped(|ui| {
                    for ((stage, label), checked) in
                        RUNNABLE_STAGES.iter().zip(&mut self.example_stages)
                    {
                        ribbon::stage_checkbox(ui, *stage, label, checked);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.example_include_wav, "Include required WAV");
                    ui.checkbox(&mut self.example_force, "Create a new version");
                });
                // Examples offers no Run action. Keep global cancellation/status
                // available if an existing background job is still processing.
            } else {
                self.show_stage_controls(ui, busy);
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong("Media Label");
                ui.label(if diagnosing {
                    "Checking readiness"
                } else if self.ready {
                    "Source and output ready"
                } else {
                    "Source/output readiness not verified"
                });
                if !self.examples_open && ribbon::refresh(ui, !busy, "Run diagnostics").clicked() {
                    self.start(Job::Diagnose);
                }
                if ui
                    .add_enabled(busy, egui::Button::new("Cancel active job"))
                    .clicked()
                {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                if busy && matches!(self.active_job, Job::Stages(_) | Job::Resume | Job::Scan) {
                    let paused = self.pause.load(Ordering::Relaxed);
                    if ui
                        .add_enabled(
                            !paused,
                            egui::Button::new(if paused {
                                "Pausing after current videos"
                            } else {
                                "Pause after current videos"
                            }),
                        )
                        .clicked()
                    {
                        self.pause.store(true, Ordering::Relaxed);
                    }
                }
                if busy {
                    ui.spinner();
                }
            });
            if busy {
                if let Some(count) = self.scan_count {
                    ui.label(format!("Scanning WebDAV · {count} videos found"));
                } else {
                    ui.label(&self.progress.0);
                    if let Some(stage) = self.stage_progress {
                        ui.add(
                            egui::ProgressBar::new(self.progress.1)
                                .text(format!("Batch · {:.0}%", self.progress.1 * 100.)),
                        );
                        ui.add(
                            egui::ProgressBar::new(stage)
                                .text(format!("Current stage · {:.0}%", stage * 100.)),
                        );
                    } else if self.progress.1 > 0. {
                        ui.add(egui::ProgressBar::new(self.progress.1).show_percentage());
                    }
                }
            } else if let Some(summary) = &self.batch_summary {
                ui.label(summary);
            }
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.examples_open {
                    let mut preview_config = self.config.clone();
                    preview_config.include_required_wav = self.example_include_wav;
                    examples::show(
                        ui,
                        &preview_config,
                        self.example_stages,
                        self.example_force,
                        self.rows
                            .iter()
                            .filter(|row| self.selected.contains(&row.media.key))
                            .map(|row| &row.media),
                        &mut self.example_verification,
                    );
                    return;
                }
                if !self.options_open {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.stage_page, 0, "Media Library");
                        ui.selectable_value(&mut self.stage_page, 1, "Activity & Logs");
                        ui.selectable_value(&mut self.stage_page, 2, "Classification Review");
                        ui.selectable_value(&mut self.stage_page, 3, "Text & timeline");
                    });
                    match self.stage_page {
                        0 => self.show_library(ui, busy),
                        1 => self.show_activity(ui),
                        2 => self.show_classification_review(ui, busy),
                        _ => self.show_evidence(ui, busy),
                    }
                    return;
                }
                match self.tab {
                    0 => self.show_diagnostics(ui, diagnosing),
                    1 => {
                        ui.heading("Whisper configuration");
                        let old = serde_json::to_vec(&self.config).ok();
                        ui.add_enabled_ui(!busy, |ui| {
                            whisper_ui(ui, &mut self.config, &mut self.whisper_tab);
                            self.whisper_presets(ui);
                        });
                        self.invalidate_after_config_edit(old);
                    }
                    2 => self.show_settings(ui, busy),
                    _ => self.show_photoprism(ui, busy),
                }
            });
        });
    }
}
impl App {
    fn invalidate_after_config_edit(&mut self, previous: Option<Vec<u8>>) {
        if previous != serde_json::to_vec(&self.config).ok() {
            self.ready = false;
            self.stage_ready = [false; 4];
            self.checks.clear();
            self.rows.clear();
            self.selected.clear();
            self.example_verification.reset();
            self.review_media = None;
            self.review_data = None;
            self.sync_preview = None;
            self.evidence.clear();
            self.evidence_loaded = false;
            self.evidence_total = 0;
            self.evidence_key = None;
            self.evidence_anchor = None;
        }
    }

    fn show_stage_controls(&mut self, ui: &mut egui::Ui, busy: bool) {
        let ready = [
            self.stage_ready[0],
            self.stage_ready[1],
            self.stage_ready[0],
            self.stage_ready[3],
            self.stage_ready[2],
        ];
        if self.config.direct_stream && self.stages_selected[3] {
            ui.label(
                "Text from Video uses the local range bridge in direct-stream mode; may be slower.",
            );
        }
        if self.stages_selected[1] && !self.stages_selected[0] {
            ui.label("Transcribe requires a validated WAV. Select Extract WAV if missing.");
        }
        ui.add_enabled(!busy, egui::Checkbox::new(&mut self.config.include_required_wav, "Include required WAV"))
            .on_hover_text("Explicit permission to extract or reuse WAV before speech or enabled sound classification. Also applies to automatic jobs; saved batches retain their stage plan.");
        ui.add_enabled(
            !busy,
            egui::Checkbox::new(&mut self.force, "Create a new version"),
        );
        if stage_plan::needs_wav(&selected_stages(self.stages_selected), self.config.sound)
            && self.config.include_required_wav
        {
            ui.label("Plan includes Extract WAV before other stages; valid matching WAV may be reused unless Force is enabled.");
        }
        // No selection means all discovered videos, exactly as the worker uses.
        let mut total = 0usize;
        let mut saved = [0usize; 5];
        for r in self
            .rows
            .iter()
            .filter(|r| self.selected.is_empty() || self.selected.contains(&r.media.key))
        {
            total += 1;
            for (n, done) in r.saved_stages().into_iter().enumerate() {
                saved[n] += usize::from(done);
            }
        }
        ui.horizontal_wrapped(|ui| {
            for (n, ((stage, label), selected)) in RUNNABLE_STAGES
                .iter()
                .zip(&mut self.stages_selected)
                .enumerate()
            {
                ui.vertical(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        ribbon::stage_checkbox_saved(
                            ui,
                            *stage,
                            label,
                            selected,
                            !self.force && total > 0 && saved[n] == total,
                        );
                    });
                    if total > 0 {
                        ui.label(format!("{}/{} saved or N/A", saved[n], total));
                    }
                });
            }
            ui.vertical(|ui| {
                let include_wav = self.config.include_required_wav;
                let sound = self.config.sound;
                let can_run = |selected: [bool; 5]| {
                    let resolved =
                        stage_plan::resolve(selected_stages(selected), include_wav, sound);
                    let selected = RUNNABLE_STAGES.map(|(stage, _)| resolved.contains(&stage));
                    !busy
                        && self.ready
                        && selected.iter().any(|checked| *checked)
                        && selected
                            .into_iter()
                            .zip(ready)
                            .all(|(checked, ready)| !checked || ready)
                };
                let run = ui.add_enabled(
                    can_run(self.stages_selected),
                    egui::Button::new("Run").min_size(egui::vec2(112., 32.)),
                );
                let all = ui.add_enabled(can_run([true; 5]), egui::Button::new("Run all").small());
                if run
                    .on_disabled_hover_text(
                        "Check at least one stage and verify readiness in Diagnostics.",
                    )
                    .clicked()
                {
                    self.start(Job::Stages(self.stages_selected));
                } else if all
                    .on_disabled_hover_text("Verify readiness for all stages in Diagnostics.")
                    .clicked()
                {
                    self.start(Job::Stages([true; 5]));
                }
            });
        });
    }
    fn show_library(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.horizontal_wrapped(|ui| {
            if ribbon::refresh(ui, !busy && self.ready, "Refresh Library")
                .on_hover_text("Rediscover videos over read-only WebDAV; does not run stages.")
                .clicked()
            {
                self.start(Job::RefreshScan);
            }
            if ribbon::refresh(ui, !busy, "Refresh Local Results")
                .on_hover_text("Reload local results without contacting PhotoPrism.")
                .clicked()
            {
                self.start(Job::Load);
            }
            for (name, job) in [
                ("Scan & run automatic stages", Job::Scan),
                ("Recover scan", Job::RecoverScan),
                ("Resume batch", Job::Resume),
                ("Benchmark Whisper", Job::Benchmark),
                ("Benchmark vision", Job::VisionBenchmark),
            ] {
                let ready = match job {
                    Job::Benchmark => self.stage_ready[1] && self.selected.len() == 1,
                    Job::VisionBenchmark => {
                        self.selected.len() == 1 && self.config.vision_model.configured()
                    }
                    _ => true,
                };
                let button = ui.add_enabled(!busy && self.ready && ready, egui::Button::new(name));
                let button = if matches!(job, Job::RecoverScan) {
                    button
                        .on_hover_text("Ignore the previous snapshot. Prior records stay on disk.")
                } else {
                    button
                };
                if button.clicked() {
                    self.start(job);
                }
            }
        });
        ui.label("With no selection, processing applies to every discovered video. Dimmed stages have saved results or are not applicable; Run rechecks compatibility. Create a new version overrides reuse.");
        ui.horizontal(|ui| {
            ui.label("Search");
            if ui.text_edit_singleline(&mut self.search.text).changed() {
                self.library_page = 0;
            }
            if ui.button("Clear selection").clicked() {
                self.selected.clear();
            }
            ui.label(format!("{} selected", self.selected.len()));
        });
        if ui.button("Search video text / speech").clicked() {
            self.stage_page = 3;
        }
        self.show_library_page(ui, busy);
    }

    fn show_activity(&mut self, ui: &mut egui::Ui) {
        ui.heading("Activity");
        if !self.file_progress.is_empty() {
            let height = ui.text_style_height(&egui::TextStyle::Body) + 4.;
            egui::ScrollArea::vertical()
                .id_salt("batch-files")
                .max_height(280.)
                .show_rows(ui, height, self.file_progress.len(), |ui, range| {
                    for index in range {
                        let file = &self.file_progress[index];
                        ui.horizontal(|ui| {
                            let label = egui::Button::new(&file.path)
                                .selected(self.activity_selection == Some(index))
                                .truncate();
                            if ui
                                .add_sized([ui.available_width() * 0.48, height], label)
                                .on_hover_text(&file.path)
                                .clicked()
                            {
                                self.activity_selection = Some(index);
                            }
                            ui.label(&file.status);
                            ui.label(format!("{} s", file.elapsed));
                            if let Some(progress) = file.fraction {
                                ui.add(
                                    egui::ProgressBar::new(progress)
                                        .desired_width(70.)
                                        .show_percentage(),
                                );
                            }
                        });
                    }
                });
            if let Some(file) = self
                .activity_selection
                .and_then(|index| self.file_progress.get(index))
            {
                ui.label(&file.path);
                if !file.detail.is_empty() {
                    ui.label(&file.detail);
                    if ui.button("Copy error").clicked() {
                        ui.ctx().copy_text(file.detail.clone());
                    }
                }
            }
        }
        ui.collapsing("Logs", |ui| {
            for entry in self.logs.iter().rev() {
                ui.label(entry);
            }
        });
    }

    fn show_settings(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.heading("Application settings");
        let old = serde_json::to_vec(&self.config).ok();
        ui.add_enabled_ui(!busy, |ui| {
            application_fields(ui, &mut self.config);
            ui.separator();
            ui.label(format!("Configuration: {}", self.config_path));
            field(
                ui,
                "Save new config",
                &mut self.save_path,
                "Pass the new path at launch. Existing configs are preserved.",
            );
            if ui.button("Save configuration").clicked() {
                let result = toml::to_string_pretty(&self.config)
                    .map_err(anyhow::Error::from)
                    .and_then(|text| {
                        safety::write_new(Path::new(&self.save_path), text.as_bytes())
                    });
                self.logs.push(match result {
                    Ok(()) => format!("Saved {}", self.save_path),
                    Err(error) => format!("Save failed: {error:#}"),
                });
            }
        });

        self.invalidate_after_config_edit(old);
    }

    fn show_photoprism(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.heading("PhotoPrism integration");
        ui.label("Select one video with an approved local review.");
        let old = serde_json::to_vec(&self.config).ok();
        ui.add_enabled_ui(!busy, |ui| {
            field(
                ui,
                "PhotoPrism API base URL",
                &mut self.config.api_base,
                "HTTPS URL on the WebDAV origin ending in /api/v1/.",
            );
            field(
                ui,
                "API Keychain service",
                &mut self.config.api_keychain_service,
                "Separate read-scoped token under the configured account name.",
            );
            field(
                ui,
                "Originals folder prefix",
                &mut self.config.api_originals_prefix,
                "Relative path from PhotoPrism originals to the scanned folder.",
            );
        });
        self.invalidate_after_config_edit(old);
        let api_ready = self
            .checks
            .iter()
            .any(|c| c.label == "PhotoPrism read-only API" && c.ok);
        if ui
            .add_enabled(
                !busy && self.ready && api_ready && self.selected.len() == 1,
                egui::Button::new("Verify selected record and save preview"),
            )
            .clicked()
        {
            self.sync_preview = None;
            self.start(Job::SyncPreview);
        }
        if let Some(preview) = self.sync_preview.as_ref().filter(|preview| {
            self.selected.len() == 1
                && preview["media"]["key"]
                    .as_str()
                    .is_some_and(|key| self.selected.contains(key))
        }) {
            ui.separator();
            ui.label(format!(
                "Verified match · {}",
                preview["uid"].as_str().unwrap_or("")
            ));
            if let Some(path) = preview["originals_path"].as_str() {
                ui.label(path);
            }
            for (label, field) in [
                ("Existing", "existing_labels"),
                ("Approved", "proposed_labels"),
                ("Missing", "missing_labels"),
            ] {
                let names = preview[field]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>();
                ui.label(format!(
                    "{label} labels · {}",
                    if names.is_empty() {
                        "—".into()
                    } else {
                        names.join(", ")
                    }
                ));
            }
        }
    }
}
fn application_fields(ui: &mut egui::Ui, c: &mut Config) {
    field(
        ui,
        "WebDAV folder URL",
        &mut c.source,
        "Use the originals URL or a subfolder; no embedded credentials.",
    );
    field(
        ui,
        "Username",
        &mut c.username,
        "Read-only WebDAV account recommended.",
    );
    toggle(
        ui,
        "Use cached Internet password",
        &mut c.use_internet_keychain,
        "Match the WebDAV host, port, protocol, path, and account in macOS Keychain.",
    );
    if !c.use_internet_keychain {
        field(
            ui,
            "Keychain service",
            &mut c.keychain_service,
            "Generic password item name, matching account in Keychain Access.",
        );
    }
    toggle(
        ui,
        "Allow HTTP",
        &mut c.allow_http,
        "Only for trusted LAN; HTTP does not encrypt credentials or files.",
    );
    field(ui,"Mounted source root",&mut c.mounted_source,"Optional direct network-mounted folder matching WebDAV root; blank uses retained HTTP download cache.");
    toggle(ui,"Direct WebDAV range streaming",&mut c.direct_stream,"Experimental; requires strong ETag, byte ranges and exact Content-Length. Blank mount required. No fallback.");
    field(
        ui,
        "Output root",
        &mut c.output,
        "Existing separate absolute folder; local disk or mounted SMB share.",
    );
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut c.output_require_smb, false, "Local / other storage");
        ui.selectable_value(&mut c.output_require_smb, true, "Require SMB share");
        if ui.button("Use local default path").clicked() {
            if let Some(home) = std::env::var_os("HOME") {
                c.output = PathBuf::from(home)
                    .join("Movies/Auto-Media-Label Output")
                    .to_string_lossy()
                    .into_owned();
                c.output_require_smb = false;
            }
        }
    });
    if c.output_require_smb {
        ui.label("Connect the SMB share in Finder; enter its existing folder under /Volumes. Disconnected shares block jobs.");
    }
    ui.label("All exports, caches, logs and indexes use this root. Create the chosen folder before running Diagnostics.");
    field(ui, "FFmpeg", &mut c.ffmpeg, "Executable path or PATH name.");
    field(
        ui,
        "FFprobe",
        &mut c.ffprobe,
        "Executable path or PATH name.",
    );
    field(
        ui,
        "Whisper CLI",
        &mut c.whisper,
        "Executable path or PATH name.",
    );
    field(
        ui,
        "Native helper",
        &mut c.native_helper,
        "Compiled Swift Metal and SoundAnalysis helper.",
    );
    field(
        ui,
        "Diagnostic fixture",
        &mut c.fixture,
        "Bundled 2-second silent WAV.",
    );
    number(
        ui,
        "Minimum free GiB",
        &mut c.min_free_gib,
        "Reserve space, no automatic cleanup.",
    );
    toggle(
        ui,
        "Apple SoundAnalysis",
        &mut c.sound,
        "On-device audio event recognition.",
    );
    field(
        ui,
        "Ollama model",
        &mut c.ollama_model,
        "Optional exact installed local model name; blank disables semantic analysis.",
    );
    toggle(
        ui,
        "Estimate transcript tone",
        &mut c.estimate_tone,
        "Optional text-based estimate from cited words. Appears only in local review.",
    );
    toggle(
        ui,
        "Automatic scan",
        &mut c.auto_scan,
        "While app is open and readiness verified.",
    );
    number(
        ui,
        "Scan interval (minutes)",
        &mut c.scan_minutes,
        "Minimum one minute.",
    );
    number(ui,"Benchmark seconds",&mut c.benchmark_seconds,"Benchmark first 1–600 seconds of selected validated WAV; output never replaces full transcript.");
    ui.horizontal(|ui| {
        ui.label("Audio workers");
        ui.add(egui::DragValue::new(&mut c.audio_workers).range(1..=4));
    });
    field(ui,"Alternate Whisper benchmark profile",&mut c.benchmark_profile,"Optional absolute path to a TOML file containing only Whisper settings. Both profiles use the same WAV prefix.");
    toggle(ui, "Include required WAV", &mut c.include_required_wav, "Opt in to WAV extraction before speech or enabled sound classification, including automatic jobs.");
    toggle(
        ui,
        "Auto-extract WAV",
        &mut c.auto_audio,
        "Process discovered or changed media after a scan.",
    );
    toggle(
        ui,
        "Auto-transcribe",
        &mut c.auto_transcribe,
        "Transcribe validated audio after scan.",
    );
    toggle(
        ui,
        "Auto-classify",
        &mut c.auto_classify,
        "Classify validated media after scan.",
    );
    toggle(
        ui,
        "Auto-extract video text",
        &mut c.auto_ocr,
        "Recognize video text after scan.",
    );
    toggle(ui, "OCR language correction", &mut c.ocr_language_correction, "Also recognize natural-language spellings; literal readings remain searchable. Disable for faster raw-text recognition.");
    sound_settings_ui(ui, &mut c.sound_settings);
    vision_settings_ui(ui, c);
}

fn bundle_resources(executable: Option<&Path>) -> Option<PathBuf> {
    let macos = executable?.parent()?;
    let contents = macos.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && contents.parent()?.extension()? == "app")
        .then(|| contents.join("Resources"))
}

fn open_output(path: &Path) -> Result<()> {
    let mut child = std::process::Command::new("/usr/bin/open")
        .arg(path)
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn filter_transcript<'a>(text: &'a str, query: &str) -> std::borrow::Cow<'a, str> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return text.into();
    }
    text.split("\n\n")
        .filter(|cue| cue.to_lowercase().contains(&query))
        .collect::<Vec<_>>()
        .join("\n\n")
        .into()
}

fn sound_settings_ui(ui: &mut egui::Ui, profile: &mut config::SoundSettings) {
    ui.collapsing("Sound detection", |ui| {
        for (label, value, range, hint) in [
            (
                "Onset confidence",
                &mut profile.onset,
                0.0..=1.0,
                "Minimum confidence to begin an interval.",
            ),
            (
                "Continuation confidence",
                &mut profile.continuation,
                0.0..=1.0,
                "Minimum confidence to extend an interval.",
            ),
            (
                "Minimum coverage (s)",
                &mut profile.minimum_seconds,
                0.1..=120.0,
                "Total detected time after overlapping windows are merged.",
            ),
            (
                "Maximum gap (s)",
                &mut profile.merge_gap_seconds,
                0.0..=5.0,
                "Join nearby intervals without counting the gap as detected time.",
            ),
        ] {
            ui.horizontal(|ui| {
                ui.label(label).on_hover_text(hint);
                ui.add(egui::DragValue::new(value).speed(0.01).range(range));
            });
        }
        ui.horizontal(|ui| {
            ui.label("Minimum windows");
            ui.add(egui::DragValue::new(&mut profile.minimum_windows).range(2..=50));
        });
        if let Err(error) = profile.validate() {
            ui.label(error.to_string());
        }
    });
}

fn vision_settings_ui(ui: &mut egui::Ui, c: &mut Config) {
    ui.separator();
    ui.label("Vision");
    toggle(
        ui,
        "Auto-analyze selected frames",
        &mut c.auto_vision,
        "Analyze selected frames after scan.",
    );
    field(
        ui,
        "Short-form source folder",
        &mut c.sf_source_folder,
        "Optional trusted folder relative to the WebDAV root.",
    );
    field(
        ui,
        "Non-short-form source folder",
        &mut c.non_sf_source_folder,
        "Optional trusted folder relative to the WebDAV root.",
    );
    toggle(
        ui,
        "Use Apple Vision only",
        &mut c.vision_model.disabled,
        "Skip Qwen on selected frames; retain model settings. Text from Video is unaffected.",
    );
    ui.horizontal(|ui| {
        ui.label("Qwen GPU layers").on_hover_text("Number of model layers offloaded to the GPU. 0 uses the CPU; 99 offloads all supported layers. This does not cap GPU utilization or Apple Vision.");
        ui.add(egui::DragValue::new(&mut c.vision_model.gpu_layers).range(0..=99));
    });
    field(
        ui,
        "Local vision server",
        &mut c.vision_model.server,
        "Leave blank to find llama-server on PATH or in LM Studio.",
    );
    field(
        ui,
        "Vision model GGUF",
        &mut c.vision_model.weights,
        "Absolute path to local weights. Leave both GGUF paths blank to use the Qwen pair in models/ if present.",
    );
    field(
        ui,
        "Vision projector GGUF",
        &mut c.vision_model.projector,
        "Absolute path to the matching projector.",
    );
    toggle(
        ui,
        "Send a contact sheet",
        &mut c.vision_model.contact_sheet,
        "Combine selected frames into one model image.",
    );
}

fn main() -> eframe::Result<()> {
    eframe::run_native(
        "Media Label",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([1250., 850.]),
            ..Default::default()
        },
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn stage_buttons_dispatch_checked_stages_or_all_stages() {
        use egui::accesskit::{Action, ActionRequest};
        for (button, expected) in [
            ("Run", vec![Stage::Audio, Stage::Vision]),
            (
                "Run all",
                vec![
                    Stage::Audio,
                    Stage::Transcript,
                    Stage::Vision,
                    Stage::Ocr,
                    Stage::Classification,
                ],
            ),
        ] {
            let mut app = App::empty(
                Config::default(),
                "config.toml".into(),
                "Fixture configuration".into(),
            );
            app.ready = true;
            app.stage_ready = [true; 4];
            app.stages_selected = [true, false, false, false, false];
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let frame = ctx.run(egui::RawInput::default(), |ctx| app.render(ctx));
            let tree = frame.platform_output.accesskit_update.unwrap();
            let frame_checkbox = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some("Analyze selected frames")
                        && node.role() == egui::accesskit::Role::CheckBox
                })
                .unwrap()
                .0;
            let _ = ctx.run(
                egui::RawInput {
                    events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                        action: Action::Click,
                        target: frame_checkbox,
                        data: None,
                    })],
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
            assert!(app.stages_selected[2]);
            let id = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some(button) && node.supports_action(Action::Click)
                })
                .unwrap()
                .0;
            let _ = ctx.run(
                egui::RawInput {
                    events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                        action: Action::Click,
                        target: id,
                        data: None,
                    })],
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
            let Job::Stages(checked) = app.active_job else {
                panic!("{button} did not start stages")
            };
            assert_eq!(selected_stages(checked), expected);
        }
    }

    #[test]
    fn examples_header_is_independent_and_has_no_run_actions() {
        use egui::accesskit::{Action, ActionRequest};
        let mut app = App::empty(Config::default(), "config.toml".into(), "Fixture".into());
        app.stages_selected = [true, false, false, false, false];
        app.config.include_required_wav = false;
        app.force = false;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let first = ctx.run(egui::RawInput::default(), |ctx| app.render(ctx));
        let first = first.platform_output.accesskit_update.unwrap();
        let tab = first
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Examples"))
            .unwrap()
            .0;
        let preview = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target: tab,
                    data: None,
                })],
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        assert!(app.examples_open);
        assert_eq!(app.example_stages, app.stages_selected);
        let tree = preview.platform_output.accesskit_update.unwrap();
        assert!(!tree
            .nodes
            .iter()
            .any(|(_, node)| matches!(node.label(), Some("Run" | "Run all" | "Run diagnostics"))));
        for label in [
            "Text from Video",
            "Include required WAV",
            "Create a new version",
        ] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(label)),
                "Missing preview control {label}"
            );
        }
        // The preview values are distinct even if the real app runs another job.
        app.example_stages[3] = true;
        app.example_include_wav = true;
        app.example_force = true;
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.render(ctx));
        assert_eq!(app.stages_selected, [true, false, false, false, false]);
        assert!(!app.config.include_required_wav && !app.force);
        assert!(app.rx.is_none());
    }

    #[test]
    fn navigates_each_screen_through_accessibility_actions() {
        use egui::accesskit::{Action, ActionRequest};
        let mut app = App::empty(
            Config::default(),
            "config.toml".into(),
            "Fixture configuration".into(),
        );
        let context = egui::Context::default();
        context.enable_accesskit();
        let mut render = |events| {
            let result = context.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |context| app.render(context),
            );
            (result.platform_output.accesskit_update.unwrap(), app.tab)
        };
        let (initial_tree, _) = render(vec![]);
        let options = initial_tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Options"))
            .unwrap()
            .0;
        let (mut tree, _) = render(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target: options,
            data: None,
        })]);
        assert!(!tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Media Library")));
        for (index, name) in [
            "System Diagnostics",
            "Whisper Configuration",
            "Application Settings",
            "PhotoPrism Integration",
        ]
        .iter()
        .enumerate()
        {
            let target = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some(*name) && node.supports_action(Action::Click)
                })
                .unwrap_or_else(|| panic!("Missing accessible navigation control {name}"))
                .0;
            let action = |action| {
                egui::Event::AccessKitActionRequest(ActionRequest {
                    action,
                    target,
                    data: None,
                })
            };
            let (next, tab) = if index % 2 == 0 {
                render(vec![action(Action::Click)])
            } else {
                render(vec![action(Action::Focus)]);
                render(vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }])
            };
            assert_eq!(tab, index, "{name}");
            tree = next;
        }
    }
    #[test]
    fn renders_all_desktop_screens_without_network() {
        let mut app = App::empty(
            Config::default(),
            "config.toml".into(),
            "Fixture configuration".into(),
        );
        let context = egui::Context::default();
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            context.set_visuals(visuals);
            for size in [egui::vec2(820., 600.), egui::vec2(1440., 900.)] {
                for screen in 0_usize..9 {
                    app.examples_open = screen == 4;
                    app.options_open = screen >= 5;
                    app.stage_page = screen.min(3);
                    app.tab = screen.saturating_sub(5);
                    let frame = context.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            ..Default::default()
                        },
                        |context| app.render(context),
                    );
                    assert!(!frame.shapes.is_empty(), "screen {screen} at {size:?}");
                }
            }
        }
    }
}

impl App {
    fn start_evidence(&mut self) {
        if self.rx.is_some() {
            return;
        }
        let config = self.config.clone();
        let scope = self.evidence_scope;
        let query = self.evidence_query.clone();
        let key = self.evidence_key.clone();
        let anchor = self.evidence_anchor;
        let tracks = if key.is_some() {
            self.evidence_tracks
        } else {
            [true; 3]
        };
        let page = self.evidence_page;
        let (tx, rx) = mpsc::channel();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.active_job = Job::Load;
        self.rx = Some(rx);
        self.progress = ("Validating local evidence".into(), 0.);
        self.stage_progress = None;
        self.scan_count = None;
        self.evidence_status.clear();
        self.evidence_loaded = false;
        self.evidence.clear();
        thread::spawn(move || {
            let result = (|| -> Result<()> {
                let root = root(&config)?;
                let _lock = safety::lock_root(&root)?;
                let source =
                    safety::hash_bytes(&serde_json::to_vec(&(&config.source, &config.username))?);
                let media = index::load_scan(&root, &source)?;
                let (evidence, total) = index::search_evidence(
                    &root,
                    &media,
                    scope,
                    &query,
                    key.as_deref(),
                    anchor,
                    tracks,
                    page,
                    &cancel,
                    |n, total| {
                        let _ = tx.send(Msg::Progress(
                            format!("Checking/indexing evidence · {n}/{total} videos"),
                            if total == 0 {
                                0.
                            } else {
                                n as f32 / total as f32
                            },
                        ));
                    },
                )?;
                let _ = tx.send(Msg::Evidence(evidence, total));
                Ok(())
            })();
            if let Err(e) = &result {
                let _ = tx.send(Msg::EvidenceError(format!("{e:#}")));
            }
            let _ = tx.send(Msg::Done(result.is_ok()));
        });
    }
    fn show_evidence(&mut self, ui: &mut egui::Ui, busy: bool) {
        let mut run = false;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            if self.evidence_key.is_some() {
                if ui
                    .add_enabled(!busy, egui::Button::new("All videos"))
                    .clicked()
                {
                    self.evidence_key = None;
                    self.evidence_anchor = None;
                    self.evidence_query.clear();
                    self.evidence_page = 0;
                    run = true;
                }
                if self.evidence_anchor.is_some()
                    && ui
                        .add_enabled(!busy, egui::Button::new("Entire timeline"))
                        .clicked()
                {
                    self.evidence_anchor = None;
                    self.evidence_page = 0;
                    run = true;
                }
                if let Some(r) = self
                    .rows
                    .iter()
                    .find(|r| Some(&r.media.key) == self.evidence_key.as_ref())
                {
                    ui.strong(&r.media.relative);
                }
            } else if ui
                .add_enabled(
                    !busy && self.selected.len() == 1,
                    egui::Button::new("Selected video timeline"),
                )
                .clicked()
            {
                self.evidence_key = self.selected.iter().next().cloned();
                self.evidence_anchor = None;
                self.evidence_scope = index::Scope::All;
                self.evidence_tracks = [true; 3];
                self.evidence_query.clear();
                self.evidence_page = 0;
                run = true;
            }
            if ribbon::refresh(ui, !busy, "Refresh Evidence").clicked() {
                self.evidence_page = 0;
                run = true;
            }
        });
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.evidence_key.is_none() {
                    egui::ComboBox::from_id_salt("evidence-scope")
                        .selected_text(self.evidence_scope.label())
                        .show_ui(ui, |ui| {
                            for s in index::Scope::ALL {
                                changed |= ui
                                    .selectable_value(&mut self.evidence_scope, s, s.label())
                                    .changed();
                            }
                        });
                } else {
                    for (enabled, label) in
                        self.evidence_tracks
                            .iter_mut()
                            .zip(["On-screen text", "Speech", "Sound"])
                    {
                        if ui.checkbox(enabled, label).changed() {
                            changed = true;
                            run = true;
                        }
                    }
                }
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.evidence_query).hint_text("Search text"),
                );
                changed |= edit.changed();
                if ui.button("Search").clicked()
                    || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    self.evidence_page = 0;
                    run = true;
                }
            });
        });
        if changed {
            self.evidence_page = 0;
            self.evidence_loaded = false;
            self.evidence.clear();
            self.evidence_total = 0;
        }
        if self.evidence_loaded {
            ui.horizontal(|ui| {
                ui.label(format!("{} matches", self.evidence_total));
                if ui
                    .add_enabled(
                        !busy && self.evidence_page > 0,
                        egui::Button::new("Previous"),
                    )
                    .clicked()
                {
                    self.evidence_page -= 1;
                    run = true;
                }
                if ui
                    .add_enabled(
                        !busy
                            && (self.evidence_page + 1) * index::EVIDENCE_PAGE
                                < self.evidence_total,
                        egui::Button::new("Next"),
                    )
                    .clicked()
                {
                    self.evidence_page += 1;
                    run = true;
                }
            });
            if self.evidence_total == 0 {
                ui.label("No matching evidence.");
            }
        }
        if !self.evidence_status.is_empty() {
            ui.label(&self.evidence_status);
        }
        if self.evidence_key.is_some() {
            if let Some(t) = self.evidence_anchor {
                ui.label(format!("From {}", format_time_ms(t)));
            }
            ui.label("OCR times are sampled observations. Audio alignment is estimated from container metadata; WAV-relative times are not video positions.");
        }
        let mut target = None;
        egui::Grid::new("evidence-table")
            .num_columns(4)
            .striped(true)
            .show(ui, |ui| {
                for h in ["Video / source", "Source", "Time", "Text"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (n, e) in self.evidence.iter().enumerate() {
                    ui.push_id((e.key.as_str(), e.start, n), |ui| {
                        if ui
                            .add_enabled(!busy, egui::Button::new(&e.filename))
                            .on_hover_text("Open video timeline at this observation")
                            .clicked()
                        {
                            target = Some((
                                e.key.clone(),
                                if e.time_basis == "audio_relative" || e.source == "filename" {
                                    None
                                } else {
                                    Some(e.start)
                                },
                            ));
                        }
                        ui.label(e.label());
                        if e.source == "filename" {
                            ui.label("—");
                        } else {
                            let start = format_time_ms(e.start);
                            let end = format_time_ms(e.end);
                            let label = if e.source == "ocr_legacy" {
                                format!("Legacy sample {start}")
                            } else if matches!(e.source.as_str(), "ocr" | "ocr_alt") {
                                if start == end {
                                    format!("Observed {start}")
                                } else {
                                    format!("Observed {start} – {end}")
                                }
                            } else if e.time_basis == "audio_relative" {
                                format!("WAV {start} – {end}")
                            } else {
                                format!("~{start} – {end}")
                            };
                            let response = ui.label(label);
                            if let (Some(a), Some(b)) = (e.requested_start, e.requested_end) {
                                response.on_hover_text(format!(
                                    "Sample slots: {} – {} (decoded PTS shown above)",
                                    format_time_ms(a),
                                    format_time_ms(b)
                                ));
                            }
                        }
                        ui.label(&e.text);
                        ui.end_row();
                    });
                }
            });
        if let Some((key, start)) = target {
            self.evidence_key = Some(key);
            self.evidence_anchor = start;
            self.evidence_scope = index::Scope::All;
            self.evidence_tracks = [true; 3];
            self.evidence_query.clear();
            self.evidence_page = 0;
            run = true;
        }
        if run {
            self.start_evidence();
        }
    }
}
fn format_time_ms(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
