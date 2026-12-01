mod classification;
mod config;
mod index;
#[cfg(test)]
mod integration_tests;
mod journal;
mod library;
mod photoprism;
mod pipeline;
mod process;
mod review;
mod safety;
mod stream;
mod subtitles;
mod vision;
mod vlm;
mod wav;
mod webdav;
use anyhow::{ensure, Context, Result};
use config::Config;
use eframe::egui;
use pipeline::Stage;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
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
    date: Option<library::Date>,
    audio: bool,
    transcript: bool,
    tags: bool,
    category: Option<String>,
    vision_frames: Option<u64>,
    tag_names: Vec<String>,
    review: bool,
    no_audio: bool,
}
enum Msg {
    Check(Check),
    Library(Vec<Row>),
    MediaRow(Box<Row>),
    Status(String),
    Progress(String, f32),
    ScanCount(usize),
    BatchProgress {
        label: String,
        overall: f32,
        stage: f32,
    },
    BatchFinished(String),
    Done(bool),
}
#[derive(Clone, Copy)]
enum Job {
    Diagnose,
    Load,
    Scan,
    Audio,
    Transcript,
    Classify,
    All,
    Benchmark,
    VisionBenchmark,
    Vision,
    SyncPreview,
    RecoverScan,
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
    if !c.mounted_source.is_empty() {
        let s = Path::new(&c.mounted_source).canonicalize()?;
        ensure!(
            !root.starts_with(&s) && !s.starts_with(&root),
            "Source/output paths overlap"
        );
    }
    Ok(root)
}
fn rows(root: &Path, media: &[Media]) -> Vec<Row> {
    media.iter().map(|m| media_row(root, m)).collect()
}
fn media_row(root: &Path, m: &Media) -> Row {
    let a = pipeline::artifacts(root, m, Stage::Audio).unwrap_or_default();
    let t = pipeline::artifacts(root, m, Stage::Transcript).unwrap_or_default();
    let k = pipeline::artifacts(root, m, Stage::Classification).unwrap_or_default();
    let last = a.last().map(|x| x.artifact.id.as_str());
    let tr = t
        .iter()
        .rev()
        .find(|x| Some(x.artifact.parent.as_str()) == last);
    let vision = pipeline::artifacts(root, m, Stage::Vision).unwrap_or_default();
    let latest_vision = vision.last();
    let parent = tr
        .map(|x| x.artifact.id.as_str())
        .or(last)
        .or_else(|| latest_vision.map(|v| v.artifact.id.as_str()));
    let classification = k.iter().rev().find(|x| {
        Some(x.artifact.parent.as_str()) == parent
            && x.artifact.detail["vision_id"].as_str()
                == latest_vision.map(|v| v.artifact.id.as_str())
    });
    Row {
        media: m.clone(),
        date: library::filename_date(&m.relative),
        audio: !a.is_empty(),
        transcript: tr.is_some(),
        tags: classification.is_some(),
        vision_frames: latest_vision
            .and_then(|run| run.artifact.detail["frames_examined"].as_u64()),
        category: classification.map(|x| {
            x.artifact.detail["primary_category"]
                .as_str()
                .unwrap_or("Unknown")
                .into()
        }),
        tag_names: classification
            .and_then(|x| x.artifact.detail["tags"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str().map(str::to_owned))
            .collect(),
        review: tr.is_some_and(|x| x.artifact.detail["empty_requires_review"] == true),
        no_audio: a.is_empty() && journal::known_no_audio(root, m).unwrap_or(false),
    }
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
            process::MediaSandbox::default()
                .short(&c.native_helper, &["sound"], cancel)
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
            (move || {
                let client = reqwest::blocking::Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(15))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()?;
                let v: serde_json::Value = client
                    .get("http://127.0.0.1:11434/api/tags")
                    .send()?
                    .error_for_status()?
                    .json()?;
                ensure!(
                    v["models"].as_array().is_some_and(|a| a
                        .iter()
                        .any(|m| m["name"].as_str() == Some(c.ollama_model.as_str())
                            || m["model"].as_str() == Some(c.ollama_model.as_str()))),
                    "Model not installed; use ollama list and configure exact name"
                );
                Ok(
                    "Model advertised by local Ollama; generation tested during classification"
                        .into(),
                )
            })(),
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

fn worker(
    c: Config,
    job: Job,
    selected: HashSet<String>,
    force: bool,
    available: [bool; 3],
    tx: mpsc::Sender<Msg>,
    cancel: Arc<AtomicBool>,
) {
    let res = (|| -> Result<()> {
        if matches!(job, Job::Diagnose) {
            ensure!(
                diagnose(&c, &tx, &cancel),
                "One or more readiness checks failed"
            );
            return Ok(());
        }
        let root = root(&c)?;
        let _lock = safety::lock_root(&root)?;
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
            let _ = tx.send(Msg::Library(rows(&root, &old)));
            return Ok(());
        }
        let _ = tx.send(Msg::Progress("Connecting to WebDAV".into(), 0.));
        let dav = Dav::connect(&c, &cancel)?;
        dav.probe()?;
        let media = if matches!(job, Job::Scan | Job::RecoverScan) {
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
            index::save_scan(&root, &source_id, &fresh)?;
            status(
                &tx,
                if matches!(job, Job::RecoverScan) {
                    format!("Recovery scan: {} current files; prior comparison intentionally skipped; all old snapshots retained",fresh.len())
                } else {
                    format!("Scan: {n} new, {m} changed/unverified, {u} unchanged, {r} externally removed (outputs retained)")
                },
            );
            let _ = tx.send(Msg::Library(rows(&root, &fresh)));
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
            status(&tx, format!("Read-only API preview saved: {}", p.display()));
            return Ok(());
        }
        if matches!(job, Job::Vision) {
            ensure!(selected.len() == 1, "Select one video for vision analysis");
            let media = media
                .iter()
                .find(|m| selected.contains(&m.key))
                .context("Selection is stale; rescan and select again")?;
            let saved = vision::analyze(&c, &root, &dav, media, &cancel, force, |p, label| {
                let _ = tx.send(Msg::Progress(label.into(), p));
            })?;
            status(
                &tx,
                format!(
                    "Vision: {} · {} frames · {} · {} · {}",
                    media.relative,
                    saved.artifact.detail["frames_examined"],
                    if saved.artifact.detail["classifier_available"] == true {
                        "Objects analyzed"
                    } else {
                        "Object analysis unavailable"
                    },
                    if saved.artifact.detail["ocr_available"] == true {
                        "Text analyzed"
                    } else {
                        "Text recognition unavailable"
                    },
                    saved.path.join("vision.json").display()
                ),
            );
            report_vision_fallback(&tx, media, &saved);
            let _ = tx.send(Msg::MediaRow(Box::new(media_row(&root, media))));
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
        let stages = match job {
            Job::Scan => [
                (c.auto_audio, Stage::Audio),
                (c.auto_transcribe, Stage::Transcript),
                (c.auto_classify, Stage::Classification),
            ]
            .into_iter()
            .filter_map(|(yes, s)| yes.then_some(s))
            .collect::<Vec<_>>(),
            Job::Audio => vec![Stage::Audio],
            Job::Transcript => vec![Stage::Transcript],
            Job::Classify => vec![Stage::Classification],
            Job::All => vec![Stage::Audio, Stage::Transcript, Stage::Classification],
            _ => vec![],
        };
        ensure!(
            selected
                .iter()
                .all(|key| media.iter().any(|m| &m.key == key)),
            "Selection is stale; rescan and select again"
        );
        let stages = stages
            .into_iter()
            .filter(|s| {
                let n = match s {
                    Stage::Audio => 0,
                    Stage::Transcript => 1,
                    Stage::Classification => 2,
                    Stage::Vision => return false,
                };
                if !available[n] {
                    status(
                        &tx,
                        format!("{} blocked: diagnostics not passed", s.folder()),
                    );
                }
                available[n]
            })
            .collect::<Vec<_>>();
        if stages.is_empty() {
            return Ok(());
        }
        let batch: Vec<_> = media
            .iter()
            .filter(|m| selected.is_empty() || selected.contains(&m.key))
            .collect();
        let total = batch.len();
        let batch_start = Instant::now();
        let mut errors = 0;
        for (i, m) in batch.into_iter().enumerate() {
            safety::check_cancel(&cancel)?;
            let vision_only = stages.contains(&Stage::Classification)
                && (c.auto_vision || !pipeline::artifacts(&root, m, Stage::Vision)?.is_empty());
            let mut no_audio_for_file = false;
            if !force
                && m.reliable
                && c.mounted_source.is_empty()
                && journal::known_no_audio(&root, m)?
                && pipeline::artifacts(&root, m, Stage::Audio)?.is_empty()
            {
                status(
                    &tx,
                    format!(
                        "{} · no audio stream previously verified; force to recheck",
                        m.relative
                    ),
                );
                if !vision_only {
                    continue;
                }
                no_audio_for_file = true;
            }
            for (phase, s) in stages.iter().enumerate() {
                safety::check_cancel(&cancel)?;
                if no_audio_for_file && matches!(s, Stage::Audio | Stage::Transcript) {
                    continue;
                }
                let attempt = journal::Attempt::begin(&root, m, s.folder(), force)?;
                let progress = |n: f32, desc: &str| {
                    let within_file = (phase as f32 + n.clamp(0., 1.)) / stages.len() as f32;
                    let overall = (i as f32 + within_file) / total as f32;
                    let eta = if i == 0 {
                        String::new()
                    } else {
                        let rate = batch_start.elapsed().as_secs_f64() / i as f64;
                        let minutes = (rate * (total as f64 - i as f64 - f64::from(within_file))
                            / 60.)
                            .ceil() as u64;
                        format!(" · ~{minutes} min left")
                    };
                    let _ = tx.send(Msg::BatchProgress {
                        label: format!(
                            "Video {} of {} · {} · {desc}{eta}",
                            i + 1,
                            total,
                            m.relative
                        ),
                        overall,
                        stage: n.clamp(0., 1.),
                    });
                };
                progress(0., s.folder());
                let result = dav.verify(m).and_then(|_| match s {
                    Stage::Audio => pipeline::audio(&c, &root, &dav, m, force, &cancel, progress),
                    Stage::Transcript => {
                        pipeline::transcript(&c, &root, m, force, &cancel, progress)
                    }
                    Stage::Vision => anyhow::bail!("Vision runs as a selected-video job"),
                    Stage::Classification => {
                        if c.auto_vision {
                            let saved =
                                vision::analyze(&c, &root, &dav, m, &cancel, force, |n, label| {
                                    progress(n * 0.45, label)
                                })?;
                            report_vision_fallback(&tx, m, &saved);
                        }
                        pipeline::classify(&c, &root, m, force, &cancel, |n, label| {
                            progress(if c.auto_vision { 0.45 + n * 0.55 } else { n }, label)
                        })
                    }
                });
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
                attempt.finish(state, &detail)?;
                let logdir = safety::dir(&root, Path::new("logs"))?;
                safety::json_new(
                    &logdir.join(format!("{}.json", safety::id())),
                    &serde_json::json!({"media":m,"stage":s.folder(),"success":success,"detail":detail}),
                )?;
                status(&tx, format!("{} · {} · {}", m.relative, s.folder(), detail));
                let _ = tx.send(Msg::MediaRow(Box::new(media_row(&root, m))));
                if !success {
                    if no_audio && vision_only {
                        no_audio_for_file = true;
                        continue;
                    }
                    if !no_audio {
                        errors += 1;
                    }
                    break;
                }
                progress(1., "Validated");
            }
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
    tab: usize,
    whisper_tab: usize,
    checks: Vec<Check>,
    rows: Vec<Row>,
    selected: HashSet<String>,
    logs: Vec<String>,
    rx: Option<mpsc::Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    progress: (String, f32),
    stage_progress: Option<f32>,
    scan_count: Option<usize>,
    batch_summary: Option<String>,
    force: bool,
    ready: bool,
    last_scan: Instant,
    active_job: Job,
    stage_ready: [bool; 3],
    search: library::Search,
    library_page: usize,
    review_media: Option<Media>,
    review_id: String,
    review_labels: String,
    review_note: String,
    review_status: String,
    review_music: Option<Vec<pipeline::MusicWindow>>,
    review_category: String,
    approved_category: String,
    review_semantic_status: String,
    review_sf_status: Option<bool>,
    review_sf_basis: Option<String>,
    category_filter: String,
    tag_filter: String,
}
impl App {
    fn new() -> Self {
        let p = std::env::args().nth(1).unwrap_or("config.toml".into());
        let (config, log) = match fs::read_to_string(&p) {
            Ok(s) => match toml::from_str(&s) {
                Ok(c) => (c, format!("Loaded {p}")),
                Err(e) => (
                    Config::default(),
                    format!("Invalid config: {e}; correct settings before processing"),
                ),
            },
            Err(e) => (Config::default(), format!("Configuration not loaded: {e}")),
        };
        let mut a = Self {
            config,
            config_path: p,
            save_path: format!("config-{}.toml", safety::id()),
            tab: 0,
            whisper_tab: 0,
            checks: vec![],
            rows: vec![],
            selected: HashSet::new(),
            logs: vec![log],
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: (String::new(), 0.),
            stage_progress: None,
            scan_count: None,
            batch_summary: None,
            force: false,
            ready: false,
            last_scan: Instant::now(),
            active_job: Job::Diagnose,
            stage_ready: [false; 3],
            search: library::Search::default(),
            library_page: 0,
            review_media: None,
            review_id: String::new(),
            review_labels: String::new(),
            review_note: String::new(),
            review_status: String::new(),
            review_music: None,
            review_category: String::new(),
            approved_category: String::new(),
            review_semantic_status: String::new(),
            review_sf_status: None,
            review_sf_basis: None,
            category_filter: String::new(),
            tag_filter: String::new(),
        };
        a.start(Job::Diagnose);
        a
    }
    fn start(&mut self, j: Job) {
        if self.rx.is_some() {
            return;
        }
        self.review_media = None;
        self.progress = ("Starting job".into(), 0.);
        self.stage_progress = None;
        self.scan_count = None;
        self.batch_summary = None;
        if matches!(j, Job::Diagnose) {
            self.ready = false;
            self.stage_ready = [false; 3];
            self.checks.clear();
        }
        if matches!(j, Job::Scan | Job::RecoverScan) {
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
        let selected = if matches!(j, Job::Scan | Job::RecoverScan) {
            HashSet::new()
        } else {
            self.selected.clone()
        };
        let force = self.force && !matches!(j, Job::Scan | Job::RecoverScan);
        self.active_job = j;
        let available = self.stage_ready;
        thread::spawn(move || worker(c, j, selected, force, available, tx, cancel));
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
                    Ok(Msg::BatchProgress {
                        label,
                        overall,
                        stage,
                    }) => {
                        self.progress = (label, overall);
                        self.scan_count = None;
                        self.stage_progress = Some(stage);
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
                        && (self.config.ollama_model.is_empty() || passed("Local Ollama model")),
                ];
                if self.ready {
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
        let matching_selected = filtered
            .iter()
            .filter(|r| self.selected.contains(&r.media.key))
            .count();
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
            let hidden = self.selected.len().saturating_sub(matching_selected);
            if hidden > 0 {
                ui.label(format!("{hidden} selected outside these filters"));
            }
        });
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
                "WAV",
                "TXT/SRT",
                "Classification",
                "Category",
                "Tags",
                "Vision frames",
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
                ui.label(if r.tags { "Review" } else { "Pending" });
                ui.label(r.category.as_deref().unwrap_or("Pending"));
                ui.label(r.tag_names.join(", "));
                ui.label(
                    r.vision_frames
                        .map(|count| count.to_string())
                        .unwrap_or_else(|| "—".into()),
                );
                ui.end_row();
            }
        });
    }
}
impl App {
    fn show_classification_review(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.heading("Classification review");
        if ui
            .add_enabled(
                !busy && self.ready && self.selected.len() == 1,
                egui::Button::new("Load selected classification"),
            )
            .clicked()
        {
            self.review_media = None;
            if let Some(media) = self
                .rows
                .iter()
                .find(|r| self.selected.contains(&r.media.key))
                .map(|r| r.media.clone())
            {
                let cancel = AtomicBool::new(false);
                match root(&self.config).and_then(|root| review::inspect(&root, &media, &cancel)) {
                    Ok(review) => {
                        self.review_id = review.id;
                        self.review_labels = review
                            .tags
                            .iter()
                            .map(|tag| tag.label.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        self.review_note = review
                            .tags
                            .iter()
                            .map(|tag| {
                                format!(
                                    "{}: {} (confidence {:?})",
                                    tag.label, tag.evidence, tag.confidence
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        self.review_music = review.music;
                        self.approved_category = review.category.clone();
                        self.review_category = review.category;
                        self.review_semantic_status = review.semantic_status;
                        self.review_sf_status = review.sf_status;
                        self.review_sf_basis = review.sf_basis;
                        self.review_media = Some(media);
                        self.review_status.clear();
                    }
                    Err(error) => self.review_status = format!("{error:#}"),
                }
            }
        }
        if let Some(media) = &self.review_media {
            ui.label(&media.relative);
            ui.label(format!("Category: {}", self.review_category));
            ui.label(format!(
                "Semantic analysis: {}",
                self.review_semantic_status
            ));
            let format = match self.review_sf_status {
                Some(true) => "Short form",
                Some(false) => "Non-short form",
                None => "Format unknown",
            };
            let badge = ui.label(format);
            if let Some(basis) = &self.review_sf_basis {
                badge.on_hover_text(basis);
            }
            match &self.review_music {
                Some(windows) if windows.is_empty() => {
                    ui.label("No music detected above the confidence threshold.");
                }
                Some(windows) => {
                    ui.label(format!(
                        "Music first detected near {:.1} s.",
                        windows[0].start
                    ));
                    ui.collapsing(
                        format!("Music detected · {} approximate intervals", windows.len()),
                        |ui| {
                            ui.label("Times come from overlapping audio windows.");
                            egui::ScrollArea::vertical()
                                .id_salt("music-windows")
                                .max_height(180.)
                                .show_rows(
                                    ui,
                                    ui.text_style_height(&egui::TextStyle::Body),
                                    windows.len(),
                                    |ui, range| {
                                        for window in &windows[range] {
                                            ui.label(format!(
                                                "{:.1}–{:.1} s · {:.0}% peak confidence",
                                                window.start,
                                                window.end,
                                                window.peak_confidence * 100.
                                            ));
                                        }
                                    },
                                );
                        },
                    );
                }
                None => {
                    ui.label("This classification has no sound analysis.");
                }
            }
            if self
                .review_music
                .as_ref()
                .is_some_and(|windows| windows.iter().any(|w| w.evidence_count >= 2))
                && ui
                    .add_enabled(
                        !busy && self.ready,
                        egui::Button::new("Save / show transcript with [music]"),
                    )
                    .clicked()
            {
                self.review_status = match root(&self.config).and_then(|root| {
                    review::export_music_transcript(
                        &root,
                        media,
                        &self.review_id,
                        &AtomicBool::new(false),
                    )
                }) {
                    Ok(path) => format!("Transcript with music markers: {}", path.display()),
                    Err(error) => format!("{error:#}"),
                };
            }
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
            ui.label("Evidence and review notes");
            ui.text_edit_multiline(&mut self.review_note);
            if ui
                .add_enabled(
                    !busy && self.ready,
                    egui::Button::new("Save new local review"),
                )
                .clicked()
            {
                self.review_status = match root(&self.config).and_then(|root| {
                    review::save_category(
                        &root,
                        media,
                        &self.review_id,
                        Some(&self.approved_category),
                        &self.review_labels,
                        &self.review_note,
                        &AtomicBool::new(false),
                    )
                }) {
                    Ok(path) => format!("Review saved: {}", path.display()),
                    Err(error) => format!("{error:#}"),
                };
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
                "Audio: {} · Transcription setup: {} · Classification: {}",
                state(self.stage_ready[0]),
                state(self.stage_ready[1]),
                state(self.stage_ready[2])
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
            ui.horizontal_wrapped(|ui| {
                ui.label(if diagnosing {
                    "Checking readiness"
                } else if self.ready {
                    "Source and output ready"
                } else {
                    "Source/output readiness not verified"
                });
                if ui
                    .add_enabled(!busy, egui::Button::new("Run diagnostics"))
                    .clicked()
                {
                    self.start(Job::Diagnose);
                }
                if ui
                    .add_enabled(busy, egui::Button::new("Cancel active job"))
                    .clicked()
                {
                    self.cancel.store(true, Ordering::Relaxed);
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
        egui::SidePanel::left("navigation")
            .default_width(190.)
            .show(ctx, |ui| {
                for (i, name) in [
                    "System Diagnostics",
                    "Media Library",
                    "Whisper Configuration",
                    "Application Settings",
                    "Activity & Logs",
                    "Classification Review",
                    "PhotoPrism Integration",
                ]
                .iter()
                .enumerate()
                {
                    ui.selectable_value(&mut self.tab, i, *name);
                }
                ui.separator();
            });
        egui::CentralPanel::default().show(ctx,|ui|{egui::ScrollArea::vertical().show(ui,|ui|{match self.tab{0=>self.show_diagnostics(ui,diagnosing),1=>{ui.heading("Media library");ui.horizontal_wrapped(|ui|{for (name,j) in [("Scan network",Job::Scan),("Recover scan (ignore old snapshot)",Job::RecoverScan),("Extract WAV",Job::Audio),("Transcribe",Job::Transcript),("Classify",Job::Classify),("Run all stages",Job::All),("Benchmark Whisper",Job::Benchmark),("Benchmark vision",Job::VisionBenchmark),("Analyze frames",Job::Vision)]{if ui.add_enabled(!busy&&self.ready&&match j{Job::Audio=>self.stage_ready[0],Job::Transcript=>self.stage_ready[1],Job::Classify=>self.stage_ready[2],Job::All=>self.stage_ready.iter().any(|x|*x),Job::Benchmark=>self.stage_ready[1]&&self.selected.len()==1,Job::Vision=>self.selected.len()==1,Job::VisionBenchmark=>self.selected.len()==1&&self.config.vision_model.configured(),_=>true},egui::Button::new(name)).clicked(){self.start(j);}}});ui.checkbox(&mut self.force,"Create a new version");ui.label("With no selection, processing applies to every discovered video.");ui.horizontal(|ui|{ui.label("Search");if ui.text_edit_singleline(&mut self.search.text).changed(){self.library_page=0;}
if ui.button("Clear selection").clicked(){self.selected.clear();}ui.label(format!("{} selected",self.selected.len()));});self.show_library_page(ui,busy);},2=>{ui.heading("Whisper configuration");let old=serde_json::to_vec(&self.config).ok();ui.add_enabled_ui(!busy,|ui|whisper_ui(ui,&mut self.config,&mut self.whisper_tab));if old!=serde_json::to_vec(&self.config).ok(){self.ready=false;self.stage_ready=[false;3];self.rows.clear();self.selected.clear();self.review_media=None;}},3=>{ui.heading("Application settings");let old=serde_json::to_vec(&self.config).ok();ui.add_enabled_ui(!busy,|ui|{let c=&mut self.config;field(ui,"WebDAV folder URL",&mut c.source,"Use the originals URL or a subfolder; no embedded credentials.");field(ui,"Username",&mut c.username,"Read-only WebDAV account recommended.");toggle(ui,"Use cached Internet password",&mut c.use_internet_keychain,"Match the WebDAV host, port, protocol, path, and account in macOS Keychain.");if !c.use_internet_keychain{field(ui,"Keychain service",&mut c.keychain_service,"Generic password item name, matching account in Keychain Access.");}toggle(ui,"Allow HTTP",&mut c.allow_http,"Only for trusted LAN; HTTP does not encrypt credentials or files.");field(ui,"Mounted source root",&mut c.mounted_source,"Optional direct network-mounted folder matching WebDAV root; blank uses retained HTTP download cache.");toggle(ui,"Direct WebDAV range streaming",&mut c.direct_stream,"Experimental; requires strong ETag, byte ranges and exact Content-Length. Blank mount required. No fallback.");field(ui,"Output root",&mut c.output,"Existing separate absolute local folder.");field(ui,"FFmpeg",&mut c.ffmpeg,"Executable path or PATH name.");field(ui,"FFprobe",&mut c.ffprobe,"Executable path or PATH name.");field(ui,"Whisper CLI",&mut c.whisper,"Executable path or PATH name.");field(ui,"Native helper",&mut c.native_helper,"Compiled Swift Metal and SoundAnalysis helper.");field(ui,"Diagnostic fixture",&mut c.fixture,"Bundled 2-second silent WAV.");number(ui,"Minimum free GiB",&mut c.min_free_gib,"Reserve space, no automatic cleanup.");toggle(ui,"Apple SoundAnalysis",&mut c.sound,"On-device audio event recognition.");field(ui,"Ollama model",&mut c.ollama_model,"Optional exact installed local model name; blank disables semantic analysis.");toggle(ui,"Automatic scan",&mut c.auto_scan,"While app is open and readiness verified.");number(ui,"Scan interval (minutes)",&mut c.scan_minutes,"Minimum one minute.");number(ui,"Benchmark seconds",&mut c.benchmark_seconds,"Benchmark first 1–600 seconds of selected validated WAV; output never replaces full transcript.");toggle(ui,"Auto-extract WAV",&mut c.auto_audio,"Process discovered or changed media after a scan.");toggle(ui,"Auto-transcribe",&mut c.auto_transcribe,"Transcribe validated audio after scan.");toggle(ui,"Auto-classify",&mut c.auto_classify,"Classify validated media after scan.");vision_settings_ui(ui,c);ui.separator();ui.label(format!("Loaded: {}",self.config_path));field(ui,"Save new config",&mut self.save_path,"Existing configs are never overwritten. Pass the new file path at launch.");if ui.button("Save configuration as new file").clicked(){let r=toml::to_string_pretty(&self.config).map_err(anyhow::Error::from).and_then(|s|safety::write_new(Path::new(&self.save_path),s.as_bytes()));self.logs.push(match r{Ok(())=>format!("Saved {}",self.save_path),Err(e)=>format!("Save failed: {e:#}")});}});if old!=serde_json::to_vec(&self.config).ok(){self.ready=false;self.stage_ready=[false;3];self.rows.clear();self.selected.clear();self.review_media=None;}},4=>{ui.heading("Activity");for s in self.logs.iter().rev(){ui.label(s);ui.separator();}},5=>self.show_classification_review(ui,busy),_=>{ui.heading("PhotoPrism integration");ui.label("Select one video with an approved local review. Use a separate read-only API token from Keychain.");let old=serde_json::to_vec(&self.config).ok();ui.add_enabled_ui(!busy,|ui|{field(ui,"PhotoPrism API base URL",&mut self.config.api_base,"HTTPS, same origin as WebDAV, ending /api/v1/; blank disables preview.");field(ui,"API Keychain service",&mut self.config.api_keychain_service,"Separate read-scoped bearer token, same account name as configured username.");field(ui,"Originals folder prefix",&mut self.config.api_originals_prefix,"Relative path from PhotoPrism originals to the scanned WebDAV folder; blank for full originals root.");});if old!=serde_json::to_vec(&self.config).ok(){self.ready=false;self.stage_ready=[false;3];self.rows.clear();self.selected.clear();}let api_ready=self.checks.iter().any(|c|c.label=="PhotoPrism read-only API"&&c.ok);if ui.add_enabled(!busy&&self.ready&&api_ready&&self.selected.len()==1,egui::Button::new("Verify selected record and save preview")).clicked(){self.start(Job::SyncPreview);}ui.label("Preview saves a local comparison.");}}});});
    }
}
fn vision_settings_ui(ui: &mut egui::Ui, c: &mut Config) {
    ui.separator();
    ui.label("Vision");
    toggle(
        ui,
        "Analyze frames during classification",
        &mut c.auto_vision,
        "Samples video frames before classifying.",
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
    field(
        ui,
        "Local vision server",
        &mut c.vision_model.server,
        "llama-server executable. Leave all three model fields blank to use Apple Vision only.",
    );
    field(
        ui,
        "Vision model GGUF",
        &mut c.vision_model.weights,
        "Absolute path to local weights.",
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
        "PhotoPrism Organizer",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([1250., 850.]),
            ..Default::default()
        },
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}
