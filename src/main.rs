//! Application state, desktop UI, diagnostics, and worker orchestration. Blocking network and media operations belong on workers; stage results are committed independently.

mod annotations;
mod classification;
mod config;
mod dav_transport;
mod examples;
mod index;
#[cfg(test)]
mod integration_tests;
mod inventory;
mod journal;
mod library;
mod native_preview;
mod ocr;
mod ocr_policy;
mod photoprism;
mod pipeline;
mod player;
mod process;
mod queue;
mod reuse_preview;
mod review;
mod ribbon;
mod safety;
mod search_preferences;
mod sound;
mod stage_plan;
mod still_ocr;
mod storage_observation;
mod storage_plan;
mod storage_pool;
mod stream;
mod subtitles;
mod thermal;
mod transcript_format;
mod transcript_verification;
mod ui;
mod vision;
mod vlm;
mod waiting;
mod waiting_ui;
mod wav;
mod webdav;
mod whisper_settings;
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
    output_root: PathBuf,
    compatible: [bool; 5],
    stage_paths: [Option<PathBuf>; 5],
    observed_stage_bytes: [Option<u64>; 5],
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
    audio_duration: Option<f64>,
    video_duration: Option<f64>,
    storage_probe: Option<storage_plan::Probe>,
    no_audio: bool,
}
impl Row {
    fn discovered(media: Media) -> Self {
        Self {
            date: library::filename_date(&media.relative),
            media,
            output_root: PathBuf::new(),
            compatible: [false; 5],
            stage_paths: Default::default(),
            observed_stage_bytes: [None; 5],
            audio: false,
            transcript: false,
            tags: false,
            category: None,
            vision_frames: None,
            ocr_samples: None,
            legacy_ocr_samples: None,
            tag_names: Vec::new(),
            review: false,
            approval: None,
            duration: None,
            audio_duration: None,
            video_duration: None,
            storage_probe: None,
            no_audio: false,
        }
    }
    // A legacy OCR export remains searchable, but does not satisfy the new
    // independent OCR stage. A verified silent video has no WAV/speech work.
    fn saved_stages(&self) -> [bool; 5] {
        if self.media.is_still() {
            return [
                true,
                true,
                true,
                self.compatible[3] && self.ocr_samples.is_some(),
                self.compatible[4] && self.tags,
            ];
        }
        [
            self.compatible[0] || self.no_audio,
            self.compatible[1] || self.no_audio,
            self.compatible[2],
            self.compatible[3] && self.ocr_samples.is_some_and(|(ok, total)| ok == total),
            self.compatible[4],
        ]
    }
    fn stage_status(&self, index: usize) -> &'static str {
        let stage = RUNNABLE_STAGES[index].0;
        if !stage.applies_to(self.media.kind) || (self.no_audio && index < 2) {
            return "N/A";
        }
        if index == 1 && self.review {
            return "Review";
        }
        if index == 3 && self.ocr_samples.is_none() && self.legacy_ocr_samples.is_some() {
            return "Legacy";
        }
        if self.stage_paths[index].is_none() {
            return "Pending";
        }
        if self.saved_stages()[index] {
            "Done"
        } else {
            "Saved"
        }
    }
    fn processing(&self) -> library::Processing {
        if self.media.is_still() {
            return if self.saved_stages().iter().all(|x| *x) {
                library::Processing::Complete
            } else if self.ocr_samples.is_some() || self.tags {
                library::Processing::Partial
            } else {
                library::Processing::Unprocessed
            };
        }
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
    StorageCapacity {
        output: String,
        free: u64,
    },
    StorageBound(safety::OutputIdentity),
    PoolCapacity(Vec<(String, Result<u64, String>)>),
    StorageProbe(String, String, storage_plan::Probe),
    Library(Vec<Row>),
    MediaRow(Box<Row>),
    ReviewLoaded(Box<(Media, review::ClassificationReview)>),
    ReviewStatus(String),
    PlaybackStatus(String),
    Evidence(Vec<index::Evidence>, usize),
    EvidenceError(String),
    SearchPreferences(Result<search_preferences::Preferences, String>),
    Thumbnail(String, String, Vec<u8>),
    NativePreview(String, String, PathBuf, Option<u64>, serde_json::Value),
    AnnotationSaved,
    SyncPreview(Box<serde_json::Value>),
    Status(String),
    Progress(String, f32),
    ScanCount(usize),
    PlanSaved(HashSet<String>),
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
    RetryState(Result<usize, String>),
    Done(bool),
}
enum ReviewAction {
    Load,
    SaveTranscriptEdit {
        id: String,
        srt: String,
    },
    VerifyTranscript {
        id: String,
        range: Option<(u64, u64)>,
    },
    AcceptTranscriptRange {
        id: String,
        attempt: usize,
    },
    Approve {
        id: String,
        ocr_id: Option<String>,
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
    (Stage::Ocr, "Text from Video / Images"),
    (Stage::Classification, "Classify"),
];

fn selected_stages(selected: [bool; 5]) -> Vec<Stage> {
    let mut stages: Vec<_> = RUNNABLE_STAGES
        .into_iter()
        .zip(selected)
        .filter_map(|((stage, _), checked)| checked.then_some(stage))
        .collect();
    stage_plan::canonicalize(&mut stages);
    stages
}

#[derive(Clone, Copy)]
enum Job {
    Diagnose,
    CheckWhisper,
    BindStorage,
    EstimateStorage,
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
    let _ = tx.send(Msg::Status(journal::redact_detail(&s.into())));
}

fn report_retry_state(c: &Config, tx: &mpsc::Sender<Msg>) {
    let result = (|| -> Result<usize> {
        let (volumes, _) = storage_pool::connected(c);
        let source = safety::hash_bytes(&serde_json::to_vec(&(&c.source, &c.username))?);
        let media = index::load_pool_scan(volumes.iter().map(|v| v.root.as_path()), &source)?;
        let (_, batch) = queue::resume_pool(&volumes, c, &media)?;
        Ok(batch.items().len())
    })();
    let _ = tx.send(Msg::RetryState(
        result.map_err(|error| format!("{error:#}")),
    ));
}
fn report_pool(
    tx: &mpsc::Sender<Msg>,
    volumes: &[storage_pool::Volume],
    unavailable: &[(String, String)],
) {
    let statuses = volumes
        .iter()
        .map(|v| (v.config.output.clone(), Ok(v.free)))
        .chain(
            unavailable
                .iter()
                .map(|(path, error)| (path.clone(), Err(error.clone()))),
        )
        .collect();
    let _ = tx.send(Msg::PoolCapacity(statuses));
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
fn unbound_root(c: &Config) -> Result<PathBuf> {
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
fn root(c: &Config) -> Result<PathBuf> {
    let root = unbound_root(c)?;
    safety::require_binding(&root, c.output_require_smb, c.output_identity.as_ref())?;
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
        let _lock = safety::lock_configured_root(&root, c)?;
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
    volumes: &[storage_pool::Volume],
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
        result.push(best_media_row(c, volumes, m, &profiles, cancel)?);
    }
    Ok(result)
}
fn best_media_row(
    c: &Config,
    volumes: &[storage_pool::Volume],
    m: &Media,
    profiles: &reuse_preview::Profiles,
    cancel: &AtomicBool,
) -> Result<Row> {
    let mut best: Option<Row> = None;
    for volume in volumes {
        crate::root(&volume.config)?;
        let candidate = media_row(c, &volume.root, m, profiles, cancel)?;
        let score = |row: &Row| {
            let saved = row.stage_paths.iter().flatten().count();
            let newest = row
                .stage_paths
                .iter()
                .flatten()
                .filter_map(|path| {
                    fs::metadata(path.join("manifest.json"))
                        .ok()?
                        .modified()
                        .ok()
                })
                .max();
            (
                row.saved_stages().iter().filter(|&&value| value).count(),
                saved,
                newest,
            )
        };
        if best
            .as_ref()
            .is_none_or(|previous| score(&candidate) > score(previous))
        {
            best = Some(candidate);
        }
    }
    best.context("No connected output folder")
}

fn media_row(
    c: &Config,
    root: &Path,
    m: &Media,
    profiles: &reuse_preview::Profiles,
    cancel: &AtomicBool,
) -> Result<Row> {
    if m.is_still() {
        let saved = pipeline::latest(root, m, Stage::Ocr, None, None, cancel)?;
        let classification = pipeline::latest(root, m, Stage::Classification, None, None, cancel)?;
        let mut compatible = [false; 5];
        if let Ok(preview) = reuse_preview::evaluate_status(
            c,
            root,
            m,
            &[Stage::Ocr, Stage::Classification],
            profiles,
            cancel,
            &[
                (Stage::Ocr, saved.as_ref()),
                (Stage::Classification, classification.as_ref()),
            ],
        ) {
            for (stage, _, decision) in preview.stages {
                if matches!(decision, reuse_preview::Decision::Reuse(_)) {
                    compatible[if stage == Stage::Ocr { 3 } else { 4 }] = true;
                }
            }
        }
        safety::check_cancel(cancel)?;
        let decision = review::history(root, m)?.into_iter().find(|record| {
            review::matches_source(
                record,
                m,
                classification.as_ref().map(|r| r.artifact.id.as_str()),
                saved.as_ref().map(|r| r.artifact.id.as_str()),
            )
        });
        let approved = decision.as_ref().filter(|r| r.approved);
        return Ok(Row {
            media: m.clone(),
            output_root: root.to_owned(),
            compatible,
            observed_stage_bytes: [
                None,
                None,
                None,
                saved.as_ref().and_then(storage_plan::observed_stage_bytes),
                classification
                    .as_ref()
                    .and_then(storage_plan::observed_stage_bytes),
            ],
            stage_paths: [
                None,
                None,
                None,
                saved.as_ref().map(|r| r.path.clone()),
                classification.as_ref().map(|r| r.path.clone()),
            ],
            date: library::filename_date(&m.relative),
            audio: false,
            transcript: false,
            tags: classification.is_some(),
            category: approved
                .and_then(|r| r.category.clone())
                .or_else(|| classification.as_ref().map(|_| "Unknown".into())),
            vision_frames: None,
            ocr_samples: saved.as_ref().map(|_| (1, 1)),
            legacy_ocr_samples: None,
            tag_names: approved.map(|r| r.labels.clone()).unwrap_or_else(|| {
                classification
                    .as_ref()
                    .and_then(|run| run.artifact.detail["tags"].as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|tag| tag.as_str().map(str::to_owned))
                    .collect()
            }),
            review: false,
            approval: decision.map(|r| r.approved),
            duration: None,
            audio_duration: None,
            video_duration: None,
            storage_probe: None,
            no_audio: false,
        });
    }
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
    let decision = if classification.is_some() || ocr.is_some() {
        review::history(root, m).ok().and_then(|records| {
            records.into_iter().find(|record| {
                review::matches_source(
                    record,
                    m,
                    classification.map(|run| run.artifact.id.as_str()),
                    ocr.as_ref().map(|run| run.artifact.id.as_str()),
                )
            })
        })
    } else {
        None
    };
    let approved = decision.as_ref().filter(|r| r.approved);
    let mut compatible = [false; 5];
    let stages = RUNNABLE_STAGES.map(|(stage, _)| stage);
    // Share the runs already validated for the row. Classification's preview
    // still checks the latest parent lineage used by actual execution.
    if let Ok(preview) = reuse_preview::evaluate_status(
        c,
        root,
        m,
        &stages,
        profiles,
        cancel,
        &[
            (Stage::Audio, audio.as_ref()),
            (Stage::Transcript, tr),
            (Stage::Vision, latest_vision),
            (Stage::Ocr, ocr.as_ref()),
        ],
    ) {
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
        output_root: root.to_owned(),
        compatible,
        observed_stage_bytes: [
            audio.as_ref(),
            tr,
            latest_vision,
            ocr.as_ref(),
            classification,
        ]
        .map(|run| run.and_then(storage_plan::observed_stage_bytes)),
        stage_paths: [
            audio.as_ref().map(|r| r.path.clone()),
            tr.map(|r| r.path.clone()),
            latest_vision.map(|r| r.path.clone()),
            ocr.as_ref().or(legacy.as_ref()).map(|r| r.path.clone()),
            classification.map(|r| r.path.clone()),
        ],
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
        audio_duration: audio.as_ref().map(|item| item.artifact.duration),
        video_duration: ocr
            .as_ref()
            .or(latest_vision)
            .or(legacy.as_ref())
            .map(|item| item.artifact.duration),
        storage_probe: None,
        review: tr.is_some_and(|x| {
            x.artifact.detail["empty_requires_review"] == true
                || x.artifact.detail["verification_requires_review"] == true
        }),
        no_audio: audio.is_none()
            && m.reliable
            && journal::known_no_audio(root, m).unwrap_or(false),
    })
}
fn vision_ocr_readiness(c: &Config, cancel: &AtomicBool) -> Result<String> {
    let sandbox = process::MediaSandbox::default();
    let profile = sandbox.short(&c.native_helper, &["ocr-profile"], cancel)?;
    let profile: serde_json::Value = serde_json::from_str(&profile.stdout)?;
    let revision = profile["revision"]
        .as_u64()
        .filter(|n| *n > 0)
        .context("Invalid Vision OCR revision")?;
    ensure!(
        profile["raw_frame_protocol"].as_u64() == Some(2),
        "Rebuild the native helper for streaming OCR protocol 2"
    );
    let smoke = sandbox.short(&c.native_helper, &["ocr-smoke"], cancel);
    #[cfg(target_os = "macos")]
    let smoke = smoke.or_else(|error| {
        safety::check_cancel(cancel)?;
        let bundled = bundle_resources(std::env::current_exe().ok().as_deref())
            .map(|resources| resources.join(&Config::default().native_helper));
        let helper = safety::resolve_executable(&c.native_helper)?;
        if bundled.and_then(|path| path.canonicalize().ok()).as_ref() != Some(&helper) {
            return Err(error.context("Synthetic cache warmup requires the bundled helper"));
        }
        process::warm_synthetic_ocr(&helper, cancel)
            .with_context(|| format!("Strict Vision OCR smoke failed: {error:#}"))?;
        sandbox.short(&c.native_helper, &["ocr-smoke"], cancel)
    });
    let smoke: serde_json::Value = serde_json::from_str(&smoke?.stdout)?;
    ensure!(
        smoke["recognized"] == true
            && smoke["revision"].as_u64() == Some(revision)
            && smoke["lines"].as_u64().is_some_and(|count| count > 0),
        "Vision OCR failed the in-memory text recognition check"
    );
    Ok(format!("Text recognition verified · revision {revision}"))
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
    check(
        tx,
        "FFplay (optional playback)",
        player::resolve_ffplay(c).map(|path| path.display().to_string()),
    );
    ok &= check(
        tx,
        "Output and free space",
        (move || {
            let (volumes, unavailable) = storage_pool::connected(c);
            report_pool(tx, &volumes, &unavailable);
            for (path, error) in &unavailable {
                status(tx, format!("Storage unavailable: {path} · {error}"));
            }
            for volume in &volumes {
                status(
                    tx,
                    format!(
                        "Storage: {} · {} available",
                        volume.root.display(),
                        library::source_size(u128::from(volume.free))
                    ),
                );
            }
            if volumes.is_empty() {
                anyhow::bail!(
                    "No verified output folder. {}",
                    unavailable
                        .iter()
                        .map(|(path, error)| format!("{path}: {error}"))
                        .collect::<Vec<_>>()
                        .join("; ")
                );
            }
            let destination = storage_pool::control(c, &volumes)?;
            let r = destination.root;
            let _lock = safety::lock_configured_root(&r, &destination.config)?;
            let free = safety::free(&r, c.min_free_gib, 0)?;
            let _ = tx.send(Msg::StorageCapacity {
                output: destination.config.output.clone(),
                free,
            });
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
            .and_then(|d| d.probe(cancel))
            .map(|_| "Authenticated read-only PROPFIND verified".into()),
    );
    ok &= check(
        tx,
        "FFmpeg / FFprobe fixture",
        pipeline::validate_wav(c, Path::new(&c.fixture), Some(2.), cancel, || Ok(()))
            .map(|d| format!("{d:.2}s PCM WAV fully decoded")),
    );
    let ocr_ready = check(tx, "Apple Vision OCR", vision_ocr_readiness(c, cancel));
    check(
        tx,
        "Apple Vision still OCR",
        still_ocr::Profile::read(c, cancel).and_then(|_| {
            ensure!(ocr_ready, "Vision OCR recognition check failed");
            Ok("Image-worker protocol and text recognition verified".into())
        }),
    );
    check(
        tx,
        "Frame analysis configuration",
        vision::VisionProfile::read(c, cancel)
            .map(|_| "Native helper and decoder identity verified".into()),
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
            if c.vision_model.backend == "oMLX" {
                "oMLX local vision"
            } else {
                "llama.cpp local vision"
            },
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

struct BatchPositions {
    fractions: Vec<f32>,
    weights: Vec<f64>,
    total_weight: f64,
    completed_weight: f64,
}

fn update_batch_progress(positions: &Mutex<BatchPositions>, index: usize, progress: f32) -> f32 {
    let mut state = positions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let progress = progress.max(state.fractions[index]);
    let delta = f64::from(progress - state.fractions[index]) * state.weights[index];
    state.completed_weight += delta;
    state.fractions[index] = progress;
    (state.completed_weight / state.total_weight).clamp(0., 1.) as f32
}

fn retry_transient<T>(cancel: &AtomicBool, mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    for delay_ms in [250, 750] {
        safety::check_cancel(cancel)?;
        match attempt() {
            Err(error)
                if error.chain().any(|cause| {
                    cause.is::<dav_transport::Deadline>()
                        || cause.downcast_ref::<reqwest::Error>().is_some_and(|error| {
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
    queued: Option<waiting::Request>,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    current: Arc<queue::CurrentRecording>,
}

fn worker(
    c: Config,
    job: Job,
    selected: HashSet<String>,
    force: bool,
    available: [bool; 6],
    forecast_rows: Vec<Row>,
    tx: mpsc::Sender<Msg>,
    control: WorkerControl,
) {
    let WorkerControl {
        queued,
        cancel,
        pause,
        current,
    } = control;
    let res = (|| -> Result<()> {
        if matches!(job, Job::BindStorage) {
            let root = unbound_root(&c)?;
            let identity = safety::OutputIdentity::capture(&root, c.output_require_smb)?;
            let free = fs2::available_space(&root)?;
            identity.verify(&root, c.output_require_smb)?;
            safety::check_cancel(&cancel)?;
            let _ = tx.send(Msg::StorageBound(identity));
            let _ = tx.send(Msg::StorageCapacity {
                output: c.output.clone(),
                free,
            });
            status(&tx, "Output identity bound. Save a new configuration to persist it; run diagnostics before processing.");
            return Ok(());
        }
        if matches!(job, Job::Diagnose) {
            ensure!(
                diagnose(&c, &tx, &cancel),
                "One or more readiness checks failed"
            );
            return Ok(());
        }
        if matches!(job, Job::CheckWhisper) {
            let gpu = !c.whisper_settings.gpu
                || check(
                    &tx,
                    "Metal",
                    process::MediaSandbox::default()
                        .short(&c.native_helper, &["metal"], &cancel)
                        .map(|o| o.stdout),
                );
            let whisper = check(
                &tx,
                "Whisper configuration",
                pipeline::whisper_preflight(&c, &cancel),
            );
            ensure!(gpu && whisper, "Whisper readiness check failed");
            return Ok(());
        }
        c.thermal_policy.validate()?;
        c.validate_ocr_intervals()?;
        let (volumes, unavailable) = storage_pool::connected(&c);
        report_pool(&tx, &volumes, &unavailable);
        for (path, error) in unavailable {
            status(&tx, format!("Storage unavailable: {path} · {error}"));
        }
        if (volumes.is_empty()
            || (matches!(job, Job::RefreshScan)
                && storage_pool::control(&c, &volumes)
                    .and_then(|volume| safety::free(&volume.root, c.min_free_gib, 0))
                    .is_err()))
            && matches!(job, Job::Load | Job::RefreshScan)
        {
            status(&tx, "Output unavailable. Listing originals read-only; saved result status is unavailable.");
            let dav = Dav::connect(&c, &cancel)?;
            let _ = tx.send(Msg::ScanCount(0));
            let media = dav.scan_media(c.discover_still_images, &cancel, |count| {
                let _ = tx.send(Msg::ScanCount(count));
            })?;
            let _ = tx.send(Msg::Library(
                media.into_iter().map(Row::discovered).collect(),
            ));
            return Ok(());
        }
        ensure!(!volumes.is_empty(), "No verified output folders connected");
        let source_id = safety::hash_bytes(&serde_json::to_vec(&(&c.source, &c.username))?);
        let load_scan =
            || index::load_pool_scan(volumes.iter().map(|v| v.root.as_path()), &source_id);
        if matches!(job, Job::EstimateStorage) {
            let media = load_scan()?;
            let dav = Dav::connect(&c, &cancel)?;
            let (measured, total) = storage_plan::probe_selected(
                &c,
                &dav,
                &media,
                &selected,
                &cancel,
                |i, total| {
                    let _ = tx.send(Msg::Progress(
                        format!("Reading metadata · {} of {total}", i + 1),
                        i as f32 / total as f32,
                    ));
                },
                |m, probe| {
                    let _ = tx.send(Msg::StorageProbe(m.key.clone(), m.revision.clone(), probe));
                },
            )?;
            status(
                &tx,
                format!("Storage metadata: {measured}/{total} videos with durations"),
            );
            return Ok(());
        }
        let mut old = if matches!(job, Job::RecoverScan) {
            status(
                &tx,
                "Recovery scan: intentionally ignoring prior snapshot; all old data retained",
            );
            vec![]
        } else {
            load_scan()?
        };
        if matches!(job, Job::Load) {
            if !c.discover_still_images {
                old.retain(|m| !m.is_still());
            }
            let _ = tx.send(Msg::Library(rows(&c, &volumes, &old, &cancel, &tx)?));
            return Ok(());
        }
        let mut resumed = None;
        let control_volume = if matches!(job, Job::Resume) {
            let (volume, batch) = queue::resume_pool(&volumes, &c, &old)?;
            resumed = Some(batch);
            volume
        } else {
            storage_pool::control(&c, &volumes)?
        };
        let root = control_volume.root.clone();
        let control_config = &control_volume.config;
        let pinned_root = safety::pinned_directory(&root)?;
        let _lock = safety::lock_configured_root(&root, control_config)?;
        safety::verify_root(&root, &pinned_root, control_config.output_require_smb)?;
        let free = safety::free(&root, 0, 0)?;
        let _ = tx.send(Msg::StorageCapacity {
            output: control_config.output.clone(),
            free,
        });
        if !c.discover_still_images {
            old.retain(|m| !m.is_still());
        }
        status(
            &tx,
            format!("Retained job history: {:?}", journal::report(&root)?),
        );
        let _ = tx.send(Msg::Progress("Connecting to WebDAV".into(), 0.));
        let dav = Dav::connect(&c, &cancel)?;
        dav.probe(&cancel)?;
        let media = if matches!(job, Job::Scan | Job::RefreshScan | Job::RecoverScan) {
            let _ = tx.send(Msg::ScanCount(0));
            let mut last_count = 0;
            let fresh = dav.scan_media(c.discover_still_images, &cancel, |n| {
                if n != last_count {
                    let _ = tx.send(Msg::ScanCount(n));
                    last_count = n;
                }
            })?;
            let _ = tx.send(Msg::Progress(format!("Indexing {} media", fresh.len()), 0.));
            let (n, m, u, r) = index::changes(&old, &fresh)?;
            safety::check_cancel(&cancel)?;
            safety::verify_root(&root, &pinned_root, control_config.output_require_smb)?;
            index::save_scan(&root, &source_id, &fresh)?;
            status(
                &tx,
                if matches!(job, Job::RecoverScan) {
                    format!("Recovery scan: {} current files; prior comparison intentionally skipped; all old snapshots retained",fresh.len())
                } else {
                    format!("Scan: {n} new, {m} changed/unverified, {u} unchanged, {r} externally removed (outputs retained)")
                },
            );
            let _ = tx.send(Msg::Library(rows(&c, &volumes, &fresh, &cancel, &tx)?));
            fresh
        } else {
            old
        };
        if !c.overflow_outputs.is_empty()
            && !media.is_empty()
            && !matches!(job, Job::Scan | Job::RefreshScan | Job::RecoverScan)
        {
            let local = index::load_scan(&root, &source_id)?;
            if index::changes(&local, &media)? != (0, 0, media.len(), 0) {
                index::save_scan(&root, &source_id, &media)?;
            }
        }
        if matches!(job, Job::SyncPreview) {
            ensure!(
                selected.len() == 1,
                "Select one media record for API preview"
            );
            let m = media
                .iter()
                .find(|m| selected.contains(&m.key))
                .context("Media selection missing")?;
            ensure!(!m.is_still(), "Tag export preview is currently video-only");
            let selected_root = best_media_row(
                &c,
                &volumes,
                m,
                &reuse_preview::Profiles::default(),
                &cancel,
            )?
            .output_root;
            let destination = volumes
                .iter()
                .find(|v| v.root == selected_root)
                .context("Media output folder unavailable")?;
            let _selected_lock = if selected_root != root {
                Some(safety::lock_configured_root(
                    &selected_root,
                    &destination.config,
                )?)
            } else {
                None
            };
            let p =
                photoprism::preview(&destination.config, &selected_root, &dav, m, &cancel, |n| {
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
            ensure!(!m.is_still(), "Selected-frame benchmark requires video");
            let selected_root = best_media_row(
                &c,
                &volumes,
                m,
                &reuse_preview::Profiles::default(),
                &cancel,
            )?
            .output_root;
            let destination = volumes
                .iter()
                .find(|v| v.root == selected_root)
                .context("Media output folder unavailable")?;
            let _selected_lock = if selected_root != root {
                Some(safety::lock_configured_root(
                    &selected_root,
                    &destination.config,
                )?)
            } else {
                None
            };
            let path = vision::benchmark(
                &destination.config,
                &selected_root,
                m,
                &cancel,
                |n, label| {
                    let _ = tx.send(Msg::Progress(label.into(), n));
                },
            )?;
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
            dav.verify(m, &cancel)?;
            ensure!(!m.is_still(), "Speech benchmark requires video");
            let selected_root = best_media_row(
                &c,
                &volumes,
                m,
                &reuse_preview::Profiles::default(),
                &cancel,
            )?
            .output_root;
            let destination = volumes
                .iter()
                .find(|v| v.root == selected_root)
                .context("Media output folder unavailable")?;
            let _selected_lock = if selected_root != root {
                Some(safety::lock_configured_root(
                    &selected_root,
                    &destination.config,
                )?)
            } else {
                None
            };
            let p = pipeline::benchmark(
                &destination.config,
                &selected_root,
                m,
                &cancel,
                |n, desc| {
                    let _ = tx.send(Msg::Progress(format!("{} · {desc}", m.relative), n));
                },
            )?;
            status(&tx, format!("Benchmark saved: {}", p.display()));
            return Ok(());
        }
        let stages = match job {
            Job::Scan => {
                let requested = stage_plan::automatic(&c);
                if !requested.is_empty() {
                    status(&tx, "Automatic stages held: output and scratch limits are not established. Select a manual pilot after discovery.");
                }
                Vec::new()
            }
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
        ensure!(
            !matches!(job, Job::Stages(_)) || !selected.is_empty(),
            "No explicitly confirmed processing targets"
        );
        let targets: Vec<&Media> = match resumed.as_ref() {
            Some(batch) => batch.items().iter().collect(),
            None => media.iter().filter(|m| selected.contains(&m.key)).collect(),
        };
        let targets: Vec<_> = targets
            .into_iter()
            .filter(|m| stages.iter().any(|s| s.applies_to(m.kind)))
            .collect();
        if let Some(request) = &queued {
            request.check_revisions(targets.iter().copied())?;
        }
        let has_video = targets.iter().any(|m| !m.is_still());
        let has_image = targets.iter().any(|m| m.is_still());
        if has_image && (stages.contains(&Stage::Ocr) || stages.contains(&Stage::Classification)) {
            ensure!(!c.direct_stream, "Still-image processing requires mounted input or explicit caching. Select only videos for direct mode.");
            ensure!(
                c.discover_still_images,
                "Enable still-image discovery and rescan first"
            );
        }
        let stages: Vec<_> = stages
            .into_iter()
            .filter(|s| targets.iter().any(|m| s.applies_to(m.kind)))
            .collect();
        ensure!(
            !matches!(job, Job::Stages(_) | Job::Resume) || !stages.is_empty(),
            "No applicable stages for the selected media"
        );
        let blockers = stage_plan::blocked_stages(
            &stages,
            available,
            has_video,
            has_image,
            c.discover_still_images && !c.direct_stream,
        );
        for (stage, reason) in &blockers {
            status(&tx, format!("{} blocked: {reason}", stage.folder()));
        }
        ensure!(
            !matches!(job, Job::Stages(_) | Job::Resume) || blockers.is_empty(),
            "Run diagnostics successfully for every requested stage"
        );
        let stages: Vec<_> = stages
            .into_iter()
            .filter(|stage| !blockers.iter().any(|(blocked, _)| blocked == stage))
            .collect();
        if stages.is_empty() {
            return Ok(());
        }
        safety::verify_root(&root, &pinned_root, control_config.output_require_smb)?;
        let free = safety::free(&root, c.min_free_gib, 0)?;
        let _ = tx.send(Msg::StorageCapacity {
            output: control_config.output.clone(),
            free,
        });
        if c.max_job_mib > 0 {
            let job_bytes = c
                .max_job_mib
                .checked_mul(1 << 20)
                .context("Job allowance overflow")?;
            safety::free(&root, c.min_free_gib, job_bytes)?;
        }
        status(
            &tx,
            format!(
                "Run preflight: {} available; complete output/scratch fit is not established",
                library::source_size(u128::from(free))
            ),
        );
        let queue = match resumed {
            Some(batch) => batch,
            None => {
                let batch: Vec<_> = media
                    .iter()
                    .filter(|m| {
                        selected.contains(&m.key) && stages.iter().any(|s| s.applies_to(m.kind))
                    })
                    .collect();
                if batch.is_empty() {
                    return Ok(());
                }
                queue::Batch::schedule(&root, &c, force, &stages, &batch)?
            }
        };
        let _ = tx.send(Msg::PlanSaved(
            queue.items().iter().map(|m| m.key.clone()).collect(),
        ));
        let force = queue.force();
        if !c.overflow_outputs.is_empty() && c.max_job_mib > 0 {
            status(&tx, "A bounded job uses one output volume so its cumulative write allowance stays enforced.");
        }
        let total = queue.items().len();
        // UI metadata is only a candidate. Bind it to the exact source revision;
        // never invent a duration for an unseen item or reuse a stale snapshot.
        let metadata: std::collections::HashMap<_, _> = forecast_rows
            .iter()
            .map(|r| (r.media.key.as_str(), r))
            .collect();
        let planned: Vec<_> = queue
            .items()
            .iter()
            .map(|m| {
                let row = metadata
                    .get(m.key.as_str())
                    .filter(|r| r.media.revision == m.revision && r.media.kind == m.kind);
                let input = storage_plan::Input {
                    kind: m.kind,
                    source_bytes: m.bytes,
                    duration_seconds: row
                        .and_then(|r| {
                            r.video_duration
                                .or(r.storage_probe.and_then(|p| p.video_seconds))
                        })
                        .filter(|d| d.is_finite() && *d > 0.),
                    audio_duration_seconds: row
                        .and_then(|r| {
                            r.audio_duration
                                .or(r.storage_probe.and_then(|p| p.audio_seconds))
                        })
                        .filter(|d| d.is_finite() && *d > 0.),
                    bounded_probe: row.is_some_and(|r| r.storage_probe.is_some()),
                    known_silent: row.is_some_and(|r| r.no_audio),
                    saved: row.map(|r| r.saved_stages()).unwrap_or([false; 5]),
                    observed_stage_bytes: row.map(|r| r.observed_stage_bytes).unwrap_or([None; 5]),
                    interval_ms: (!m.is_still()).then(|| c.ocr_interval(m)),
                };
                (m.key.clone(), m.revision.clone(), input)
            })
            .collect();
        let mut forecast = storage_plan::forecast(
            &c,
            &stages,
            force,
            planned.iter().map(|(_, _, input)| *input),
        );
        forecast.use_library_observations(
            forecast_rows
                .iter()
                .map(|r| (r.media.kind, r.saved_stages(), r.observed_stage_bytes)),
        );
        let forecast_receipt =
            queue.record_preflight(&c, free, &stages, force, &planned, &forecast)?;
        let storage_totals = Mutex::new(storage_observation::Totals::default());
        status(
            &tx,
            format!("Storage plan saved: {}", forecast_receipt.display()),
        );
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
        let durations: Option<Vec<f64>> = planned
            .iter()
            .map(|(_, _, input)| input.duration_seconds)
            .collect();
        let duration_weighted = durations.is_some();
        let weights = durations.unwrap_or_else(|| vec![1.; total]);
        let total_weight = weights.iter().sum::<f64>().max(1.);
        if duration_weighted {
            status(
                &tx,
                format!("Batch: {total} media · {total_weight:.1} s total media duration"),
            );
        } else {
            status(
                &tx,
                format!("Batch: {total} media · total duration unavailable"),
            );
        }
        let positions = Mutex::new(BatchPositions {
            fractions: vec![0.; total],
            weights,
            total_weight,
            completed_weight: 0.,
        });
        let finished = AtomicUsize::new(0);
        let process_video = |i: usize,
                             m: &Media,
                             mut prepared: Option<(pipeline::Saved, journal::Attempt)>,
                             excluded: &HashSet<PathBuf>,
                             used_root: &mut Option<PathBuf>,
                             cancel: &Arc<AtomicBool>|
         -> Result<bool> {
            let item_stages: Vec<_> = stages
                .iter()
                .copied()
                .filter(|s| s.applies_to(m.kind))
                .collect();
            ensure!(
                !item_stages.is_empty(),
                "No applicable stage for queued media"
            );
            let stages = &item_stages;
            let control_root = &root;
            // One media item uses a single pinned output root for its entire stage chain.
            // A pool is dispatched serially so concurrent files cannot claim the same headroom.
            let (dest, spill_lock, prior) = if c.overflow_outputs.is_empty() || c.max_job_mib > 0 {
                (control_volume.clone(), None, None)
            } else {
                let (mut candidates, unavailable) = storage_pool::connected(&c);
                report_pool(&tx, &candidates, &unavailable);
                let prior = best_media_row(
                    &c,
                    &candidates,
                    m,
                    &reuse_preview::Profiles::default(),
                    &cancel,
                )?;
                candidates.sort_by_key(|v| v.root != prior.output_root);
                let mut chosen = None;
                for candidate in &candidates {
                    if excluded.contains(&candidate.root) {
                        continue;
                    }
                    if !storage_pool::can_fit(
                        &c,
                        candidate,
                        m,
                        stages,
                        Some(&prior),
                        force,
                        control_root,
                        &cancel,
                    )? {
                        continue;
                    }
                    let lease = if candidate.root == *control_root {
                        None
                    } else {
                        match safety::lock_configured_root(&candidate.root, &candidate.config) {
                            Ok(lease) => Some(lease),
                            Err(error) => {
                                status(
                                    &tx,
                                    format!(
                                        "Storage skipped: {} · {error:#}",
                                        candidate.root.display()
                                    ),
                                );
                                continue;
                            }
                        }
                    };
                    chosen = Some((candidate.clone(), lease));
                    break;
                }
                let (destination, lease) = chosen.context("No connected output folder fits this media above the reserve; connect another registered drive and resume")?;
                let prior_volume = candidates
                    .iter()
                    .find(|v| v.root == prior.output_root)
                    .cloned();
                let carry = prior_volume
                    .filter(|v| v.root != destination.root)
                    .map(|v| (v, prior));
                (destination, lease, carry)
            };
            let root = dest.root.clone();
            *used_root = Some(root.clone());
            let pinned_root = safety::pinned_directory(&root)?;
            let file_config = &dest.config;
            safety::verify_root(&root, &pinned_root, file_config.output_require_smb)?;
            if let Some((source, previous)) = prior {
                // A full forced run creates a fresh lineage. Otherwise carry its validated
                // prerequisites and existing outputs so that partial work stays usable.
                let full = RUNNABLE_STAGES
                    .iter()
                    .all(|(stage, _)| !stage.applies_to(m.kind) || stages.contains(stage));
                if !force || !full {
                    storage_pool::carry_forward(&source, &dest, &previous, &cancel)?;
                }
            }
            if !c.overflow_outputs.is_empty() {
                status(&tx, format!("{} · output {}", m.relative, root.display()));
            }
            let _spill_lock = spill_lock;
            safety::check_output_path(&root, None)?;
            let video_start = Instant::now();
            let mut retry_required = false;
            safety::check_cancel(&cancel)?;
            safety::verify_root(&root, &pinned_root, file_config.output_require_smb)?;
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
                    safety::verify_root(&root, &pinned_root, file_config.output_require_smb)?;
                    queue.finish(m)?;
                    return Ok(false);
                }
                no_audio_for_file = true;
            }
            for (phase, s) in stages.iter().enumerate() {
                safety::check_cancel(&cancel)?;
                safety::verify_root(&root, &pinned_root, file_config.output_require_smb)?;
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
                if force && prepared.is_none() {
                    if let Some(id) = queue.completed_stage(m, *s)? {
                        let row = media_row(
                            file_config,
                            &root,
                            m,
                            &reuse_preview::Profiles::default(),
                            cancel,
                        )?;
                        if let Some(index) =
                            RUNNABLE_STAGES.iter().position(|(stage, _)| stage == s)
                        {
                            if row.compatible[index]
                                && pipeline::latest(&root, m, *s, None, None, cancel)?
                                    .is_some_and(|saved| saved.artifact.id == id)
                            {
                                status(
                                    &tx,
                                    format!(
                                        "{} · {} · completed in this batch",
                                        m.relative,
                                        s.folder()
                                    ),
                                );
                                continue;
                            }
                        }
                    }
                }
                let (saved, attempt) = match prepared.take() {
                    Some((saved, attempt)) => (Some(saved), attempt),
                    None => (None, journal::Attempt::begin(&root, m, s.folder(), force)?),
                };
                let progress = |n: f32, desc: &str| {
                    let within_file = (phase as f32 + n.clamp(0., 1.)) / stages.len() as f32;
                    let overall = update_batch_progress(&positions, i, within_file);
                    let completed = finished.load(Ordering::Relaxed);
                    let elapsed_batch = batch_start.elapsed().as_secs_f64();
                    let eta = if !duration_weighted
                        || completed == 0
                        || overall < 0.01
                        || elapsed_batch < 5.
                    {
                        String::new()
                    } else {
                        let seconds = (elapsed_batch * f64::from(1. - overall) / f64::from(overall))
                            .ceil() as u64;
                        format!(" · ~{seconds} s left")
                    };
                    let elapsed = video_start.elapsed().as_secs();
                    let _ = tx.send(Msg::BatchProgress {
                        index: i,
                        phase: desc.into(),
                        elapsed,
                        label: format!(
                            "Media {} of {} · {} · {desc} · {elapsed} s elapsed{eta}",
                            i + 1,
                            total,
                            m.relative
                        ),
                        overall,
                        stage: n.clamp(0., 1.),
                    });
                };
                let backend = match s {
                    Stage::Audio => &file_config.ffmpeg,
                    Stage::Transcript => &file_config.whisper,
                    _ => &file_config.native_helper,
                };
                attempt.event("info", "Stage started", Some(backend), Some(0.))?;
                progress(0., s.folder());
                if saved.is_none() && !matches!(s, Stage::Transcript) {
                    thermal::dispatch(&c.native_helper, &c.thermal_policy, &cancel, false, || {
                        progress(0., "Paused: thermal pressure or monitor unavailable");
                    })?;
                    safety::verify_root(&root, &pinned_root, file_config.output_require_smb)?;
                    safety::free(&root, c.min_free_gib, 0)?;
                }
                let run_stage = || {
                    retry_transient(&cancel, || {
                        dav.verify(m, &cancel).and_then(|_| match s {
                            Stage::Audio => pipeline::audio(
                                file_config,
                                &root,
                                &dav,
                                m,
                                force,
                                &cancel,
                                progress,
                                || {
                                    thermal::check_active(
                                        &c.native_helper,
                                        &c.thermal_policy,
                                        &cancel,
                                        false,
                                    )
                                },
                            ),
                            Stage::Transcript => pipeline::transcript(
                                file_config,
                                &root,
                                m,
                                force,
                                &cancel,
                                progress,
                            ),
                            Stage::Vision => {
                                let saved = vision::analyze(
                                    file_config,
                                    &root,
                                    &dav,
                                    m,
                                    &cancel,
                                    force,
                                    progress,
                                )?;
                                report_vision_fallback(&tx, m, &saved);
                                Ok(saved)
                            }
                            Stage::Ocr => {
                                ocr::analyze(file_config, &root, &dav, m, &cancel, force, progress)
                            }
                            Stage::Classification if m.is_still() => pipeline::classify_still(
                                file_config,
                                &root,
                                &dav,
                                m,
                                force,
                                &cancel,
                                progress,
                            ),
                            Stage::Classification => {
                                pipeline::classify(file_config, &root, m, force, &cancel, progress)
                            }
                        })
                    })
                };
                let result = if let Some(saved) = saved {
                    retry_transient(&cancel, || dav.verify(m, &cancel)).map(|_| saved)
                } else {
                    match run_stage() {
                        Err(error) if error.is::<thermal::Interrupted>() => {
                            // Each retry opens a new run and revalidates source, mount and reserve.
                            progress(0., "Cooling before retry");
                            if *s != Stage::Transcript {
                                thermal::dispatch(
                                    &c.native_helper,
                                    &c.thermal_policy,
                                    &cancel,
                                    false,
                                    || {},
                                )?;
                            }
                            safety::verify_root(
                                &root,
                                &pinned_root,
                                file_config.output_require_smb,
                            )?;
                            safety::free(&root, c.min_free_gib, 0)?;
                            run_stage()
                        }
                        result => result,
                    }
                };
                let (success, detail) = match result {
                    Ok(a) => {
                        queue.finish_stage(m, *s, &a)?;
                        (true, format!("Validated {}", a.path.display()))
                    }
                    Err(e) => (false, format!("{e:#}")),
                };
                let detail = journal::redact_detail(&detail);
                if !success && storage_pool::space_error(&detail) {
                    // A low-space lease may reject even journal writes. Retain its
                    // interrupted attempt and let the dispatcher choose another root.
                    anyhow::bail!("{detail}");
                }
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
                safety::verify_root(&root, &pinned_root, file_config.output_require_smb)?;
                attempt.event(
                    if success {
                        "info"
                    } else if no_audio {
                        "warning"
                    } else {
                        "error"
                    },
                    &detail,
                    Some(backend),
                    success.then_some(1.),
                )?;
                attempt.finish_observed(state, &detail, &storage_totals)?;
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
            safety::verify_root(&root, &pinned_root, file_config.output_require_smb)?;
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
        let workers = if stages == [Stage::Audio] && c.overflow_outputs.is_empty() {
            c.audio_workers
        } else {
            1
        };
        let run =
            |i: usize, media: &Media, prepared: Option<(pipeline::Saved, journal::Attempt)>| {
                let file_cancel = current.begin(&media.key, &cancel);
                let mut prepared = prepared;
                let mut excluded = HashSet::new();
                let result = loop {
                    let mut used = None;
                    let outcome = process_video(
                        i,
                        media,
                        prepared.take(),
                        &excluded,
                        &mut used,
                        &file_cancel,
                    );
                    if let Err(error) = &outcome {
                        let detail = format!("{error:#}");
                        if !c.overflow_outputs.is_empty()
                            && c.max_job_mib == 0
                            && !file_cancel.load(Ordering::Relaxed)
                            && !_lock.faulted()
                            && storage_pool::space_error(&detail)
                        {
                            if let Some(root) = used {
                                if excluded.insert(root.clone()) {
                                    status(
                                        &tx,
                                        format!(
                                        "{} · storage low on {}; trying another registered folder",
                                        media.relative,
                                        root.display()
                                    ),
                                    );
                                    continue;
                                }
                            }
                        }
                        if storage_pool::space_error(&detail) {
                            pause.store(true, Ordering::Relaxed);
                        }
                    }
                    break outcome;
                };
                current.end(&media.key);
                match result {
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
                        let cancelled = file_cancel.load(Ordering::Relaxed);
                        let _ = tx.send(Msg::FileOutcome {
                            index: i,
                            status: if cancelled { "Cancelled" } else { "Failed" }.into(),
                            detail: format!("{error:#}"),
                        });
                        if cancel.load(Ordering::Relaxed) {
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
            && c.overflow_outputs.is_empty()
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
                safety::verify_root(&root, &pinned_root, control_config.output_require_smb)?;
                let start = group * pipeline::WHISPER_BATCH_LIMIT;
                let started = Instant::now();
                let verified: Vec<_> = videos
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| retry_transient(&cancel, || dav.verify(m, &cancel)).is_ok())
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
                    safety::verify_root(&root, &pinned_root, control_config.output_require_smb)?;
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
                                        attempt.finish_observed(
                                            "failed",
                                            &detail,
                                            &storage_totals,
                                        )?;
                                        status(&tx, format!("{} · Retrying separately after Whisper batch: {detail}", video.relative));
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            let cancelled = cancel.load(Ordering::Relaxed);
                            let detail = format!("{error:#}");
                            for attempt in attempts {
                                attempt.finish_observed(
                                    if cancelled { "cancelled" } else { "failed" },
                                    &detail,
                                    &storage_totals,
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
                        while !pause.load(Ordering::Relaxed)
                            && !cancel.load(Ordering::Relaxed)
                            && !_lock.faulted()
                        {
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
        let final_free = safety::free(&root, 0, 0).ok();
        if let Some(free) = final_free {
            let _ = tx.send(Msg::StorageCapacity {
                output: control_config.output.clone(),
                free,
            });
        }
        let budget = _lock.budget_usage()?;
        // On a failed lease, never attempt a terminal write to a replacement root.
        if !_lock.faulted() {
            let mut retained = storage_totals
                .lock()
                .map_err(|_| anyhow::anyhow!("Storage observation lock poisoned"))?;
            retained.lowest_observed_free = _lock.lowest_observed_free();
            queue.record_preflight_end(
                &forecast_receipt,
                final_free,
                budget,
                &retained,
                finished.load(Ordering::Relaxed),
                errors.load(Ordering::Relaxed),
                cancel.load(Ordering::Relaxed),
                pause.load(Ordering::Relaxed),
            )?;
        }
        if let Some((charged, cap)) = budget {
            status(
                &tx,
                format!(
                    "Job write allowance charged {} of {} (includes reserved child ceilings)",
                    library::source_size(u128::from(charged)),
                    library::source_size(u128::from(cap))
                ),
            );
        }
        safety::check_cancel(&cancel)?;
        ensure!(!_lock.faulted(), "Job stopped on output safety fault; inspect retained partial artifacts before resuming");
        let errors = errors.load(Ordering::Relaxed);
        if pause.load(Ordering::Relaxed) && finished.load(Ordering::Relaxed) < total {
            let summary = "Batch paused · retry or resume to continue".to_owned();
            status(&tx, &summary);
            let _ = tx.send(Msg::BatchFinished(summary));
            return Ok(());
        }
        if total > 0 {
            let summary = if errors == 0 {
                format!("Batch finished · {total} media checked")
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
    if matches!(
        job,
        Job::Load | Job::Stages(_) | Job::Resume | Job::Scan | Job::RefreshScan | Job::RecoverScan
    ) {
        report_retry_state(&c, &tx);
    }
    let _ = tx.send(Msg::Done(res.is_ok()));
}
#[derive(Clone, Copy)]
enum FolderTarget {
    MountedSource,
    Output,
    Overflow(bool),
    RebindOverflow(usize),
}

type PickedFolder = (String, Option<storage_pool::Destination>);

#[derive(Clone, Copy, Default)]
struct RowSummary {
    total: usize,
    still: usize,
    source_bytes: u128,
    unknown_sizes: usize,
    processing: [usize; 3],
    compatible: [usize; 5],
    saved: [usize; 5],
    stage_status: [[usize; 3]; 5],
}
impl RowSummary {
    fn from_rows<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Self {
        let mut summary = Self::default();
        for row in rows {
            summary.total += 1;
            summary.still += usize::from(row.media.is_still());
            if let Some(bytes) = row.media.bytes {
                summary.source_bytes += u128::from(bytes);
            } else {
                summary.unknown_sizes += 1;
            }
            summary.processing[match row.processing() {
                library::Processing::Unprocessed => 0,
                library::Processing::Partial => 1,
                _ => 2,
            }] += 1;
            for (index, done) in row.saved_stages().into_iter().enumerate() {
                summary.compatible[index] += usize::from(done);
                summary.saved[index] += usize::from(row.stage_paths[index].is_some());
                summary.stage_status[index][match row.stage_status(index) {
                    "Done" | "N/A" => 0,
                    "Pending" => 2,
                    _ => 1,
                }] += 1;
            }
        }
        summary
    }
}
#[derive(PartialEq)]
struct LibraryViewKey {
    generation: u64,
    len: usize,
    search: library::Search,
    folder: Option<String>,
    processing: library::Processing,
    category: String,
    tag: String,
}

#[derive(PartialEq)]
struct OcrViewKey {
    tags: String,
    kind: u8,
    saved: Option<bool>,
    match_all: bool,
    provisional: bool,
    rules: Vec<u8>,
}
struct OcrView {
    shared: Arc<Vec<usize>>,
    key: OcrViewKey,
    matches: Vec<usize>,
    match_keys: HashSet<String>,
    recommended: Vec<String>,
}

#[derive(PartialEq)]
struct ForecastKey {
    generation: u64,
    len: usize,
    selected: HashSet<String>,
    config: Vec<u8>,
    plan: Vec<Stage>,
    force: bool,
    all_if_empty: bool,
}

struct App {
    config: Config,
    config_path: String,
    pending: waiting::Pending,
    queue_notice: String,
    active_keys: HashSet<String>,
    queue_running: bool,
    claimed_batch: bool,
    config_save_status: String,
    storage_capacity: Option<(String, u64, Instant)>,
    save_path: String,
    folder_picker: Option<(
        FolderTarget,
        mpsc::Receiver<Result<Option<PickedFolder>, String>>,
    )>,
    pool_capacity: Vec<(String, Result<u64, String>)>,
    location_status: String,
    folder_scope: Option<String>,
    options_open: bool,
    examples_open: bool,
    ocr_open: bool,
    confirm_library: bool,
    ocr_tag: String,
    ocr_kind: u8,
    ocr_saved_filter: Option<bool>,
    ocr_and_tags: bool,
    ocr_provisional: bool,
    example_stages: [bool; 5],
    example_include_wav: bool,
    example_force: bool,
    example_verification: examples::Verification,
    stage_page: usize,
    tab: usize,
    whisper_tab: usize,
    whisper_preset_name: String,
    whisper_preset_status: String,
    whisper_draft: Option<Config>,
    checks: Vec<Check>,
    rows: Vec<Row>,
    rows_generation: u64,
    library_view: Option<(LibraryViewKey, Arc<Vec<usize>>, RowSummary)>,
    ocr_view: Option<Arc<OcrView>>,
    all_summary: std::cell::RefCell<Option<(u64, usize, RowSummary)>>,
    selected_summary: std::cell::RefCell<Option<(u64, usize, HashSet<String>, RowSummary)>>,
    forecast_view: std::cell::RefCell<Option<(ForecastKey, storage_plan::Forecast)>>,
    selected: HashSet<String>,
    inspected_key: Option<String>,
    logs: Vec<String>,
    rx: Option<mpsc::Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    cancel_confirmation: u8,
    current: Arc<queue::CurrentRecording>,
    cancel_target: Option<String>,
    stage_regenerate: Option<(String, usize)>,
    command_palette: bool,
    command_query: String,
    status_history: ui::processing_status::StatusHistory,
    progress: (String, f32),
    stage_progress: Option<f32>,
    scan_count: Option<usize>,
    batch_summary: Option<String>,
    retry_state: Option<Result<usize, String>>,
    file_progress: Vec<FileProgress>,
    activity_selection: Option<usize>,
    force: bool,
    ready: bool,
    last_scan: Instant,
    active_job: Job,
    stage_ready: [bool; 6],
    stages_selected: [bool; 5],
    search: library::Search,
    library_page: usize,
    library_columns: [bool; 13],
    library_widths: [f32; 3],
    thumbnails: std::collections::HashMap<(String, String), egui::TextureHandle>,
    native_parent: *mut std::ffi::c_void,
    native_preview: Option<native_preview::Preview>,
    preview_key: Option<(String, String)>,
    preview_title: String,
    preview_meta: Option<serde_json::Value>,
    preview_positions: std::collections::HashMap<(String, String), u64>,
    processing_filter: library::Processing,
    review_media: Option<Media>,
    review_data: Option<review::ClassificationReview>,
    sync_preview: Option<Box<serde_json::Value>>,
    transcript_query: String,
    transcript_edit: Option<(String, String)>,
    transcript_retry_start: f64,
    transcript_retry_end: f64,
    show_annotated: bool,
    review_labels: String,
    review_note: String,
    review_status: String,
    playback_status: String,
    approved_category: String,
    review_food_ocr: Option<String>,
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
    search_preferences: search_preferences::Preferences,
    search_preferences_loaded: bool,
    saved_search_name: String,
    favorites_only: bool,
    annotation_seconds: f64,
    annotation_text: String,
    annotation_refresh: bool,
}
impl App {
    fn save_annotation(&mut self, media: Media, duration: f64, ms: u64, text: String) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        let config = self.config_for_media(&media);
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.active_job = Job::Load;
        self.progress = ("Saving annotation".into(), 0.);
        self.stage_progress = None;
        self.scan_count = None;
        thread::spawn(move || {
            let result = (|| -> Result<()> {
                let root = root(&config)?;
                let _lock = safety::lock_configured_root(&root, &config)?;
                safety::free(&root, config.min_free_gib, 0)?;
                annotations::save(&root, &media, ms, duration, &text)?;
                let _ = tx.send(Msg::AnnotationSaved);
                Ok(())
            })();
            if let Err(error) = &result {
                let _ = tx.send(Msg::EvidenceError(format!("{error:#}")));
            }
            let _ = tx.send(Msg::Done(result.is_ok()));
        });
    }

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
        match waiting::Pending::load(&app.queue_path()) {
            Ok(queue) => {
                if !queue.batches.is_empty() {
                    app.stage_page = 1;
                    app.queue_notice = "Waiting batches restored · review before starting.".into();
                }
                app.pending = queue;
            }
            Err(error) => app.queue_notice = format!("Load queue failed: {error:#}"),
        }
        app.start(Job::Diagnose);
        app
    }

    fn empty(config: Config, p: String, log: String) -> Self {
        let library_columns = config.library_columns;
        let library_widths = config.library_widths.map(|width| {
            if width.is_finite() {
                width.clamp(80., 400.)
            } else {
                190.
            }
        });
        Self {
            config,
            config_path: p.clone(),
            pending: waiting::Pending::default(),
            queue_notice: String::new(),
            active_keys: HashSet::new(),
            queue_running: false,
            claimed_batch: false,
            config_save_status: String::new(),
            storage_capacity: None,
            save_path: Path::new(&p)
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(format!("config-{}.toml", safety::id()))
                .to_string_lossy()
                .into_owned(),
            folder_picker: None,
            pool_capacity: Vec::new(),
            location_status: String::new(),
            folder_scope: None,
            options_open: false,
            examples_open: false,
            ocr_open: false,
            confirm_library: false,
            ocr_tag: String::new(),
            ocr_kind: 0,
            ocr_saved_filter: None,
            ocr_and_tags: false,
            ocr_provisional: false,
            example_stages: [true, true, false, false, true],
            example_include_wav: false,
            example_force: false,
            example_verification: examples::Verification::default(),
            stage_page: 0,
            tab: 0,
            whisper_tab: 0,
            whisper_preset_name: String::new(),
            whisper_preset_status: String::new(),
            whisper_draft: None,
            checks: vec![],
            rows: vec![],
            rows_generation: 0,
            library_view: None,
            ocr_view: None,
            all_summary: std::cell::RefCell::new(None),
            selected_summary: std::cell::RefCell::new(None),
            forecast_view: std::cell::RefCell::new(None),
            selected: HashSet::new(),
            inspected_key: None,
            logs: vec![log],
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            cancel_confirmation: 0,
            current: Arc::new(queue::CurrentRecording::default()),
            cancel_target: None,
            stage_regenerate: None,
            command_palette: false,
            command_query: String::new(),
            status_history: ui::processing_status::StatusHistory::default(),
            progress: (String::new(), 0.),
            stage_progress: None,
            scan_count: None,
            batch_summary: None,
            retry_state: None,
            file_progress: Vec::new(),
            activity_selection: None,
            force: false,
            ready: false,
            last_scan: Instant::now(),
            active_job: Job::Diagnose,
            stage_ready: [false; 6],
            stages_selected: [true, true, false, false, true],
            search: library::Search::default(),
            library_page: 0,
            library_columns,
            library_widths,
            thumbnails: Default::default(),
            native_parent: std::ptr::null_mut(),
            native_preview: None,
            preview_key: None,
            preview_title: String::new(),
            preview_meta: None,
            preview_positions: Default::default(),
            processing_filter: library::Processing::All,
            review_media: None,
            review_data: None,
            sync_preview: None,
            transcript_query: String::new(),
            transcript_edit: None,
            transcript_retry_start: 0.,
            transcript_retry_end: 15.,
            show_annotated: false,
            review_labels: String::new(),
            review_note: String::new(),
            review_status: String::new(),
            playback_status: String::new(),
            approved_category: String::new(),
            review_food_ocr: None,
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
            search_preferences: Default::default(),
            search_preferences_loaded: false,
            saved_search_name: String::new(),
            favorites_only: false,
            annotation_seconds: 0.,
            annotation_text: String::new(),
            annotation_refresh: false,
        }
    }
    fn choose_folder(&mut self, target: FolderTarget) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        let (prompt, initial) = match target {
            FolderTarget::MountedSource => (
                "Choose the mounted folder matching your WebDAV originals",
                self.config.mounted_source.clone(),
            ),
            FolderTarget::Output => (
                "Choose the separate output folder",
                self.config.output.clone(),
            ),
            FolderTarget::Overflow(_) => (
                "Choose a separate overflow output folder",
                "/Volumes".into(),
            ),
            FolderTarget::RebindOverflow(index) => (
                "Confirm the intended overflow folder",
                self.config.overflow_outputs[index].output.clone(),
            ),
        };
        let (tx, rx) = mpsc::channel();
        let mut config = self.config.clone();
        thread::spawn(move || {
            let result = (|| -> Result<Option<PickedFolder>> {
                let Some(folder) = pick_folder(prompt, &initial)? else {
                    return Ok(None);
                };
                let smb = match target {
                    FolderTarget::Overflow(smb) => Some(smb),
                    FolderTarget::RebindOverflow(index) => {
                        Some(config.overflow_outputs.remove(index).require_smb)
                    }
                    _ => None,
                };
                let destination = smb
                    .map(|smb| storage_pool::register(&config, folder.clone(), smb))
                    .transpose()?;
                Ok(Some((folder, destination)))
            })()
            .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
        self.folder_picker = Some((target, rx));
    }

    fn apply_folder(&mut self, target: FolderTarget, folder: String) {
        let old = serde_json::to_vec(&self.config).ok();
        match target {
            FolderTarget::MountedSource => {
                self.config.mounted_source = folder;
                self.config.direct_stream = false;
            }
            FolderTarget::Output => {
                if self.config.output != folder {
                    self.config.output = folder;
                    self.config.output_identity = None;
                }
            }
            FolderTarget::Overflow(_) | FolderTarget::RebindOverflow(_) => return,
        }
        self.invalidate_after_config_edit(old);
        self.location_status =
            "Location selected. Run diagnostics; use Save configuration in Options to keep it."
                .into();
    }

    fn poll_folder_picker(&mut self) {
        let Some((target, receiver)) = &self.folder_picker else {
            return;
        };
        let target = *target;
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("Folder chooser closed unexpectedly".into())
            }
        };
        self.folder_picker = None;
        match result {
            Ok(Some((folder, Some(destination)))) => {
                let old = serde_json::to_vec(&self.config).ok();
                match target {
                    FolderTarget::Overflow(_) => self.config.overflow_outputs.push(destination),
                    FolderTarget::RebindOverflow(index) => {
                        self.config.overflow_outputs[index] = destination
                    }
                    _ => return,
                }
                self.invalidate_after_config_edit(old);
                self.location_status =
                    format!("Registered {folder}. Run diagnostics and save configuration.");
            }
            Ok(Some((folder, None))) => self.apply_folder(target, folder),
            Ok(None) => (),
            Err(error) => self.location_status = error,
        }
    }

    fn start(&mut self, j: Job) {
        self.launch(j, None);
    }

    fn launch(&mut self, j: Job, queued: Option<waiting::Request>) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        if let (Job::Stages(stages), None) = (j, &queued) {
            if !self.can_run_stages(stages) {
                self.logs.push(
                    "Run blocked: verify selection, applicable stages and diagnostics".into(),
                );
                return;
            }
        }
        if matches!(j, Job::Stages(_))
            && self
                .rows
                .iter()
                .any(|row| row.output_root.as_os_str().is_empty())
        {
            self.logs
                .push("Bind output and refresh the library before processing.".into());
            return;
        }
        if matches!(j, Job::Stages(_))
            && queued.is_none()
            && (self.rows.is_empty()
                || ((self.selected.is_empty() || self.selected.len() == self.rows.len())
                    && !self.confirm_library))
        {
            self.logs
                .push("Select videos or confirm the discovered library before running".into());
            return;
        }
        self.confirm_library = false;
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
        if matches!(j, Job::CheckWhisper) {
            self.stage_ready[1] = false;
            self.checks
                .retain(|check| !matches!(check.label.as_str(), "Whisper configuration" | "Metal"));
        }
        if matches!(j, Job::Diagnose) {
            self.ready = false;
            self.stage_ready = [false; 6];
            self.checks.clear();
        }
        if matches!(j, Job::Scan | Job::RefreshScan | Job::RecoverScan) {
            self.last_scan = Instant::now();
        }
        if !matches!(
            j,
            Job::Diagnose | Job::CheckWhisper | Job::Load | Job::BindStorage | Job::RefreshScan
        ) && !self.ready
        {
            self.logs
                .push("Run successful readiness checks before processing".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let mut c = self.config.clone();
        let selected = if let Some(request) = &queued {
            c.include_required_wav = request.wav;
            request.items.keys().cloned().collect()
        } else if matches!(j, Job::Scan | Job::RefreshScan | Job::RecoverScan) {
            HashSet::new()
        } else if matches!(j, Job::Stages(_)) && self.selected.is_empty() {
            self.rows.iter().map(|row| row.media.key.clone()).collect()
        } else {
            self.selected.clone()
        };
        let force = queued.as_ref().map_or(self.force, |r| r.force)
            && !matches!(j, Job::Scan | Job::RefreshScan | Job::RecoverScan);
        self.active_keys = selected.clone();
        self.claimed_batch = queued.is_some();
        self.queue_running = self.claimed_batch;
        self.active_job = j;
        let available = self.stage_ready;
        let forecast_rows = if matches!(j, Job::Stages(_) | Job::Resume) {
            self.rows.clone()
        } else {
            Vec::new()
        };
        self.pause = Arc::new(AtomicBool::new(false));
        let pause = self.pause.clone();
        self.current = Arc::new(queue::CurrentRecording::default());
        self.cancel_confirmation = 0;
        self.cancel_target = None;
        let current = self.current.clone();
        thread::spawn(move || {
            worker(
                c,
                j,
                selected,
                force,
                available,
                forecast_rows,
                tx,
                WorkerControl {
                    queued,
                    cancel,
                    pause,
                    current,
                },
            )
        });
        self.rx = Some(rx);
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let mut plan_saved = false;
        let mut disconnected = false;
        let mut done = None;
        let mut bound = None;
        let mut capacity = None;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(Msg::Check(c)) => self.checks.push(c),
                    Ok(Msg::Thumbnail(key, revision, pixels)) => {
                        if pixels.len() == 160 * 90 * 3 {
                            if self.thumbnails.len() >= 96 {
                                self.thumbnails.clear();
                            }
                            let image = egui::ColorImage::from_rgb([160, 90], &pixels);
                            let texture = ctx.load_texture(
                                "media thumbnail",
                                image,
                                egui::TextureOptions::LINEAR,
                            );
                            self.thumbnails.insert((key, revision), texture);
                        }
                    }
                    Ok(Msg::AnnotationSaved) => {
                        self.annotation_text.clear();
                        self.annotation_refresh = true;
                    }
                    Ok(Msg::NativePreview(key, revision, path, seek, meta)) => {
                        if self.preview_key.as_ref() != Some(&(key.clone(), revision.clone())) {
                            if let (Some(preview), Some(old_key)) =
                                (&self.native_preview, self.preview_key.take())
                            {
                                let ms = preview.position();
                                if self.preview_positions.len() >= 96 {
                                    self.preview_positions.clear();
                                }
                                if ms > 0 {
                                    self.preview_positions.insert(old_key, ms);
                                }
                            }
                            self.native_preview = None;
                            self.preview_meta = None;
                            match native_preview::Preview::new(self.native_parent, &path) {
                                Ok(preview) => {
                                    if seek.is_none() {
                                        if let Some(ms) = self
                                            .preview_positions
                                            .get(&(key.clone(), revision.clone()))
                                        {
                                            preview.seek(*ms);
                                        }
                                    }
                                    self.native_preview = Some(preview);
                                    self.preview_meta = Some(meta);
                                    self.preview_key = Some((key.clone(), revision));
                                    self.preview_title = self
                                        .rows
                                        .iter()
                                        .find(|r| r.media.key == key)
                                        .map(|r| r.media.relative.clone())
                                        .unwrap_or(key);
                                }
                                Err(error) => {
                                    self.preview_key = None;
                                    self.playback_status = format!("{error:#}");
                                }
                            }
                        }
                        if let (Some(preview), Some(ms)) = (&self.native_preview, seek) {
                            preview.seek(ms);
                        }
                        if let Some(preview) = &self.native_preview {
                            preview.play();
                        }
                    }
                    Ok(Msg::StorageCapacity { output, free }) => {
                        capacity = Some((output, free, Instant::now()));
                    }
                    Ok(Msg::PoolCapacity(statuses)) => self.pool_capacity = statuses,
                    Ok(Msg::StorageProbe(key, revision, probe)) => {
                        if let Some(row) = self
                            .rows
                            .iter_mut()
                            .find(|row| row.media.key == key && row.media.revision == revision)
                        {
                            row.storage_probe = Some(probe);
                            self.rows_generation += 1;
                        }
                    }
                    Ok(Msg::StorageBound(identity)) => {
                        bound = Some(identity);
                    }
                    Ok(Msg::Library(mut r)) => {
                        let probes: std::collections::HashMap<_, _> = self
                            .rows
                            .iter()
                            .filter_map(|row| {
                                row.storage_probe.map(|probe| {
                                    ((row.media.key.as_str(), row.media.revision.as_str()), probe)
                                })
                            })
                            .collect();
                        for row in &mut r {
                            row.storage_probe = probes
                                .get(&(row.media.key.as_str(), row.media.revision.as_str()))
                                .copied();
                        }
                        self.selected
                            .retain(|key| r.iter().any(|row| &row.media.key == key));
                        self.rows = r;
                        self.rows_generation += 1;
                        if self.folder_scope.as_ref().is_some_and(|folder| {
                            !self
                                .rows
                                .iter()
                                .any(|row| Path::new(&row.media.relative).starts_with(folder))
                        }) {
                            self.folder_scope = None;
                        }
                        self.library_page = 0;
                    }
                    Ok(Msg::MediaRow(mut updated)) => {
                        if let Some(row) = self
                            .rows
                            .iter_mut()
                            .find(|row| row.media.key == updated.media.key)
                        {
                            if row.media.revision == updated.media.revision {
                                updated.storage_probe = row.storage_probe;
                            }
                            *row = *updated;
                            self.rows_generation += 1;
                        }
                    }
                    Ok(Msg::ReviewLoaded(loaded)) => {
                        let (media, review) = *loaded;
                        if self
                            .transcript_edit
                            .as_ref()
                            .is_some_and(|(id, _)| Some(id) != review.transcript_id.as_ref())
                        {
                            self.transcript_edit = None;
                        }
                        let current = review.history.iter().find(|record| {
                            review::matches_source(
                                record,
                                &media,
                                Some(&review.id),
                                review.image_ocr_id.as_deref().or_else(|| {
                                    review.food_ocr.as_ref().map(|ocr| ocr.id.as_str())
                                }),
                            )
                        });
                        self.review_food_ocr = None;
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
                    Ok(Msg::PlaybackStatus(message)) => self.playback_status = message,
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
                    Ok(Msg::SearchPreferences(result)) => {
                        self.search_preferences_loaded = true;
                        match result {
                            Ok(prefs) => self.search_preferences = prefs,
                            Err(error) => self.evidence_status = error,
                        }
                    }
                    Ok(Msg::SyncPreview(preview)) => self.sync_preview = Some(preview),
                    Ok(Msg::Status(s)) => {
                        self.status_history.push(s.clone());
                        self.logs.push(s);
                        if self.logs.len() > 2000 {
                            self.logs.drain(..1000);
                        }
                    }
                    Ok(Msg::Progress(s, n)) => {
                        self.status_history.push(s.clone());
                        self.progress = (s, n);
                        self.scan_count = None;
                        self.stage_progress = None;
                    }
                    Ok(Msg::ScanCount(n)) => self.scan_count = Some(n),
                    Ok(Msg::PlanSaved(keys)) => {
                        self.active_keys = keys;
                        plan_saved = true;
                    }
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
                        self.status_history.push(label.clone());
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
                    Ok(Msg::BatchFinished(summary)) => {
                        self.batch_summary = Some(summary);
                    }
                    Ok(Msg::RetryState(state)) => self.retry_state = Some(state),
                    Ok(Msg::Done(ok)) => {
                        done = Some(ok);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        self.logs
                            .push("Worker disconnected without completion".into());
                        done = Some(false);
                        break;
                    }
                }
            }
        }
        if plan_saved && self.pending.launching && self.claimed_batch {
            self.edit_queue(|q| {
                q.batches.remove(0);
                q.launching = false;
                Ok(())
            });
        }
        if let Some(identity) = bound {
            let old = serde_json::to_vec(&self.config).ok();
            self.config.output_identity = Some(identity);
            self.invalidate_after_config_edit(old);
        }
        if let Some(capacity) = capacity {
            self.storage_capacity = Some(capacity);
        }
        if done.is_some() {
            self.rx = None;
            self.active_keys.clear();
            if self.claimed_batch
                && self.pending.launching
                && done == Some(false)
                && !disconnected
                && !plan_saved
            {
                self.edit_queue(|q| {
                    q.launching = false;
                    Ok(())
                });
            }
            self.claimed_batch = false;
            if self.queue_running {
                self.queue_running = false;
                if done == Some(true)
                    && !self.pause.load(Ordering::Relaxed)
                    && !self.cancel.load(Ordering::Relaxed)
                    && !self.pending.launching
                    && !self.pending.batches.is_empty()
                {
                    self.start_next();
                } else if !self.pending.batches.is_empty() && self.queue_notice.is_empty() {
                    self.queue_notice =
                        "Queue held · review the batch and choose Start next.".into();
                }
            }
            if done == Some(false)
                && matches!(self.active_job, Job::Stages(_) | Job::Resume)
                && self.batch_summary.is_none()
            {
                self.batch_summary = Some("Batch stopped · see processing logs".into());
            }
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
                    self.ready && passed("Apple Vision still OCR"),
                    self.ready
                        && passed("FFmpeg")
                        && passed("FFprobe")
                        && passed("Frame analysis configuration"),
                ];
                if !self.cancel.load(Ordering::Relaxed)
                    && (passed("WebDAV") || passed("Output and free space"))
                {
                    self.start(Job::Load);
                }
            } else if matches!(self.active_job, Job::BindStorage) && done == Some(true) {
                self.start(Job::Diagnose);
            } else if matches!(self.active_job, Job::Load)
                && done == Some(true)
                && self.ready
                && self.rows.is_empty()
            {
                self.start(Job::RefreshScan);
            } else if matches!(self.active_job, Job::CheckWhisper) {
                self.stage_ready[1] =
                    self.ready && done == Some(true) && !self.cancel.load(Ordering::Relaxed);
            }
        }
    }
}
/// Save the explicitly applied settings to the active configuration. Keep an
/// immutable backup of any existing configuration before replacing its name.
fn save_active_configuration(path: &Path, config: &Config) -> Result<()> {
    let contents = toml::to_string_pretty(config)?;
    if !path.exists() {
        return safety::write_new(path, contents.as_bytes());
    }
    ensure!(
        !fs::symlink_metadata(path)?.file_type().is_symlink(),
        "Configuration must not be a symlink"
    );
    let path = path.canonicalize()?;
    let parent = path.parent().context("Missing configuration directory")?;
    let previous = fs::read(&path)?;
    let backup = parent.join(format!("config-backup-{}.toml", safety::id()));
    safety::write_new(&backup, &previous)?;
    let staged = parent.join(format!(".config-save-{}.toml", safety::id()));
    safety::write_new(&staged, contents.as_bytes())?;
    ensure!(
        fs::read(&path)? == previous,
        "Configuration changed on disk; reload before saving"
    );
    fs::rename(&staged, &path)?;
    Ok(())
}

fn field(ui: &mut egui::Ui, name: &str, value: &mut String, help: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([150., 24.], egui::Label::new(name).wrap());
        let width = ui.available_width().min(440.);
        ui.add(egui::TextEdit::singleline(value).desired_width(width))
            .on_hover_text(help);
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
                "--beam-size; default 12; explores alternative candidate sequences (1–64).",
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
    ui.collapsing("Preset comparison", |ui| {
        use whisper_settings::Preset;
        let id = ui.id().with("preset-choice");
        let mut choice = ui.ctx().data(|data| {
            data.get_temp::<Option<Preset>>(id)
                .flatten()
                .unwrap_or(Preset::Custom)
        });
        egui::ComboBox::from_label("Preset")
            .selected_text(choice.name())
            .show_ui(ui, |ui| {
                for preset in Preset::ALL {
                    ui.selectable_value(&mut choice, preset, preset.name());
                }
            });
        ui.ctx().data_mut(|data| data.insert_temp(id, Some(choice)));
        let changes = choice.diff(w);
        for (field, old, new) in &changes {
            ui.label(format!("{}: {old} → {new}", field.label()));
        }
        if ui
            .add_enabled(!changes.is_empty(), egui::Button::new("Apply preset"))
            .clicked()
        {
            *w = choice.candidate(w);
        }
    });
    ui.collapsing("Whisper parameter reference", |ui| {
        let id = ui.id().with("whisper-help-query");
        let mut query = ui
            .ctx()
            .data(|data| data.get_temp::<String>(id).unwrap_or_default());
        ui.text_edit_singleline(&mut query);
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, query.clone()));
        let query = query.to_lowercase();
        for field in whisper_settings::FIELDS.iter().filter(|field| {
            format!(
                "{} {} {} {}",
                field.label(),
                field.category,
                field.flag,
                field.help
            )
            .to_lowercase()
            .contains(&query)
        }) {
            ui.collapsing(field.label(), |ui| {
                ui.label(field.help);
                ui.monospace(field.flag);
                ui.label(format!(
                    "Factory default: {} · Current: {}",
                    field.default_value(),
                    field.current_value(w)
                ));
            });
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
    ui.collapsing("Transcript verification and formatting", |ui| {
        let verification = &mut c.whisper_verification;
        toggle(ui, "Verify transcription", &mut verification.enabled, "Flag suspicious repeated words, timing anomalies and evidence-supported gaps; retain raw transcription.");
        ui.add_enabled_ui(verification.enabled, |ui| {
            toggle(ui, "Retry suspicious ranges", &mut verification.auto_retry, "Bounded independent recovery attempts preserve candidate versions.");
            toggle(ui, "Repeated phrases", &mut verification.detect_repetition, "Flag repeated patterns for review.");
            toggle(ui, "Speech gaps", &mut verification.detect_gaps, "Use available timed speech evidence to flag potential omissions.");
            toggle(ui, "Timing anomalies", &mut verification.detect_timing, "Flag implausible word rates and timestamp issues.");
            toggle(ui, "Low token probability", &mut verification.detect_low_confidence, "Flag low probability tokens when Whisper supplies evidence. Probability is not recognition accuracy.");
            ui.add_enabled_ui(verification.detect_low_confidence, |ui| {
                ui.add(egui::Slider::new(&mut verification.token_probability_threshold, 0.0..=1.0).text("Token probability threshold"));
            });
            toggle(ui, "Alternate VAD", &mut verification.alternate_vad, "Permit alternate speech gating on recovery candidates.");
            toggle(ui, "Enhanced audio candidates", &mut verification.enhanced_audio, "Try a separately saved, gently filtered WAV on recovery attempts. The original WAV remains available.");
            egui::ComboBox::from_label("Maximum attempts").selected_text(verification.max_attempts.to_string()).show_ui(ui, |ui| {
                for value in [1, 2, 3, 5] { ui.selectable_value(&mut verification.max_attempts, value, value.to_string()); }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Chunk duration"); ui.add(egui::DragValue::new(&mut verification.chunk_seconds).range(10..=30).suffix(" s"));
                ui.label("Overlap"); ui.add(egui::DragValue::new(&mut verification.overlap_seconds).range(2..=5).suffix(" s"));
                ui.label("Maximum word rate"); ui.add(egui::DragValue::new(&mut verification.max_word_rate).range(3..=20).suffix(" words/s"));
            });
            if let Err(error) = verification.validate() { ui.colored_label(egui::Color32::RED, error.to_string()); }
        });
        egui::ComboBox::from_label("Punctuation").selected_text(format!("{:?}", c.punctuation_style)).show_ui(ui, |ui| {
            use transcript_format::PunctuationStyle;
            ui.selectable_value(&mut c.punctuation_style, PunctuationStyle::Original, "Original");
            ui.selectable_value(&mut c.punctuation_style, PunctuationStyle::Minimal, "Minimal");
            ui.selectable_value(&mut c.punctuation_style, PunctuationStyle::None, "None");
        });
    });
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
    fn whisper_presets(&mut self, ui: &mut egui::Ui, draft: &mut Config) {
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
                    match whisper_preset(draft, self.whisper_preset_name.trim(), save) {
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

    fn media_search_filters(ui: &mut egui::Ui, search: &mut library::Search) -> bool {
        let mut changed = false;
        ui.collapsing("Search filters", |ui| {
            for (label, value, hint) in [
                ("Folder contains", &mut search.folder, "Camera Roll"),
                ("Extension", &mut search.extension, "mp4"),
                ("Filename date from", &mut search.from, "YYYY-MM-DD"),
                ("Through", &mut search.through, "YYYY-MM-DD"),
                ("Minimum size", &mut search.min_mib, "e.g. 1 GB"),
                ("Maximum size", &mut search.max_mib, "MiB by default"),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    changed |= ui
                        .add(egui::TextEdit::singleline(value).hint_text(hint))
                        .changed();
                });
            }
            changed |= ui
                .checkbox(&mut search.missing_date, "Only filenames without a date")
                .changed();
            changed |= ui
                .checkbox(&mut search.needs_transcript, "Needs transcript")
                .changed();
            changed |= ui
                .checkbox(&mut search.needs_tags, "Needs classification")
                .changed();
        });
        changed
    }

    fn summary(&self, selected: bool) -> RowSummary {
        if !selected || self.selected.is_empty() {
            let mut cache = self.all_summary.borrow_mut();
            if cache.as_ref().is_none_or(|(version, len, _)| {
                *version != self.rows_generation || *len != self.rows.len()
            }) {
                *cache = Some((
                    self.rows_generation,
                    self.rows.len(),
                    RowSummary::from_rows(&self.rows),
                ));
            }
            return cache.as_ref().unwrap().2;
        }
        let mut cache = self.selected_summary.borrow_mut();
        if cache.as_ref().is_none_or(|(version, len, keys, _)| {
            *version != self.rows_generation || *len != self.rows.len() || keys != &self.selected
        }) {
            *cache = Some((
                self.rows_generation,
                self.rows.len(),
                self.selected.clone(),
                RowSummary::from_rows(
                    self.rows
                        .iter()
                        .filter(|r| self.selected.contains(&r.media.key)),
                ),
            ));
        }
        cache.as_ref().unwrap().3
    }

    fn shared_media_filters(&mut self, ui: &mut egui::Ui, show_sort: bool) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Library folder");
            egui::ComboBox::from_id_salt("library-folder")
                .width(260.)
                .selected_text(self.folder_scope.as_deref().unwrap_or("All folders"))
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(&mut self.folder_scope, None, "All folders")
                        .changed();
                    let folders: std::collections::BTreeSet<_> = self
                        .rows
                        .iter()
                        .flat_map(|row| Path::new(&row.media.relative).ancestors().skip(1))
                        .filter_map(Path::to_str)
                        .filter(|p| !p.is_empty())
                        .collect();
                    for folder in folders {
                        changed |= ui
                            .selectable_value(
                                &mut self.folder_scope,
                                Some(folder.to_owned()),
                                folder,
                            )
                            .changed();
                    }
                });
        });
        changed |= Self::media_search_filters(ui, &mut self.search);
        let summary = self.summary(false);
        ui.horizontal_wrapped(|ui| {
            ui.label("Processing");
            for (state, count) in library::Processing::ALL.into_iter().zip([
                summary.total,
                summary.processing[0],
                summary.processing[1],
                summary.processing[2],
            ]) {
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
            if show_sort {
                egui::ComboBox::from_id_salt("library-sort")
                    .selected_text(self.search.sort.label())
                    .show_ui(ui, |ui| {
                        for sort in library::Sort::ALL {
                            changed |= ui
                                .selectable_value(&mut self.search.sort, sort, sort.label())
                                .changed();
                        }
                    });
            }
            if ui.button("Reset search").clicked() {
                self.search = library::Search::default();
                self.folder_scope = None;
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
        changed
    }

    fn filtered_media(&mut self) -> Result<(Arc<Vec<usize>>, RowSummary), &'static str> {
        let filter = self.search.filter()?;
        let key = LibraryViewKey {
            generation: self.rows_generation,
            len: self.rows.len(),
            search: self.search.clone(),
            folder: self.folder_scope.clone(),
            processing: self.processing_filter,
            category: self.category_filter.clone(),
            tag: self.tag_filter.clone(),
        };
        if self
            .library_view
            .as_ref()
            .is_none_or(|(old, _, _)| old != &key)
        {
            let tag_query = self.tag_filter.trim().to_lowercase();
            let mut filtered: Vec<_> = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| filter.matches(&r.media, r.date, r.transcript, r.tags))
                .filter(|(_, r)| {
                    self.folder_scope
                        .as_ref()
                        .is_none_or(|folder| Path::new(&r.media.relative).starts_with(folder))
                })
                .filter(|(_, r)| {
                    self.processing_filter == library::Processing::All
                        || r.processing() == self.processing_filter
                })
                .filter(|(_, r)| {
                    self.category_filter.is_empty()
                        || r.category.as_deref() == Some(self.category_filter.as_str())
                })
                .filter(|(_, r)| {
                    tag_query.is_empty()
                        || r.tag_names
                            .iter()
                            .any(|t| t.to_lowercase().contains(&tag_query))
                })
                .collect();
            use library::Sort;
            use std::cmp::Reverse;
            match self.search.sort {
                Sort::Path => filtered.sort_by_key(|(_, r)| r.media.relative.as_str()),
                Sort::Newest => filtered.sort_by_key(|(_, r)| (r.date.is_none(), Reverse(r.date))),
                Sort::Oldest => filtered.sort_by_key(|(_, r)| (r.date.is_none(), r.date)),
                Sort::Largest => {
                    filtered.sort_by_key(|(_, r)| (r.media.bytes.is_none(), Reverse(r.media.bytes)))
                }
                Sort::Smallest => {
                    filtered.sort_by_key(|(_, r)| (r.media.bytes.is_none(), r.media.bytes))
                }
            }
            let summary = RowSummary::from_rows(filtered.iter().map(|(_, row)| *row));
            self.library_view = Some((
                key,
                Arc::new(filtered.into_iter().map(|(i, _)| i).collect()),
                summary,
            ));
        }
        let (_, filtered, summary) = self.library_view.as_ref().unwrap();
        Ok((filtered.clone(), *summary))
    }

    fn show_library_page(&mut self, ui: &mut egui::Ui, busy: bool) {
        let page_size: usize = if self.config.library_gallery { 12 } else { 50 };
        if self.shared_media_filters(ui, true) {
            self.library_page = 0;
        }
        let (filtered, summary) = match self.filtered_media() {
            Ok(filtered) => filtered,
            Err(error) => {
                ui.colored_label(egui::Color32::YELLOW, error);
                return;
            }
        };
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    (!busy || self.processing_batch()) && !filtered.is_empty(),
                    egui::Button::new(format!("Select {} matches", filtered.len())),
                )
                .clicked()
            {
                self.selected = filtered
                    .iter()
                    .map(|&i| self.rows[i].media.key.clone())
                    .collect();
            }
            let unfinished = summary.total - summary.processing[2];
            if ui
                .add_enabled(
                    (!busy || self.processing_batch()) && unfinished > 0,
                    egui::Button::new(format!("Select {unfinished} unfinished")),
                )
                .clicked()
            {
                self.selected = filtered
                    .iter()
                    .map(|&i| &self.rows[i])
                    .filter(|r| r.processing() != library::Processing::Complete)
                    .map(|r| r.media.key.clone())
                    .collect();
            }
            let hidden = self.selected.len().saturating_sub(
                filtered
                    .iter()
                    .map(|&i| &self.rows[i])
                    .filter(|r| self.selected.contains(&r.media.key))
                    .count(),
            );
            if hidden > 0 {
                ui.label(format!("{hidden} selected outside these filters"));
            }
        });
        let batch = self.summary(true);
        ui.label(format!(
            "Matching sources · {} files · {} · {} unknown",
            summary.total,
            library::source_size(summary.source_bytes),
            summary.unknown_sizes
        ));
        ui.label(format!(
            "Listed source size · {} files · {} · {} unknown",
            batch.total,
            library::source_size(batch.source_bytes),
            batch.unknown_sizes
        ));
        ui.small("Source sizes from WebDAV metadata.")
            .on_hover_text("Generated output size is unknown until processing completes.");
        if filtered.is_empty() {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.config.library_gallery, false, "List");
                ui.selectable_value(&mut self.config.library_gallery, true, "Gallery");
            });
            ui.add_space(16.);
            if self.rows.is_empty() {
                ui.heading("Library is empty");
                if ui
                    .add_enabled(!busy, egui::Button::new("Refresh library"))
                    .clicked()
                {
                    self.start(Job::RefreshScan);
                }
            } else {
                ui.label("No matching media");
            }
            return;
        }
        let page_count = filtered.len().div_ceil(page_size);
        self.library_page = self.library_page.min(page_count - 1);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.config.library_gallery, false, "List");
            ui.selectable_value(&mut self.config.library_gallery, true, "Gallery");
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
        if self.config.library_gallery {
            let page: Vec<Media> = filtered
                .iter()
                .skip(self.library_page * page_size)
                .take(page_size)
                .map(|&i| self.rows[i].media.clone())
                .collect();
            if ui
                .add_enabled(!busy, egui::Button::new("Load page thumbnails"))
                .clicked()
            {
                self.start_thumbnails(page.clone());
            }
            ui.horizontal_wrapped(|ui| {
                for media in page {
                    ui.push_id(&media.key, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(160.);
                            let key = (media.key.clone(), media.revision.clone());
                            let response = if let Some(texture) = self.thumbnails.get(&key) {
                                ui.add(egui::Image::new(texture).sense(egui::Sense::click()))
                            } else {
                                ui.add_sized([160., 90.], egui::Button::new("No thumbnail"))
                            };
                            let name = Path::new(&media.relative)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(&media.relative);
                            let title = ui.add(
                                egui::Label::new(name)
                                    .sense(egui::Sense::click())
                                    .truncate(),
                            );
                            if response.clicked() || title.clicked() {
                                self.inspected_key = Some(media.key.clone());
                            }
                            let mut selected = self.selected.contains(&media.key);
                            if ui.checkbox(&mut selected, "Select").changed() {
                                if selected {
                                    self.selected.insert(media.key.clone());
                                } else {
                                    self.selected.remove(&media.key);
                                }
                            }
                        });
                    });
                }
            });
            return;
        }
        let saved_counts = summary.saved;
        ui.label(format!("Saved results in matches · WAV {} · Speech {} · Frames {} · OCR {} · Classification {}",
            saved_counts[0], saved_counts[1], saved_counts[2], saved_counts[3], saved_counts[4]));
        ui.small("Done = compatible · Saved = validated, reuse rechecked on Run · Legacy = earlier OCR · N/A = not applicable");
        ui.collapsing("Columns", |ui| {
            for (visible, label) in self.library_columns.iter_mut().zip([
                "Source folder",
                "Processing",
                "WAV",
                "Speech",
                "Frames",
                "OCR",
                "Classify",
                "Review",
                "Category",
                "Tags",
                "Filename date",
                "Size",
                "Duration",
            ]) {
                ui.checkbox(visible, label);
            }
            for (width, label) in
                self.library_widths
                    .iter_mut()
                    .zip(["File width", "Folder width", "Tags width"])
            {
                ui.add(egui::Slider::new(width, 80. ..=400.).text(label));
            }
            if ui.button("Reset columns").clicked() {
                self.library_columns = [true; 13];
                self.library_widths = [190., 145., 180.];
            }
            self.config.library_columns = self.library_columns;
            self.config.library_widths = self.library_widths;
        });
        let mut playback = None;
        egui::ScrollArea::horizontal()
            .id_salt("library-columns")
            .show(ui, |ui| {
                egui::Grid::new("library").striped(true).show(ui, |ui| {
                    ui.strong("Select");
                    if ui.button("File").clicked() {
                        self.search.sort = library::Sort::Path;
                    }
                    ui.strong("Details");
                    for (index, (visible, label)) in self
                        .library_columns
                        .iter()
                        .zip([
                            "Source folder",
                            "Processing",
                            "WAV",
                            "Speech",
                            "Frames",
                            "OCR",
                            "Classify",
                            "Review",
                            "Category",
                            "Tags",
                            "Filename date",
                            "Size",
                            "Duration",
                        ])
                        .enumerate()
                    {
                        if !*visible {
                            continue;
                        }
                        if index == 10 || index == 11 {
                            if ui.button(label).clicked() {
                                self.search.sort = match (index, self.search.sort) {
                                    (10, library::Sort::Newest) => library::Sort::Oldest,
                                    (10, _) => library::Sort::Newest,
                                    (11, library::Sort::Largest) => library::Sort::Smallest,
                                    _ => library::Sort::Largest,
                                };
                            }
                        } else {
                            ui.strong(label);
                        }
                    }
                    ui.end_row();
                    for r in filtered
                        .iter()
                        .skip(self.library_page * page_size)
                        .take(page_size)
                        .map(|&i| &self.rows[i])
                    {
                        let mut selected = self.selected.contains(&r.media.key);
                        let path = Path::new(&r.media.relative);
                        let filename = path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or(&r.media.relative);
                        let folder = path
                            .parent()
                            .and_then(Path::to_str)
                            .filter(|p| !p.is_empty())
                            .unwrap_or("Root");
                        let changed = ui
                            .push_id((&r.media.key, "select"), |ui| {
                                ui.checkbox(&mut selected, "")
                                    .on_hover_text(filename)
                                    .changed()
                            })
                            .inner;
                        let response = ui
                            .push_id((&r.media.key, "file"), |ui| {
                                ui.add_sized(
                                    [self.library_widths[0], 22.],
                                    egui::Button::new(filename).selected(selected).truncate(),
                                )
                                .on_hover_text(&r.media.relative)
                            })
                            .inner;
                        if response.double_clicked() && !busy && !r.media.is_still() {
                            playback = Some(r.media.clone());
                        }
                        if response.clicked() {
                            self.inspected_key = Some(r.media.key.clone());
                            if ui.input(|input| input.modifiers.command) {
                                selected = !selected;
                            } else {
                                self.selected.clear();
                                selected = true;
                            }
                        }
                        if ui
                            .push_id((&r.media.key, "info"), |ui| {
                                ui.selectable_label(
                                    self.inspected_key.as_ref() == Some(&r.media.key),
                                    "Info",
                                )
                                .on_hover_text("File properties")
                                .clicked()
                            })
                            .inner
                        {
                            self.inspected_key = Some(r.media.key.clone());
                        }
                        if changed || selected != self.selected.contains(&r.media.key) {
                            if selected {
                                self.selected.insert(r.media.key.clone());
                            } else {
                                self.selected.remove(&r.media.key);
                            }
                        }
                        if self.library_columns[0] {
                            ui.add_sized(
                                [self.library_widths[1], 22.],
                                egui::Label::new(folder).truncate(),
                            )
                            .on_hover_text(folder);
                        }
                        if self.library_columns[1] {
                            ui.label(r.processing().label());
                        }
                        for index in 0..5 {
                            if !self.library_columns[index + 2] {
                                continue;
                            }
                            let status = r.stage_status(index);
                            let detail = match index {
                                2 => r.vision_frames.map(|count| format!(" ({count})")),
                                3 => r
                                    .ocr_samples
                                    .map(|(ok, total)| format!(" ({ok}/{total})"))
                                    .or_else(|| {
                                        r.legacy_ocr_samples.map(|count| format!(" ({count})"))
                                    }),
                                _ => None,
                            };
                            let text = format!("{status}{}", detail.unwrap_or_default());
                            let response = match status {
                                "Done" | "Saved" | "Review" => ui.strong(text),
                                "Pending" | "N/A" => ui.weak(text),
                                _ => ui.label(text),
                            };
                            if let Some(path) = &r.stage_paths[index] {
                                response.on_hover_text(path.to_string_lossy());
                            }
                        }
                        if self.library_columns[7] {
                            ui.label(match r.approval {
                                Some(true) => "Approved",
                                Some(false) => "Rejected",
                                None if r.tags => "Suggested",
                                None => "Pending",
                            });
                        }
                        if self.library_columns[8] {
                            ui.label(r.category.as_deref().unwrap_or("Pending"));
                        }
                        let tags = r.tag_names.join(", ");
                        if self.library_columns[9] {
                            ui.add_sized(
                                [self.library_widths[2], 22.],
                                egui::Label::new(&tags).truncate(),
                            )
                            .on_hover_text(tags);
                        }
                        if self.library_columns[10] {
                            ui.label(
                                r.date
                                    .map(|date| date.to_string())
                                    .unwrap_or_else(|| "—".into()),
                            );
                        }
                        if self.library_columns[11] {
                            ui.label(
                                r.media
                                    .bytes
                                    .map(|bytes| library::source_size(u128::from(bytes)))
                                    .unwrap_or_else(|| "—".into()),
                            );
                        }
                        if self.library_columns[12] {
                            ui.label(
                                r.duration
                                    .map(|seconds| format!("{seconds:.1} s"))
                                    .unwrap_or_else(|| "—".into()),
                            );
                        }
                        ui.end_row();
                    }
                });
            });
        if let Some(media) = playback {
            self.start_playback(media, None, false, true);
        }
    }
}
impl App {
    fn config_for_media(&self, media: &Media) -> Config {
        let root = self
            .rows
            .iter()
            .find(|row| row.media.key == media.key && row.media.revision == media.revision)
            .map(|row| &row.output_root);
        storage_pool::configurations(&self.config)
            .into_iter()
            .find(|config| {
                root.is_some_and(|root| {
                    config
                        .output_identity
                        .as_ref()
                        .map(|identity| &identity.canonical_path == root)
                        .unwrap_or_else(|| Path::new(&config.output) == root)
                })
            })
            .unwrap_or_else(|| self.config.clone())
    }

    fn start_playback(
        &mut self,
        media: Media,
        at: Option<(u64, bool)>,
        preview: bool,
        default_player: bool,
    ) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        if self.config.integrated_preview && !preview && !default_player && !media.is_still() {
            self.start_native_preview(media, at);
            return;
        }
        let (tx, rx) = mpsc::channel();
        let config = self.config_for_media(&media);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.active_job = Job::Load;
        self.playback_status.clear();
        self.rx = Some(rx);
        self.progress = (
            if preview {
                "Opening preview"
            } else {
                "Opening playback"
            }
            .into(),
            0.,
        );
        self.stage_progress = None;
        self.scan_count = None;
        thread::spawn(move || {
            let result = if default_player {
                player::open_default(
                    &config,
                    root(&config).ok().as_deref(),
                    &media,
                    &cancel,
                    |fraction| {
                        let _ = tx.send(Msg::Progress("Preparing playback copy".into(), fraction));
                    },
                )
            } else {
                Dav::connect(&config, &cancel).and_then(|dav| {
                    player::play(
                        &config,
                        root(&config).ok().as_deref(),
                        &dav,
                        &media,
                        at,
                        preview,
                        &cancel,
                    )
                })
            };
            let message = match &result {
                Ok(()) if default_player => "Opened in default media player".into(),
                Ok(()) => "Playback closed".into(),
                Err(error) => format!("Playback: {error:#}"),
            };
            let _ = tx.send(Msg::Status(message.clone()));
            let _ = tx.send(Msg::PlaybackStatus(message));
            let _ = tx.send(Msg::Done(result.is_ok()));
        });
    }

    fn start_native_preview(&mut self, media: Media, at: Option<(u64, bool)>) {
        if self
            .preview_key
            .as_ref()
            .is_some_and(|(key, revision)| key == &media.key && revision == &media.revision)
        {
            if let (Some(preview), Some(meta)) = (&self.native_preview, &self.preview_meta) {
                if let Some((ms, relative)) = at {
                    match player::seek_seconds(meta, ms, relative) {
                        Ok(seconds) => preview.seek((seconds * 1000.).round() as u64),
                        Err(error) => {
                            self.playback_status = format!("{error:#}");
                            return;
                        }
                    }
                }
                preview.play();
                return;
            }
        }
        let config = self.config_for_media(&media);
        let (tx, rx) = mpsc::channel();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.rx = Some(rx);
        self.active_job = Job::Load;
        self.progress = (
            "Preparing verified preview; remote media may be cached".into(),
            0.,
        );
        self.stage_progress = None;
        self.scan_count = None;
        thread::spawn(move || {
            let result = (|| -> Result<()> {
                let dav = Dav::connect(&config, &cancel)?;
                let path = player::prepare_local(
                    &config,
                    root(&config).ok().as_deref(),
                    &dav,
                    &media,
                    &cancel,
                    |fraction| {
                        let _ = tx.send(Msg::Progress(
                            "Caching original for preview".into(),
                            fraction,
                        ));
                    },
                )?;
                let input = path.to_str().context("Non UTF8 preview path")?;
                let meta = pipeline::probe_input(&config, input, None, &cancel)?;
                let seek = if let Some((ms, relative)) = at {
                    Some((player::seek_seconds(&meta, ms, relative)? * 1000.).round() as u64)
                } else {
                    None
                };
                safety::check_cancel(&cancel)?;
                let _ = tx.send(Msg::NativePreview(
                    media.key,
                    media.revision,
                    path,
                    seek,
                    meta,
                ));
                Ok(())
            })();
            if let Err(error) = &result {
                let _ = tx.send(Msg::PlaybackStatus(format!("{error:#}")));
            }
            let _ = tx.send(Msg::Done(result.is_ok()));
        });
    }

    fn close_native_preview(&mut self) {
        if let (Some(preview), Some(key)) = (&self.native_preview, self.preview_key.take()) {
            let ms = preview.position();
            if self.preview_positions.len() >= 96 {
                self.preview_positions.clear();
            }
            if ms > 0 {
                self.preview_positions.insert(key, ms);
            }
        }
        self.native_preview = None;
        self.preview_meta = None;
    }

    fn start_review(&mut self, media: Media, action: ReviewAction) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let config = self.config_for_media(&media);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.review_status.clear();
        if matches!(
            action,
            ReviewAction::SaveTranscriptEdit { .. }
                | ReviewAction::VerifyTranscript { .. }
                | ReviewAction::Approve { .. }
                | ReviewAction::Reject { .. }
                | ReviewAction::AcceptTranscriptRange { .. }
        ) {
            self.sync_preview = None;
        }
        self.active_job = Job::Load;
        self.progress = ("Reviewing selected media".into(), 0.);
        self.scan_count = None;
        self.stage_progress = None;
        self.rx = Some(rx);
        thread::spawn(move || {
            let result = (|| -> Result<()> {
                let root = root(&config)?;
                let _lock = if matches!(&action, ReviewAction::Load) {
                    None
                } else {
                    Some(safety::lock_configured_root(&root, &config)?)
                };
                let (message, reload) = match action {
                    ReviewAction::Load => (String::new(), true),
                    ReviewAction::SaveTranscriptEdit { id, srt } => {
                        review::save_transcript_edit_locked(
                            &root, &media, &id, &srt, &config, &cancel,
                        )?;
                        (
                            "Edited transcript saved. Refresh dependent classification and index."
                                .into(),
                            true,
                        )
                    }
                    ReviewAction::VerifyTranscript { id, range } => {
                        pipeline::verify_transcript(
                            &config,
                            &root,
                            &media,
                            &id,
                            range,
                            &cancel,
                            |label| {
                                let _ = tx.send(Msg::Progress(label.into(), 0.));
                            },
                        )?;
                        ("Verification version saved".into(), true)
                    }
                    ReviewAction::AcceptTranscriptRange { id, attempt } => {
                        review::accept_transcript_range_locked(
                            &root, &media, &id, attempt, &config, &cancel,
                        )?;
                        (
                            "Transcript version saved. Refresh dependent classification and index."
                                .into(),
                            true,
                        )
                    }
                    ReviewAction::Approve {
                        id,
                        ocr_id,
                        category,
                        labels,
                        note,
                    } => {
                        review::save_category_locked(
                            &root,
                            &media,
                            (&id, ocr_id.as_deref()),
                            Some(&category),
                            &labels,
                            &note,
                            &cancel,
                        )?;
                        ("Review approved".into(), true)
                    }
                    ReviewAction::Reject { id, note } => {
                        review::reject_locked(&root, &media, &id, &note, &cancel)?;
                        ("Review rejected".into(), true)
                    }
                    ReviewAction::ExportMusic { id } => {
                        let path =
                            review::export_music_transcript_locked(&root, &media, &id, &cancel)?;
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
                egui::Button::new("Load selected review"),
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
            let ocr_only = data.food_ocr.as_ref().is_some_and(|ocr| ocr.id == data.id)
                || (media.is_still() && data.image_metadata.is_none());
            ui.label(&media.relative);
            if let Some(metadata) = &data.image_metadata {
                ui.label(format!(
                    "{} × {} px · camera metadata: {} · screenshot metadata: {}",
                    metadata.width,
                    metadata.height,
                    metadata.camera_metadata,
                    metadata.screenshot_metadata
                ));
            }
            if let Some(text) = &data.image_text {
                ui.collapsing("Image text", |ui| {
                    ui.label(text);
                });
            }
            if data.primary_stage == Stage::Classification {
                ui.label(format!("Suggested category: {}", data.category));
                ui.label(format!("Semantic analysis: {}", data.semantic_status));
            }
            if let Some(issue) = &data.semantic_issue {
                ui.collapsing("Semantic analysis error", |ui| {
                    ui.label(issue);
                });
            }
            if let Some(tone) = &data.apparent_tone {
                ui.label(format!("Apparent transcript tone · {tone}"));
            }
            if !media.is_still() {
                let format = match data.sf_status {
                    Some(true) => "Short form",
                    Some(false) => "Non-short form",
                    None => "Format unknown",
                };
                let badge = ui.label(format);
                if let Some(basis) = &data.sf_basis {
                    badge.on_hover_text(basis);
                }
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(format!("Open {} folder", data.primary_stage.folder()))
                    .clicked()
                {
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
            if data.primary_stage == Stage::Classification
                && data.annotated_srt.is_none()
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
                    if let (Some(id), Some(srt)) = (&data.transcript_id, &data.editable_srt) {
                        if let Some((edit_id, text)) = self
                            .transcript_edit
                            .as_mut()
                            .filter(|(edit_id, _)| edit_id == id)
                        {
                            let _ = edit_id;
                            egui::ScrollArea::vertical()
                                .id_salt("edit-transcript")
                                .max_height(250.)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::multiline(text)
                                            .font(egui::TextStyle::Monospace)
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        !busy && text.len() <= 2 * 1024 * 1024,
                                        egui::Button::new("Save edited version"),
                                    )
                                    .clicked()
                                {
                                    requested = Some(ReviewAction::SaveTranscriptEdit {
                                        id: id.clone(),
                                        srt: text.clone(),
                                    });
                                }
                            });
                        } else if ui
                            .add_enabled(!busy, egui::Button::new("Edit subtitles"))
                            .clicked()
                        {
                            self.transcript_edit = Some((id.clone(), srt.clone()));
                        }
                        if self
                            .transcript_edit
                            .as_ref()
                            .is_some_and(|(edit_id, _)| edit_id == id)
                            && ui
                                .add_enabled(!busy, egui::Button::new("Discard edit"))
                                .clicked()
                        {
                            self.transcript_edit = None;
                        }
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
            if let Some(raw) = &data.raw_srt {
                ui.collapsing("Raw transcription", |ui| {
                    ui.add(egui::Label::new(raw).selectable(true));
                });
            }
            if let Some(report) = &data.verification_json {
                ui.collapsing("Transcript verification", |ui| {
                    if let Some((original, enhanced)) = &data.comparison_audio {
                        ui.horizontal(|ui| {
                            for (label, path) in [
                                ("Listen to original WAV", original),
                                ("Listen to enhanced WAV", enhanced),
                            ] {
                                if ui.button(label).clicked() {
                                    if let Err(error) = open_media_file(path) {
                                        self.review_status = format!("{error:#}");
                                    }
                                }
                            }
                        });
                    }
                    if let Some(id) = &data.transcript_id {
                        if ui
                            .add_enabled(!busy, egui::Button::new("Verify saved transcript"))
                            .clicked()
                        {
                            requested = Some(ReviewAction::VerifyTranscript {
                                id: id.clone(),
                                range: None,
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("Range (seconds)");
                            ui.add(
                                egui::DragValue::new(&mut self.transcript_retry_start)
                                    .range(0.0..=data.duration)
                                    .speed(0.1),
                            );
                            ui.add(
                                egui::DragValue::new(&mut self.transcript_retry_end)
                                    .range(0.0..=data.duration)
                                    .speed(0.1),
                            );
                            let start = (self.transcript_retry_start * 1000.).round() as u64;
                            let end = (self.transcript_retry_end * 1000.).round() as u64;
                            if ui
                                .add_enabled(!busy && start < end, egui::Button::new("Retry range"))
                                .clicked()
                            {
                                requested = Some(ReviewAction::VerifyTranscript {
                                    id: id.clone(),
                                    range: Some((start, end)),
                                });
                            }
                        });
                    }
                    for alternative in &data.alternatives {
                        ui.push_id(alternative.attempt, |ui| {
                            ui.collapsing(
                                format!(
                                    "Retry {} · {:.3}–{:.3} s",
                                    alternative.attempt + 1,
                                    alternative.start_ms as f64 / 1000.,
                                    alternative.end_ms as f64 / 1000.
                                ),
                                |ui| {
                                    ui.columns(2, |columns| {
                                        columns[0].label("Current transcript");
                                        if let Some(current) = &data.original_srt {
                                            egui::ScrollArea::vertical()
                                                .id_salt("current-range")
                                                .max_height(160.)
                                                .show(&mut columns[0], |ui| {
                                                    ui.add(
                                                        egui::Label::new(current).selectable(true),
                                                    );
                                                });
                                        }
                                        columns[1].label("Decoded alternative");
                                        egui::ScrollArea::vertical()
                                            .id_salt("candidate-range")
                                            .max_height(160.)
                                            .show(&mut columns[1], |ui| {
                                                ui.add(
                                                    egui::Label::new(&alternative.srt)
                                                        .selectable(true),
                                                );
                                            });
                                    });
                                    if ui
                                        .add_enabled(!busy, egui::Button::new("Accept alternative"))
                                        .clicked()
                                    {
                                        if let Some(id) = &data.transcript_id {
                                            requested = Some(ReviewAction::AcceptTranscriptRange {
                                                id: id.clone(),
                                                attempt: alternative.attempt,
                                            });
                                        }
                                    }
                                },
                            );
                        });
                    }
                    ui.collapsing("Verification report", |ui| {
                        ui.add(egui::Label::new(report).selectable(true));
                    });
                });
            }
            ui.collapsing("Transcript versions", |ui| {
                for version in &data.transcript_versions {
                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "{} · {}",
                            version.id,
                            if version.valid {
                                "Validated"
                            } else {
                                "Invalid"
                            }
                        ));
                        if ui.button("Open version folder").clicked() {
                            if let Err(error) = open_output(&version.folder) {
                                self.review_status = format!("{error:#}");
                            }
                        }
                    });
                }
            });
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
                                let lineage = if review::matches_source(
                                    record,
                                    media,
                                    Some(&data.id),
                                    data.image_ocr_id.as_deref().or_else(|| {
                                        data.food_ocr.as_ref().map(|ocr| ocr.id.as_str())
                                    }),
                                ) {
                                    "Current evidence"
                                } else {
                                    "Earlier evidence"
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
            ui.add_enabled_ui(
                !busy && local_ready && (data.primary_stage == Stage::Classification || ocr_only),
                |ui| {
                    let food_category = if data.sf_status == Some(true) {
                        "SF – food"
                    } else {
                        "Food"
                    };
                    if let Some(ocr) = &data.food_ocr {
                        if ocr.cues.is_empty() {
                            ui.label("No clear food cues in saved OCR");
                        } else {
                            ui.collapsing(
                                format!("OCR food evidence · {} ms interval", ocr.interval_ms),
                                |ui| {
                                    for (at, text) in &ocr.cues {
                                        ui.label(format!("{}  {}", format_time_ms(*at), text));
                                    }
                                    if ui.button(format!("Use {food_category}")).clicked() {
                                        self.approved_category = food_category.into();
                                        self.review_food_ocr = Some(ocr.id.clone());
                                    }
                                },
                            );
                        }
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
                    ui.label("Review notes");
                    ui.text_edit_multiline(&mut self.review_note);
                    ui.horizontal(|ui| {
                        if ui.button("Approve").clicked() {
                            requested = Some(ReviewAction::Approve {
                                id: data.id.clone(),
                                ocr_id: data.image_ocr_id.clone().or_else(|| {
                                    self.review_food_ocr
                                        .clone()
                                        .filter(|_| self.approved_category == food_category)
                                }),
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
                },
            );
            if let Some(action) = requested {
                self.start_review(media.clone(), action);
            }
        }
        if !self.review_status.is_empty() {
            ui.label(&self.review_status);
        }
    }

    fn show_diagnostics(&mut self, ui: &mut egui::Ui, running: bool) {
        ui.heading("Diagnostics");
        if running {
            ui.label("Checking dependencies…");
        } else {
            let state = |ready| if ready { "Ready" } else { "Unavailable" };
            ui.label(format!(
                "Audio: {} · Transcription: {} · Classification: {} · Video OCR: {} · Still OCR: {} · Frames: {}",
                state(self.stage_ready[0]),
                state(self.stage_ready[1]),
                state(self.stage_ready[2]),
                state(self.stage_ready[3]),
                state(self.stage_ready[4]),
                state(self.stage_ready[5])
            ));
        }
        if self
            .checks
            .iter()
            .any(|check| check.label == "Output and free space" && !check.ok)
        {
            ui.label(format!("Output: {}", self.config.output));
            if ui
                .add_enabled(
                    !running && self.rx.is_none(),
                    egui::Button::new("Rebind intended output folder"),
                )
                .clicked()
            {
                self.start(Job::BindStorage);
            }
        }
        if self.config.output_identity.is_some() && !running && self.rx.is_none() {
            if ui.button("Save configuration").clicked() {
                self.config_save_status =
                    match save_active_configuration(Path::new(&self.config_path), &self.config) {
                        Ok(()) => "Saved active configuration. Previous settings backed up.".into(),
                        Err(error) => format!("Save failed: {error:#}"),
                    };
            }
            if !self.config_save_status.is_empty() {
                ui.label(&self.config_save_status);
            }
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
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = frame.window_handle() {
                if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
                    self.native_parent = handle.ns_view.as_ptr();
                }
            }
        }
        self.render(ctx);
    }
}

impl App {
    fn can_run_stages(&self, selected: [bool; 5]) -> bool {
        let summary = self.summary(true);
        let has_video = summary.total > summary.still;
        let has_image = summary.still > 0;
        let resolved = stage_plan::resolve(
            selected_stages(selected),
            self.config.include_required_wav,
            self.config.sound,
        );
        (self.rx.is_none() || self.processing_batch())
            && self.folder_picker.is_none()
            && self.ready
            && self
                .rows
                .iter()
                .all(|row| !row.output_root.as_os_str().is_empty())
            && (!(self.selected.is_empty() || self.selected.len() == self.rows.len())
                || self.confirm_library)
            && self.rows.iter().any(|row| {
                (self.selected.is_empty() || self.selected.contains(&row.media.key))
                    && resolved
                        .iter()
                        .any(|stage| stage.applies_to(row.media.kind))
            })
            && stage_plan::blocked_stages(
                &resolved,
                self.stage_ready,
                has_video,
                has_image,
                self.config.discover_still_images && !self.config.direct_stream,
            )
            .is_empty()
    }

    fn command_enabled(&self, command: ui::commands::Command) -> bool {
        use ui::commands::Command::*;
        let busy = self.rx.is_some() || self.folder_picker.is_some();
        match command {
            RunSelected => !busy && self.can_run_stages(self.stages_selected),
            RunAll => !busy && self.can_run_stages([true; 5]),
            Retry => {
                !busy
                    && self.ready
                    && self
                        .retry_state
                        .as_ref()
                        .is_some_and(|state| state.as_ref().is_ok_and(|count| *count > 0))
            }
            Pause => {
                self.rx.is_some()
                    && matches!(self.active_job, Job::Stages(_) | Job::Resume | Job::Scan)
                    && !self.pause.load(Ordering::Relaxed)
            }
            Cancel => self.rx.is_some(),
            RunDiagnostics | ChooseSource | ChooseOutput | RefreshResults => !busy,
            RefreshLibrary => !busy,
            _ => true,
        }
    }

    fn dispatch_command(&mut self, command: ui::commands::Command) {
        use ui::commands::Command::*;
        if !self.command_enabled(command) {
            return;
        }
        match command {
            RunSelected => self.start(Job::Stages(self.stages_selected)),
            RunAll => self.start(Job::Stages([true; 5])),
            Retry => self.start(Job::Resume),
            Pause => self.pause.store(true, Ordering::Relaxed),
            Cancel => self.cancel_confirmation = 1,
            RunDiagnostics => self.start(Job::Diagnose),
            ChooseSource => self.choose_folder(FolderTarget::MountedSource),
            ChooseOutput => self.choose_folder(FolderTarget::Output),
            RefreshLibrary => self.start(Job::RefreshScan),
            RefreshResults => self.start(Job::Load),
            _ => {
                self.options_open = false;
                self.examples_open = false;
                self.ocr_open = false;
                self.example_verification.reset();
                match command {
                    Library => self.stage_page = 0,
                    Overview => self.stage_page = 4,
                    Processing => self.stage_page = 1,
                    Review => self.stage_page = 2,
                    Timeline | Search => self.stage_page = 3,
                    Ocr => self.ocr_open = true,
                    Examples => {
                        self.examples_open = true;
                        self.example_stages = self.stages_selected;
                        self.example_include_wav = self.config.include_required_wav;
                        self.example_force = self.force;
                    }
                    Settings | Whisper | Storage | Qwen | Thermal | PhotoPrism | Diagnostics => {
                        self.options_open = true;
                        self.tab = match command {
                            Diagnostics => 0,
                            Whisper => 1,
                            Settings => 2,
                            PhotoPrism => 3,
                            Storage => 4,
                            Qwen => 5,
                            Thermal => 7,
                            _ => unreachable!(),
                        };
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
    fn render(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        self.poll_folder_picker();
        #[cfg(target_os = "macos")]
        for command in ui::native_menu::poll(ctx, |command| self.command_enabled(command)) {
            self.dispatch_command(command);
        }
        let busy = self.rx.is_some() || self.folder_picker.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.config.auto_scan && self.ready {
            ctx.request_repaint_after(Duration::from_secs(1));
            if self.last_scan.elapsed()
                >= Duration::from_secs(self.config.scan_minutes.max(1).saturating_mul(60))
            {
                self.start(Job::RefreshScan);
            }
        }
        let job_busy = self.rx.is_some();
        let busy = job_busy || self.folder_picker.is_some();
        let diagnosing = job_busy && matches!(self.active_job, Job::Diagnose | Job::CheckWhisper);
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
            self.command_palette = !self.command_palette;
        }
        if self.command_palette {
            let mut open = true;
            let mut command = None;
            egui::Window::new("Command search")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.command_query)
                            .hint_text("Find a command"),
                    );
                    let query = self.command_query.to_lowercase();
                    for item in std::iter::once(&ui::commands::SETTINGS).chain(
                        ui::commands::GROUPS
                            .iter()
                            .flat_map(|(_, items)| items.iter()),
                    ) {
                        if item.label.to_lowercase().contains(&query)
                            && ui
                                .add_enabled(
                                    self.command_enabled(item.command),
                                    egui::Button::new(item.label),
                                )
                                .clicked()
                        {
                            command = Some(item.command);
                        }
                    }
                });
            self.command_palette = open && command.is_none();
            if let Some(command) = command {
                self.dispatch_command(command);
            }
        }
        if let Some((key, index)) = self.stage_regenerate.clone() {
            if let Some(row) = self.rows.iter().find(|row| row.media.key == key) {
                let stage = RUNNABLE_STAGES[index].0;
                let name = row.media.relative.clone();
                let plan = stage_plan::resolve(
                    vec![stage],
                    self.config.include_required_wav,
                    self.config.sound,
                );
                let readiness = stage_plan::blocked_stages(
                    &plan,
                    self.stage_ready,
                    !row.media.is_still(),
                    row.media.is_still(),
                    self.config.discover_still_images && !self.config.direct_stream,
                );
                egui::Window::new("Regenerate stage")
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.label(format!("{} · {name}", RUNNABLE_STAGES[index].1));
                        ui.label("A new version will be saved. Existing results stay available.");
                        for (_, reason) in &readiness {
                            ui.label(*reason);
                        }
                        if ui.button("Keep existing results").clicked() {
                            self.stage_regenerate = None;
                        }
                        if ui
                            .add_enabled(
                                !busy && self.ready && readiness.is_empty(),
                                egui::Button::new("Regenerate selected stage"),
                            )
                            .clicked()
                        {
                            let previous =
                                std::mem::replace(&mut self.selected, HashSet::from([key.clone()]));
                            let old_force = self.force;
                            self.force = true;
                            self.confirm_library = self.rows.len() == 1;
                            let mut requested = [false; 5];
                            requested[index] = true;
                            self.start(Job::Stages(requested));
                            self.selected = previous;
                            self.force = old_force;
                            self.stage_regenerate = None;
                        }
                    });
            } else {
                self.stage_regenerate = None;
            }
        }
        if self.cancel_confirmation != 0 && job_busy {
            egui::Window::new("Cancel processing").collapsible(false).resizable(false).show(ctx, |ui| {
                if self.cancel_confirmation == 1 {
                    ui.label("Completed artifacts remain saved.");
                    if ui.button("Keep processing").clicked() { self.cancel_confirmation = 0; self.cancel_target = None; }
                    let keys = self.current.active_keys();
                    for key in keys {
                        let name = self.rows.iter().find(|row| row.media.key == key).map(|row| row.media.relative.as_str()).unwrap_or(&key);
                        if ui.button(format!("Cancel current: {name}")).clicked() {
                            self.cancel_target = Some(key.clone()); self.cancel_confirmation = 3;
                        }
                    }
                    if self.current.active_keys().is_empty() && matches!(self.active_job, Job::Stages(_) | Job::Resume) {
                        ui.label("Individual cancellation is unavailable while a shared backend group is active or between recordings.");
                    }
                    if ui.button("Cancel entire batch or active job").clicked() { self.cancel_confirmation = 2; }
                } else if self.cancel_confirmation == 2 {
                    let complete = self.file_progress.iter().filter(|file| file.status == "Completed").count();
                    ui.label(format!("Cancel processing? {} completed, {} unfinished. Completed artifacts remain saved.", complete, self.file_progress.len().saturating_sub(complete)));
                    if ui.button("Keep processing").clicked() { self.cancel_confirmation = 0; }
                    if ui.button("Confirm cancel entire batch").clicked() {
                        self.current.cancel_batch(&self.cancel); self.cancel_confirmation = 0;
                    }
                } else if let Some(key) = self.cancel_target.clone() {
                    let name = self.rows.iter().find(|row| row.media.key == key).map(|row| row.media.relative.as_str()).unwrap_or(&key);
                    ui.label(format!("Cancel {name} and continue with the next recording? Saved stages remain available."));
                    if ui.button("Keep processing").clicked() { self.cancel_confirmation = 0; self.cancel_target = None; }
                    if ui.add_enabled(self.current.is_active(&key), egui::Button::new("Confirm cancel recording")).clicked() {
                        if !self.current.cancel_current(&key) { self.logs.push("Recording already finished; no cancellation sent".into()); }
                        self.cancel_confirmation = 0; self.cancel_target = None;
                    }
                }
            });
        } else if !job_busy {
            self.cancel_confirmation = 0;
            self.cancel_target = None;
        }
        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            if self.options_open {
                ui.horizontal(|ui| {
                    if ui.button("Back to library").clicked() {
                        self.dispatch_command(ui::commands::Command::Library);
                    }
                    ui.heading("Settings");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ribbon::appearance_toggle(ui);
                    });
                });
                return;
            }
            let ribbon_id = egui::Id::new("command-ribbon-tab");
            let mut tab = ctx.data(|data| data.get_temp::<usize>(ribbon_id).unwrap_or(0));
            ui.horizontal_wrapped(|ui| {
                for (index, (label, _)) in ui::commands::RIBBON_TABS.iter().enumerate() {
                    let button =
                        ui.selectable_label(tab == index, egui::RichText::new(*label).strong());
                    if button.clicked() {
                        tab = index;
                    }
                    if tab == index {
                        ui.painter().line_segment(
                            [button.rect.left_bottom(), button.rect.right_bottom()],
                            egui::Stroke::new(2_f32, ui.visuals().selection.bg_fill),
                        );
                    }
                }
                ui.separator();
                if ui.button("Command search").on_hover_text("Cmd+K").clicked() {
                    self.command_palette = true;
                }
                if ui.button("Settings…").clicked() {
                    self.dispatch_command(ui::commands::Command::Settings);
                }
                if ui.button("Examples").clicked() {
                    self.dispatch_command(ui::commands::Command::Examples);
                }
                if self.options_open || self.examples_open || self.ocr_open {
                    if ui.button("Back to library").clicked() {
                        self.dispatch_command(ui::commands::Command::Library);
                    }
                }
            });
            ctx.data_mut(|data| data.insert_temp(ribbon_id, tab));
            ui.separator();
            if let Some((label, _)) = ui::commands::RIBBON_TABS.get(tab) {
                if let Some(command) =
                    ui::commands::ribbon(ui, label, |command| self.command_enabled(command))
                {
                    self.dispatch_command(command);
                }
            }
        });
        egui::TopBottomPanel::bottom("processing-status").show(ctx, |ui| {
            if self.options_open {
                // Settings has its own navigation and appearance control.
            } else if self.examples_open {
                ui.horizontal_wrapped(|ui| {
                    for n in [0, 1, 2, 4, 3] {
                        let (stage, label) = RUNNABLE_STAGES[n];
                        ribbon::stage_checkbox(ui, stage, label, &mut self.example_stages[n]);
                    }
                    ui.checkbox(
                        &mut self.example_include_wav,
                        "Automatically extract required audio",
                    );
                    ui.checkbox(&mut self.example_force, "Reprocess completed stages");
                });
            } else if !self.ocr_open {
                self.show_stage_controls(ui, busy);
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(if diagnosing {
                    "Checking readiness"
                } else if self.ready {
                    "Source and output ready"
                } else {
                    "Source/output readiness not verified"
                });
                if !self.examples_open
                    && (!self.options_open || self.tab == 0)
                    && ribbon::refresh(ui, !busy, "Run diagnostics").clicked()
                {
                    self.start(Job::Diagnose);
                }
                if !self.examples_open && !self.options_open {
                    if self.ready
                        && !self.stage_ready[1]
                        && ui
                            .add_enabled(!busy, egui::Button::new("Check Whisper"))
                            .clicked()
                    {
                        self.start(Job::CheckWhisper);
                    }
                    self.show_retry_action(ui, busy);
                }
                if ui
                    .add_enabled(
                        job_busy && !self.cancel.load(Ordering::Relaxed),
                        egui::Button::new(if job_busy && self.cancel.load(Ordering::Relaxed) {
                            "Cancelling…"
                        } else {
                            "Cancel active job"
                        }),
                    )
                    .clicked()
                {
                    self.cancel_confirmation = 1;
                }
                if job_busy && matches!(self.active_job, Job::Stages(_) | Job::Resume | Job::Scan) {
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
                if job_busy {
                    if let Some((state, age)) = thermal::latest_sample() {
                        if age <= Duration::from_secs(5) {
                            ui.label(format!("Thermal: {state:?}"));
                        } else {
                            ui.label("Thermal sample stale");
                        }
                    }
                }
                if busy {
                    ui.spinner();
                }
            });
            if !self.options_open && !self.examples_open && !self.ocr_open {
                if ui
                    .selectable_label(
                        self.stage_page == 1,
                        if self.pending.batches.is_empty() {
                            "Queue & logs".to_owned()
                        } else {
                            format!("Queue & logs · {} waiting", self.pending.batches.len())
                        },
                    )
                    .clicked()
                {
                    self.stage_page = if self.stage_page == 1 { 0 } else { 1 };
                }
                if !self.queue_notice.is_empty() {
                    ui.label(&self.queue_notice);
                }
                if self.stage_page == 1 {
                    egui::ScrollArea::vertical()
                        .id_salt("queue-details")
                        .max_height(160.)
                        .show(ui, |ui| self.show_activity(ui));
                }
            }
            if !self.playback_status.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&self.playback_status);
                    if ui.button("Dismiss").clicked() {
                        self.playback_status.clear();
                    }
                });
            }
            if self.folder_picker.is_some() {
                ui.label("Choose a folder in the system dialog.");
            } else if job_busy {
                if let Some(count) = self.scan_count {
                    ui.label(format!("Scanning WebDAV · {count} videos found"));
                } else {
                    self.status_history.show(ui);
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
        if self.options_open {
            egui::SidePanel::left("settings-navigation")
                .resizable(true)
                .default_width(200.)
                .show(ctx, |ui| {
                    ui::settings::navigation(ui, &mut self.tab);
                });
        }
        if !self.examples_open && !self.ocr_open && !self.options_open {
            egui::SidePanel::left("workspace-navigation")
                .resizable(false)
                .default_width(158.)
                .show(ctx, |ui| {
                    ui.selectable_value(&mut self.stage_page, 4, "Overview");
                    ui.selectable_value(&mut self.stage_page, 0, "Media Library");
                    ui.selectable_value(&mut self.stage_page, 2, "Classification review");
                    ui.selectable_value(&mut self.stage_page, 3, "Text & timeline");
                });
        }
        if !self.examples_open
            && !self.ocr_open
            && !self.options_open
            && matches!(self.stage_page, 0 | 1)
        {
            self.show_inspector_panel(ctx, busy);
        }
        if !self.config.integrated_preview {
            self.close_native_preview();
        }
        if self.native_preview.is_some() {
            let mut close = false;
            let mut rect = egui::Rect::NOTHING;
            egui::TopBottomPanel::bottom("native-preview")
                .resizable(true)
                .default_height(260.)
                .height_range(140. ..=500.)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong(&self.preview_title);
                        close = ui.button("Close preview").clicked();
                    });
                    let size = ui.available_size();
                    let (_, allocated) = ui.allocate_space(size);
                    rect = allocated;
                });
            if close {
                self.close_native_preview();
            } else if let Some(preview) = &self.native_preview {
                let screen = ctx.screen_rect();
                if screen.width() > 0. && screen.height() > 0. && rect.is_positive() {
                    preview.frame(
                        f64::from((rect.min.x - screen.min.x) / screen.width()),
                        f64::from((rect.min.y - screen.min.y) / screen.height()),
                        f64::from(rect.width() / screen.width()),
                        f64::from(rect.height() / screen.height()),
                        self.command_palette || self.cancel_confirmation != 0,
                    );
                }
            }
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.examples_open {
                    let mut preview_config = self.config.clone();
                    preview_config.include_required_wav = self.example_include_wav;
                    let plan = stage_plan::resolve(
                        selected_stages(self.example_stages),
                        preview_config.include_required_wav,
                        preview_config.sound,
                    );
                    self.show_storage_forecast(ui, &plan, self.example_force, false);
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
                if self.ocr_open {
                    self.show_ocr_page(ui, busy);
                    return;
                }
                if !self.options_open {
                    match self.stage_page {
                        0 => self.show_library(ui, busy),
                        1 => self.show_library(ui, busy),
                        2 => self.show_classification_review(ui, busy),
                        4 => self.show_overview(ui),
                        _ => self.show_evidence(ui, busy),
                    }
                    return;
                }
                match self.tab {
                    0 => self.show_diagnostics(ui, diagnosing),
                    1 => {
                        ui.heading("Whisper configuration");
                        let mut draft = self
                            .whisper_draft
                            .take()
                            .unwrap_or_else(|| self.config.clone());
                        let mut keep_draft = true;
                        ui.add_enabled_ui(!busy, |ui| {
                            whisper_ui(ui, &mut draft, &mut self.whisper_tab);
                            self.whisper_presets(ui, &mut draft);
                            let validation = draft
                                .whisper_settings
                                .args()
                                .and_then(|_| draft.whisper_verification.validate());
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add_enabled(
                                        validation.is_ok(),
                                        egui::Button::new("Apply Whisper settings"),
                                    )
                                    .clicked()
                                {
                                    let previous = serde_json::to_vec(&self.config).ok();
                                    self.config.whisper_settings = draft.whisper_settings.clone();
                                    self.config.whisper_verification =
                                        draft.whisper_verification.clone();
                                    self.config.punctuation_style = draft.punctuation_style;
                                    self.invalidate_after_config_edit(previous);
                                    keep_draft = false;
                                    if self.ready && !self.stage_ready[1] {
                                        self.start(Job::CheckWhisper);
                                    }
                                }
                                if ui.button("Cancel changes").clicked() {
                                    keep_draft = false;
                                }
                                if let Err(error) = &validation {
                                    ui.colored_label(egui::Color32::RED, error.to_string());
                                }
                            });
                        });
                        if keep_draft {
                            self.whisper_draft = Some(draft);
                        }
                    }
                    3 => self.show_photoprism(ui, busy),
                    _ => self.show_settings(ui, busy),
                }
            });
        });
    }
}
impl App {
    fn invalidate_after_config_edit(&mut self, previous: Option<Vec<u8>>) {
        if previous != serde_json::to_vec(&self.config).ok() {
            if let Some(mut old) = previous
                .as_ref()
                .and_then(|bytes| serde_json::from_slice::<Config>(bytes).ok())
            {
                old.whisper_settings = self.config.whisper_settings.clone();
                old.whisper_verification = self.config.whisper_verification.clone();
                old.punctuation_style = self.config.punctuation_style;
                old.whisper = self.config.whisper.clone();
                if serde_json::to_vec(&old).ok() == serde_json::to_vec(&self.config).ok() {
                    self.stage_ready[1] = false;
                    self.checks.retain(|check| {
                        !matches!(check.label.as_str(), "Whisper configuration" | "Metal")
                    });
                    for row in &mut self.rows {
                        if !row.media.is_still() {
                            row.compatible[1] = false;
                            row.compatible[2] = false;
                            row.compatible[4] = false;
                        }
                    }
                    self.rows_generation += 1;
                    self.example_verification.reset();
                    return;
                }
            }
            self.ready = false;
            self.storage_capacity = None;
            self.pool_capacity.clear();
            self.retry_state = None;
            self.stage_ready = [false; 6];
            self.checks.clear();
            self.rows.clear();
            self.rows_generation += 1;
            self.selected.clear();
            self.folder_scope = None;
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

    fn show_storage_forecast(
        &self,
        ui: &mut egui::Ui,
        plan: &[Stage],
        force: bool,
        all_if_empty: bool,
    ) {
        let key = ForecastKey {
            generation: self.rows_generation,
            len: self.rows.len(),
            selected: self.selected.clone(),
            config: serde_json::to_vec(&self.config).unwrap_or_default(),
            plan: plan.to_vec(),
            force,
            all_if_empty,
        };
        let mut cached = self.forecast_view.borrow_mut();
        if cached.as_ref().is_none_or(|(old, _)| old != &key) {
            let inputs = self
                .rows
                .iter()
                .filter(|r| {
                    self.selected.contains(&r.media.key)
                        || (all_if_empty && self.selected.is_empty())
                })
                .map(|r| storage_plan::Input {
                    kind: r.media.kind,
                    source_bytes: r.media.bytes,
                    duration_seconds: r
                        .video_duration
                        .or(r.storage_probe.and_then(|p| p.video_seconds)),
                    audio_duration_seconds: r
                        .audio_duration
                        .or(r.storage_probe.and_then(|p| p.audio_seconds)),
                    bounded_probe: r.storage_probe.is_some(),
                    known_silent: r.no_audio,
                    saved: r.saved_stages(),
                    observed_stage_bytes: r.observed_stage_bytes,
                    interval_ms: (!r.media.is_still()).then(|| self.config.ocr_interval(&r.media)),
                });
            let mut forecast = storage_plan::forecast(&self.config, plan, force, inputs);
            forecast.use_library_observations(
                self.rows
                    .iter()
                    .map(|r| (r.media.kind, r.saved_stages(), r.observed_stage_bytes)),
            );
            *cached = Some((key, forecast));
        }
        let forecast = &cached.as_ref().unwrap().1;
        let capacity = self
            .storage_capacity
            .as_ref()
            .filter(|(output, _, _)| output == &self.config.output)
            .map(|(_, free, at)| (*free, at.elapsed().as_secs()));
        storage_plan::show(ui, forecast, &self.config, capacity);
        if !self.config.overflow_outputs.is_empty() {
            ui.separator();
            ui.strong("Output pool");
            for (path, state) in &self.pool_capacity {
                match state {
                    Ok(free) => {
                        ui.label(format!(
                            "{path} · {} free",
                            library::source_size(u128::from(*free))
                        ));
                    }
                    Err(_) => {
                        ui.label(format!("{path} · unavailable"));
                    }
                }
            }
            ui.small("Each file needs space on one volume. The sum of free space is not a fit guarantee.");
        }
    }

    fn estimate_storage_button(&mut self, ui: &mut egui::Ui, busy: bool) {
        let videos = self
            .rows
            .iter()
            .filter(|row| !row.media.is_still() && self.selected.contains(&row.media.key))
            .count();
        if ui
            .add_enabled(
                !busy && self.ready && videos > 0,
                egui::Button::new("Estimate storage"),
            )
            .on_hover_text("Read bounded metadata from selected videos. No processing or cache.")
            .on_disabled_hover_text("Select videos and verify source readiness.")
            .clicked()
        {
            self.start(Job::EstimateStorage);
        }
    }

    fn show_ocr_page(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.heading("Video/Image OCR");
        if !self.config.discover_still_images {
            ui.label("Enable still-image discovery in Options, then refresh the library.");
        } else if self.config.direct_stream {
            ui.label("Still images require mounted input or explicit caching.");
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Reset OCR options").clicked() {
                self.ocr_tag.clear();
                self.ocr_and_tags = false;
                self.ocr_provisional = false;
                self.ocr_kind = 0;
                self.ocr_saved_filter = None;
            }
        });
        self.shared_media_filters(ui, true);
        ui.horizontal_wrapped(|ui| {
            ui.label("Tags contain (comma-separated)");
            ui.text_edit_singleline(&mut self.ocr_tag);
            ui.checkbox(&mut self.ocr_and_tags, "Match all tags (AND)");
            ui.checkbox(&mut self.ocr_provisional, "Include provisional suggestions");
            if ribbon::refresh(ui, !busy, "Refresh tags").clicked() {
                self.start(Job::Load);
            }
        });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.ocr_kind, 0, "All media");
            ui.selectable_value(&mut self.ocr_kind, 1, "Videos");
            ui.selectable_value(&mut self.ocr_kind, 2, "Still images");
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.ocr_saved_filter, None, "All OCR results");
            ui.selectable_value(&mut self.ocr_saved_filter, Some(true), "OCR complete");
            ui.selectable_value(&mut self.ocr_saved_filter, Some(false), "OCR unfinished");
        });
        let (shared, _) = match self.filtered_media() {
            Ok(view) => view,
            Err(error) => {
                ui.colored_label(egui::Color32::YELLOW, error);
                return;
            }
        };
        let key = OcrViewKey {
            tags: self.ocr_tag.clone(),
            kind: self.ocr_kind,
            saved: self.ocr_saved_filter,
            match_all: self.ocr_and_tags,
            provisional: self.ocr_provisional,
            rules: serde_json::to_vec(&self.config.ocr_rules).unwrap_or_default(),
        };
        if self
            .ocr_view
            .as_ref()
            .is_none_or(|view| !Arc::ptr_eq(&view.shared, &shared) || view.key != key)
        {
            let tags: Vec<_> = self
                .ocr_tag
                .split(',')
                .map(|t| t.trim().to_lowercase())
                .filter(|t| !t.is_empty())
                .collect();
            let matches: Vec<_> = shared
                .iter()
                .copied()
                .filter(|&i| {
                    let row = &self.rows[i];
                    self.tag_filter.is_empty()
                        || ocr_policy::visible_tags(row.approval, self.ocr_provisional)
                })
                .filter(|&i| {
                    let row = &self.rows[i];
                    self.ocr_saved_filter
                        .is_none_or(|want| row.saved_stages()[3] == want)
                })
                .filter(|&i| {
                    self.ocr_kind == 0 || (self.ocr_kind == 2) == self.rows[i].media.is_still()
                })
                .filter(|&i| {
                    let row = &self.rows[i];
                    if tags.is_empty() {
                        return true;
                    }
                    if !ocr_policy::visible_tags(row.approval, self.ocr_provisional) {
                        return false;
                    }
                    let contains = |t: &String| {
                        row.tag_names
                            .iter()
                            .any(|r| r.to_lowercase().contains(t.as_str()))
                    };
                    if self.ocr_and_tags {
                        tags.iter().all(contains)
                    } else {
                        tags.iter().any(contains)
                    }
                })
                .collect();
            let match_keys: HashSet<_> = matches
                .iter()
                .map(|&i| self.rows[i].media.key.clone())
                .collect();
            let recommended: Vec<_> = matches
                .iter()
                .map(|&i| &self.rows[i])
                .filter(|r| {
                    ocr_policy::recommend_for_category(
                        &self.config.ocr_rules,
                        r.media.is_still(),
                        &r.tag_names,
                        r.approval == Some(true),
                        self.ocr_provisional && r.approval.is_none(),
                        r.category.as_deref(),
                    )
                    .0 == ocr_policy::Action::Recommend
                })
                .map(|r| r.media.key.clone())
                .collect();
            self.ocr_view = Some(Arc::new(OcrView {
                shared,
                key,
                matches,
                match_keys,
                recommended,
            }));
        }
        let view = self.ocr_view.as_ref().unwrap().clone();
        let OcrView {
            matches,
            match_keys,
            recommended,
            ..
        } = view.as_ref();
        ui.label(format!("{} recommended", recommended.len()));
        if ui
            .add_enabled(
                !busy && !recommended.is_empty(),
                egui::Button::new("Select recommended media"),
            )
            .clicked()
        {
            self.selected = recommended.iter().cloned().collect();
        }
        ui.label(format!(
            "{} matching media · {} selected (selection may include other filters)",
            matches.len(),
            self.selected.len()
        ));
        if ui
            .add_enabled(
                !busy && !matches.is_empty(),
                egui::Button::new("Select matching media"),
            )
            .clicked()
        {
            self.selected = match_keys.clone();
        }
        if ui
            .add_enabled(!busy, egui::Button::new("Clear selection"))
            .clicked()
        {
            self.selected.clear();
        }
        if ui
            .add_enabled(
                !busy && !self.selected.is_empty(),
                egui::Button::new("Apply approved recommended intervals to selected videos"),
            )
            .clicked()
        {
            for r in &mut self.rows {
                if r.media.is_still()
                    || !self.selected.contains(&r.media.key)
                    || !match_keys.contains(&r.media.key)
                {
                    continue;
                }
                let (action, interval, _) = ocr_policy::recommend_for_category(
                    &self.config.ocr_rules,
                    false,
                    &r.tag_names,
                    r.approval == Some(true),
                    false,
                    r.category.as_deref(),
                );
                if action != ocr_policy::Action::Recommend || r.approval != Some(true) {
                    continue;
                }
                if let Some(ms) = interval {
                    if self.config.set_ocr_interval(&r.media, Some(ms)).is_ok() {
                        r.compatible[3] = false;
                        self.rows_generation += 1;
                    }
                }
            }
            self.example_verification.reset();
        }
        egui::ScrollArea::vertical()
            .id_salt("ocr-targets")
            .max_height(220.)
            .show_rows(ui, 24., matches.len(), |ui, range| {
                for n in range {
                    if let Some(r) = self.rows.get_mut(matches[n]) {
                        let key = &r.media.key;
                        let mut checked = self.selected.contains(key);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !busy,
                                    egui::Checkbox::new(&mut checked, &r.media.relative),
                                )
                                .changed()
                            {
                                if checked {
                                    self.selected.insert(key.clone());
                                } else {
                                    self.selected.remove(key);
                                }
                            }
                            ui.label(if r.media.is_still() {
                                "Still image · manual selection"
                            } else if r.approval == Some(true) {
                                "Video · approved tags"
                            } else {
                                "Video · review tags"
                            });
                            ui.label(if r.ocr_samples.is_some() {
                                "Saved OCR"
                            } else {
                                "No OCR"
                            });
                            let (action, interval, reason) = ocr_policy::recommend_for_category(
                                &self.config.ocr_rules,
                                r.media.is_still(),
                                &r.tag_names,
                                r.approval == Some(true),
                                self.ocr_provisional && r.approval.is_none(),
                                r.category.as_deref(),
                            );
                            ui.label(format!(
                                "{}{}",
                                action.label(),
                                interval.map(|ms| format!(" · {ms} ms")).unwrap_or_default()
                            ))
                            .on_hover_text(reason);
                            if !r.media.is_still() {
                                let mut ms = self.config.ocr_interval(&r.media);
                                if ui
                                    .add_enabled(
                                        !busy,
                                        egui::DragValue::new(&mut ms)
                                            .range(100..=60_000)
                                            .suffix(" ms"),
                                    )
                                    .on_hover_text("Actual video sampling interval")
                                    .changed()
                                {
                                    if self.config.set_ocr_interval(&r.media, Some(ms)).is_ok() {
                                        r.compatible[3] = false;
                                        self.rows_generation += 1;
                                        self.example_verification.reset();
                                    }
                                }
                                if ui
                                    .add_enabled(!busy, egui::Button::new("Default"))
                                    .clicked()
                                {
                                    if self.config.set_ocr_interval(&r.media, None).is_ok() {
                                        r.compatible[3] = false;
                                        self.rows_generation += 1;
                                        self.example_verification.reset();
                                    }
                                }
                            }
                        });
                    }
                }
            });
        ui.label("Per-video intervals apply only to the current source revision. Save a new configuration in Options to persist them. Still images are recognized once.");
        ui.label(format!(
            "Default sampling: {} ms · {}. Change in Options → OCR.",
            self.config.sample_interval_ms,
            if self.config.ocr_file_extraction {
                if self.config.ocr_keep_screenshots {
                    "keep screenshots"
                } else {
                    "temporary screenshots"
                }
            } else {
                "in-memory decoder"
            }
        ));
        self.estimate_storage_button(ui, busy);
        self.show_storage_forecast(ui, &[Stage::Ocr], self.force, false);
        if self.selected.len() == self.rows.len() && !self.selected.is_empty() {
            ui.checkbox(
                &mut self.confirm_library,
                "Confirm entire library (all discovered media)",
            );
        } else {
            self.confirm_library = false;
        }
        let confirmed = self.selected.len() != self.rows.len() || self.confirm_library;
        let visible_selection = self.selected.iter().all(|key| match_keys.contains(key));
        if !visible_selection {
            ui.label("Clear or replace selection before running this filtered set.");
        }
        let selected_ready = self
            .rows
            .iter()
            .filter(|r| self.selected.contains(&r.media.key))
            .all(|r| {
                if r.media.is_still() {
                    self.config.discover_still_images
                        && !self.config.direct_stream
                        && self.stage_ready[4]
                } else {
                    self.stage_ready[3]
                }
            });
        if ui
            .add_enabled(
                !busy
                    && self.ready
                    && selected_ready
                    && !self.selected.is_empty()
                    && confirmed
                    && visible_selection,
                egui::Button::new("Run OCR on selected media"),
            )
            .clicked()
        {
            self.start(Job::Stages([false, false, false, true, false]));
        }
        if ui.button("Review classification").clicked() {
            self.ocr_open = false;
            self.stage_page = 2;
        }
        ui.separator();
        self.show_evidence(ui, busy);
    }

    fn show_stage_controls(&mut self, ui: &mut egui::Ui, busy: bool) {
        let adding = self.processing_batch();
        let busy = busy && !adding;
        let summary = self.summary(true);
        let has_video = summary.total > summary.still;
        let has_image = summary.still > 0;
        // Explicit confirmation is required for whole-library targets.
        let all_targets = self.selected.is_empty() || self.selected.len() == self.rows.len();
        ui.horizontal_wrapped(|ui| {
        ui.add_enabled(!busy && !adding, egui::Checkbox::new(&mut self.config.include_required_wav, "Automatically extract required audio"))
            .on_hover_text("Explicit permission to extract or reuse WAV before speech or enabled sound classification. Also applies to automatic jobs; saved batches retain their stage plan.");
        ui.add_enabled(
            !busy,
            egui::Checkbox::new(&mut self.force, "Reprocess completed stages"),
        ).on_hover_text("Save a separate version of selected stages even if compatible results exist. Old artifacts are preserved; this may require more space.");
        if all_targets {
            ui.add_enabled(
                !busy,
                egui::Checkbox::new(
                    &mut self.confirm_library,
                    "Confirm entire library (all discovered media)",
                ),
            );
        } else {
            self.confirm_library = false;
        }
        });
        let total = summary.total;
        let saved = summary.compatible;

        let library_confirmed = !all_targets || self.confirm_library;
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{total} targets"));
            for n in [0, 1, 2, 4, 3] {
                let (stage, label) = RUNNABLE_STAGES[n];
                let selected = &mut self.stages_selected[n];
                ui.vertical(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        ribbon::stage_checkbox_saved(
                            ui,
                            stage,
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
                let run = ui.add_enabled(
                    self.can_run_stages(self.stages_selected),
                    egui::Button::new(if adding { "Add to queue" } else { "Run" })
                        .min_size(egui::vec2(64., 24.)),
                );
                let all = ui.add_enabled(
                    self.can_run_stages([true; 5]),
                    egui::Button::new(if adding {
                        "Queue all stages"
                    } else {
                        "Run all"
                    })
                    .small(),
                );
                if run
                    .on_disabled_hover_text(
                        "Check at least one stage and verify readiness in Diagnostics.",
                    )
                    .clicked()
                {
                    if adding {
                        self.enqueue(self.stages_selected);
                    } else {
                        self.start(Job::Stages(self.stages_selected));
                    }
                } else if all
                    .on_disabled_hover_text("Verify readiness for all stages in Diagnostics.")
                    .clicked()
                {
                    if adding {
                        self.enqueue([true; 5]);
                    } else {
                        self.start(Job::Stages([true; 5]));
                    }
                }
            });
        });
        let requested = stage_plan::resolve(
            selected_stages(self.stages_selected),
            self.config.include_required_wav,
            self.config.sound,
        );
        ui.horizontal_wrapped(|ui| {
        if !self.ready {
            ui.label("Verify source and output diagnostics.");
        }
        if total == 0 {
            ui.label("No discovered media.");
        }
        if !library_confirmed {
            ui.label("Confirm the entire library or select media.");
        }
        if requested.is_empty() {
            ui.label("Select a processing stage.");
        }
        for (stage, reason) in stage_plan::blocked_stages(
            &requested,
            self.stage_ready,
            has_video,
            has_image,
            self.config.discover_still_images && !self.config.direct_stream,
        ) {
            ui.label(format!("{}: {reason}", stage.folder()));
        }
        if self.config.direct_stream && self.stages_selected[3] {
            ui.label(
                "Text from Video uses the local range bridge in direct-stream mode; may be slower.",
            );
        }
        if self.stages_selected[1] && !self.stages_selected[0] {
            ui.label("Transcribe requires a validated WAV. Select Extract WAV if missing.");
        }
        if stage_plan::needs_wav(&selected_stages(self.stages_selected), self.config.sound)
            && self.config.include_required_wav
        {
            ui.label("Plan includes Extract WAV before other stages; valid matching WAV may be reused unless Force is enabled.");
        }
        });
        let plan = stage_plan::resolve(
            selected_stages(self.stages_selected),
            self.config.include_required_wav,
            self.config.sound,
        );
        ui.horizontal_wrapped(|ui| {
            self.estimate_storage_button(ui, busy);
            ui.menu_button("Storage forecast", |ui| {
                self.show_storage_forecast(ui, &plan, self.force, true);
                if plan.len() != 5 {
                    ui.separator();
                    ui.label("Run all");
                    self.show_storage_forecast(ui, &selected_stages([true; 5]), self.force, true);
                }
            });
        });
    }

    fn show_locations(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.heading("Locations");
        ui.horizontal_wrapped(|ui| {
            ui.strong("WebDAV originals");
            if ui
                .add_enabled(!busy, egui::Button::new("Edit source URL"))
                .clicked()
            {
                self.options_open = true;
                self.tab = 2;
            }
            if ui
                .add_enabled(
                    !self.config.source.is_empty(),
                    egui::Button::new("Copy source URL"),
                )
                .clicked()
            {
                ui.ctx().copy_text(self.config.source.clone());
            }
        });
        ui.label(if self.config.source.is_empty() {
            "Not configured"
        } else {
            &self.config.source
        });
        ui.horizontal_wrapped(|ui| {
            ui.strong("Source folder");
            if ui
                .add_enabled(!busy, egui::Button::new("Choose source folder…"))
                .clicked()
            {
                self.choose_folder(FolderTarget::MountedSource);
            }
            if ui
                .add_enabled(
                    Path::new(&self.config.mounted_source).is_absolute(),
                    egui::Button::new("Open source folder"),
                )
                .clicked()
            {
                if let Err(error) = open_output(Path::new(&self.config.mounted_source)) {
                    self.location_status = format!("Open source: {error:#}");
                }
            }
            if ui
                .add_enabled(
                    !busy && !self.config.mounted_source.is_empty(),
                    egui::Button::new("Use WebDAV cache"),
                )
                .clicked()
            {
                let old = serde_json::to_vec(&self.config).ok();
                self.config.mounted_source.clear();
                self.config.direct_stream = false;
                self.invalidate_after_config_edit(old);
                self.location_status =
                    "WebDAV cache selected. Run diagnostics; save configuration in Options.".into();
            }
        });
        ui.label(if self.config.mounted_source.is_empty() {
            if self.config.direct_stream {
                "Direct WebDAV streaming"
            } else {
                "WebDAV cache (no mounted folder)"
            }
        } else {
            &self.config.mounted_source
        });
        ui.horizontal_wrapped(|ui| {
            ui.strong("Output folder");
            if ui
                .add_enabled(!busy, egui::Button::new("Choose output folder…"))
                .clicked()
            {
                self.choose_folder(FolderTarget::Output);
            }
            if ui
                .add_enabled(
                    Path::new(&self.config.output).is_absolute(),
                    egui::Button::new("Open output folder"),
                )
                .clicked()
            {
                if let Err(error) = open_output(Path::new(&self.config.output)) {
                    self.location_status = format!("Open output: {error:#}");
                }
            }
            if ui
                .add_enabled(
                    !self.config.output.is_empty(),
                    egui::Button::new("Copy output path"),
                )
                .clicked()
            {
                ui.ctx().copy_text(self.config.output.clone());
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Storage settings"))
                .clicked()
            {
                self.options_open = true;
                self.tab = 4;
            }
        });
        ui.label(if self.config.output.is_empty() {
            "Not configured"
        } else {
            &self.config.output
        });
        if !self.location_status.is_empty() {
            ui.label(&self.location_status);
        }
        ui.separator();
    }

    fn show_inspector_panel(&mut self, ctx: &egui::Context, busy: bool) {
        egui::SidePanel::right("media-properties")
            .default_width(380.)
            .width_range(260. ..=620.)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if let Some(key) = self.inspected_key.clone() {
                        self.show_media_inspector(ui, &key, busy);
                    } else {
                        ui.heading("File properties");
                        ui.weak("Select a title or click Info.");
                    }
                });
            });
    }

    fn show_media_inspector(&mut self, ui: &mut egui::Ui, key: &str, busy: bool) {
        ui.horizontal(|ui| {
            ui.heading("File properties");
            if ui
                .button("Close")
                .on_hover_text("Clear file properties")
                .clicked()
            {
                self.inspected_key = None;
            }
        });
        ui.separator();
        let Some(row) = self.rows.iter().find(|r| r.media.key == key).cloned() else {
            ui.label("File no longer listed");
            return;
        };
        ui.strong(&row.media.relative);
        if !row.output_root.as_os_str().is_empty() {
            ui.label(format!("Output: {}", row.output_root.display()));
        }
        ui.label(format!("Processing: {}", row.processing().label()));
        let date_id = ui.make_persistent_id(("processed-date", &row.stage_paths));
        let processed = ui.ctx().data_mut(|data| {
            if let Some(value) = data.get_temp::<String>(date_id) {
                return value;
            }
            let latest = row
                .stage_paths
                .iter()
                .flatten()
                .filter_map(|path| {
                    let metadata = fs::metadata(path.join("manifest.json")).ok()?;
                    metadata.modified().or_else(|_| metadata.created()).ok()
                })
                .max();
            let value = latest
                .and_then(format_processed_date)
                .unwrap_or_else(|| "Not available".into());
            data.insert_temp(date_id, value.clone());
            value
        });
        ui.label(format!("Last processed: {processed}"));
        if let Some(bytes) = row.media.bytes {
            ui.label(format!("Size: {}", library::source_size(u128::from(bytes))));
        }
        if let Some(seconds) = row.duration {
            ui.label(format!("Duration: {seconds:.1} s"));
        }
        if let Some(category) = &row.category {
            ui.label(format!("Category: {category}"));
        }
        if !row.tag_names.is_empty() {
            ui.label(format!("Tags: {}", row.tag_names.join(", ")));
        }
        if ui
            .add_enabled(!busy, egui::Button::new("Open in default media player"))
            .clicked()
        {
            self.start_playback(row.media.clone(), None, false, true);
        }
        if !row.media.is_still() {
            ui.checkbox(
                &mut self.config.integrated_preview,
                "Use integrated preview",
            );
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!busy, egui::Button::new("Play")).clicked() {
                    self.start_playback(row.media.clone(), None, false, false);
                }
                if ui
                    .add_enabled(!busy, egui::Button::new("Preview 10 s"))
                    .clicked()
                {
                    self.start_playback(row.media.clone(), None, true, false);
                }
            });
        }
        ui.separator();
        {
            ui.horizontal_wrapped(|ui| {
                ui.label("Original URL");
                if ui.button("Copy original URL").clicked() {
                    ui.ctx().copy_text(row.media.url.clone());
                }
            });
            ui.label(&row.media.url);
            if !self.config.mounted_source.is_empty()
                && Path::new(&self.config.mounted_source).is_absolute()
            {
                let path = Path::new(&self.config.mounted_source).join(&row.media.relative);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Mounted original");
                    if ui.button("Reveal original in Finder").clicked() {
                        if let Err(error) = reveal_original(&path) {
                            self.location_status = format!("Reveal original: {error:#}");
                        }
                    }
                    if ui.button("Copy original path").clicked() {
                        ui.ctx().copy_text(path.to_string_lossy().into_owned());
                    }
                });
                ui.label(path.to_string_lossy());
            }
            ui.strong("Saved outputs");
            for (index, label) in [
                "WAV",
                "Transcript",
                "Selected frames",
                "OCR",
                "Classification",
            ]
            .into_iter()
            .enumerate()
            {
                ui.push_id(index, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label);
                        ui.strong(row.stage_status(index));
                        if RUNNABLE_STAGES[index].0.applies_to(row.media.kind)
                            && ui
                                .add_enabled(!busy && self.ready, egui::Button::new("Regenerate"))
                                .clicked()
                        {
                            self.stage_regenerate = Some((row.media.key.clone(), index));
                        }
                        if let Some(path) = &row.stage_paths[index] {
                            if ui.button(format!("Open {label} folder")).clicked() {
                                if let Err(error) = open_output(path) {
                                    self.location_status = format!("Open output: {error:#}");
                                }
                            }
                            if ui.button(format!("Copy {label} path")).clicked() {
                                ui.ctx().copy_text(path.to_string_lossy().into_owned());
                            }
                        }
                    });
                    if let Some(path) = &row.stage_paths[index] {
                        ui.label(path.to_string_lossy());
                    }
                });
            }
        }
        if !self.location_status.is_empty() {
            ui.label(&self.location_status);
        }
    }

    fn show_library(&mut self, ui: &mut egui::Ui, busy: bool) {
        if let Some(check) = self
            .checks
            .iter()
            .find(|check| check.label == "Output and free space" && !check.ok)
            .map(|check| check.detail.clone())
        {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, "Output unavailable");
                if ui.button("Storage settings").clicked() {
                    self.dispatch_command(ui::commands::Command::Storage);
                }
                if ui.button("Diagnostics").clicked() {
                    self.dispatch_command(ui::commands::Command::Diagnostics);
                }
            });
            ui.label(check);
        }
        if self
            .rows
            .first()
            .is_some_and(|row| row.output_root.as_os_str().is_empty())
        {
            ui.label("Source listing only · bind output and refresh to restore saved results.");
        }
        if let Some(error) = self
            .checks
            .iter()
            .find(|check| check.label == "WebDAV" && !check.ok)
        {
            ui.colored_label(ui.visuals().warn_fg_color, "WebDAV unavailable");
            ui.label(&error.detail);
        }
        egui::CollapsingHeader::new("Source & output").show(ui, |ui| self.show_locations(ui, busy));
        ui.horizontal_wrapped(|ui| {
            if ribbon::refresh(ui, !busy, "Refresh library")
                .on_hover_text("Rediscover videos over read-only WebDAV; does not run stages.")
                .clicked()
            {
                self.start(Job::RefreshScan);
            }
            if ribbon::refresh(ui, !busy, "Results")
                .on_hover_text("Reload local results without contacting PhotoPrism.")
                .clicked()
            {
                self.start(Job::Load);
            }
            ui.menu_button("More", |ui| {
                for (name, job) in [
                    (
                        "Scan (automatic stages held until storage limits are verified)",
                        Job::Scan,
                    ),
                    ("Recover scan", Job::RecoverScan),
                    ("Benchmark Whisper", Job::Benchmark),
                    ("Benchmark vision", Job::VisionBenchmark),
                ] {
                    let ready = match job {
                        Job::Benchmark => self.stage_ready[1] && self.selected.len() == 1,
                        Job::VisionBenchmark => {
                            self.selected.len() == 1
                                && self.config.vision_model.configured()
                                && self.config.vision_model.backend == "llama.cpp"
                        }
                        _ => true,
                    };
                    let button =
                        ui.add_enabled(!busy && self.ready && ready, egui::Button::new(name));
                    let button = if matches!(job, Job::VisionBenchmark)
                        && self.config.vision_model.backend == "oMLX"
                    {
                        button.on_disabled_hover_text(
                            "Cold/warm benchmark requires app-managed llama.cpp.",
                        )
                    } else if matches!(job, Job::RecoverScan) {
                        button.on_hover_text(
                            "Ignore the previous snapshot. Prior records stay on disk.",
                        )
                    } else {
                        button
                    };
                    if button.clicked() {
                        self.start(job);
                        ui.close_menu();
                    }
                }
            });
        });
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

    fn show_overview(&self, ui: &mut egui::Ui) {
        ui.heading("Library overview");
        let summary = self.summary(false);
        let total = summary.total;
        let states = summary.processing;
        let stages = summary.stage_status;
        ui.label(format!("{total} discovered media"));
        for (label, count) in ["Unprocessed", "Partial", "All stages saved"]
            .into_iter()
            .zip(states)
        {
            ui.add(
                egui::ProgressBar::new(count as f32 / total.max(1) as f32)
                    .text(format!("{label} · {count}")),
            );
        }
        ui.separator();
        ui.heading("Stage completion");
        for (index, (_, label)) in RUNNABLE_STAGES.iter().enumerate() {
            let [done, saved, pending] = stages[index];
            ui.add(
                egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(format!(
                    "{label} · {done} compatible or N/A · {saved} saved/review · {pending} pending"
                )),
            );
        }
        ui.separator();
        ui.heading("Storage");
        ui.label(format!(
            "Listed source media: {} ({} unknown)",
            library::source_size(summary.source_bytes),
            summary.unknown_sizes
        ));
        let plan = stage_plan::resolve(
            selected_stages(self.stages_selected),
            self.config.include_required_wav,
            self.config.sound,
        );
        self.show_storage_forecast(ui, &plan, self.force, true);
    }

    fn show_retry_action(&mut self, ui: &mut egui::Ui, busy: bool) {
        let remaining = self
            .retry_state
            .as_ref()
            .and_then(|state| state.as_ref().ok())
            .copied();
        let enabled = !busy && self.ready && remaining.is_some_and(|count| count > 0);
        let label = match remaining {
            Some(count) if count > 0 => format!("Retry / resume batch ({count})"),
            _ => "Retry / resume batch".into(),
        };
        let reason = if busy {
            "Wait for the active job to finish.".into()
        } else if !self.ready {
            "Run diagnostics after reconnecting storage or changing settings.".into()
        } else {
            match &self.retry_state {
                Some(Err(error)) => error.clone(),
                _ => "No unfinished batch is available. Run diagnostics to refresh saved batches."
                    .into(),
            }
        };
        if ui.add_enabled(
            enabled,
            egui::Button::new(egui::RichText::new(label).strong())
                .fill(if enabled {
                    ui.visuals().selection.bg_fill
                } else {
                    ui.visuals().widgets.inactive.bg_fill
                })
                .min_size(egui::vec2(160., 32.)),
        )
        .on_hover_text("Retry failed and unfinished media from the saved batch, with its original stages and settings.")
        .on_disabled_hover_text(reason)
        .clicked() {
            self.start(Job::Resume);
        }
        if !busy && !self.ready && self.batch_summary.is_some() {
            ui.label("Reconnect storage and run diagnostics to retry.");
        } else if !busy && self.ready {
            if let Some(Err(error)) = &self.retry_state {
                ui.collapsing("Saved batches unavailable", |ui| {
                    ui.add(egui::Label::new(error).selectable(true));
                });
            }
        }
    }

    fn show_activity(&mut self, ui: &mut egui::Ui) {
        self.show_waiting(ui);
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
        ui.heading(match self.tab {
            4 => "Storage",
            5 => "Qwen",
            6 => "OCR",
            7 => "Thermal & GPU",
            _ => "Application settings",
        });
        let old = serde_json::to_vec(&self.config).ok();
        let previous_output = self.config.output.clone();
        let mut bind = false;
        let mut pick = None;
        ui.add_enabled_ui(!busy, |ui| {
            match self.tab {
                4 => {
                    ui.checkbox(&mut self.config.keep_source_audio, "Retain optional source-fidelity audio").on_hover_text("Keep a separate decoded PCM file using original sample rate and channel count. Whisper continues to use mono 16 kHz WAV. Extra storage required.");
                    if storage_fields(ui, &mut self.config) {
                        pick = Some(FolderTarget::Output);
                    }
                    if previous_output != self.config.output { self.config.output_identity = None; }
                    ui.label(if self.config.output_identity.is_some() { "Saved directory identity bound" } else { "Output directory identity not bound" });
                    bind = ui.button("Bind intended output directory").on_hover_text("Only after verifying that this is the intended disk or share. Rebinding after a remount is an explicit decision. Save a new configuration to persist.").clicked();
                    if let Some((output, free, at)) = &self.storage_capacity {
                        if output == &self.config.output {
                            ui.label(format!("Last available space: {} ({} s ago)", library::source_size(u128::from(*free)), at.elapsed().as_secs()));
                        }
                    }
                    ui.separator();
                    ui.heading("Overflow output folders");
                    ui.label("Use registered folders in order when a media item cannot fit above the reserve. Connect network shares in Finder before adding them.");
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Add drive folder…").clicked() { pick = Some(FolderTarget::Overflow(false)); }
                        if ui.button("Add SMB folder…").clicked() { pick = Some(FolderTarget::Overflow(true)); }
                    });
                    let mut move_entry = None;
                    let mut remove_entry = None;
                    let count = self.config.overflow_outputs.len();
                    for (i, entry) in self.config.overflow_outputs.iter().enumerate() {
                        ui.push_id(("overflow", i), |ui| {
                            ui.label(format!("{} · {}", i + 1, entry.output));
                            if let Some((_, status)) = self.pool_capacity.iter().find(|(path, _)| path == &entry.output) {
                                match status {
                                    Ok(free) => { ui.label(format!("Available: {}", library::source_size(u128::from(*free)))); }
                                    Err(error) => { ui.label(format!("Unavailable: {error}")); }
                                }
                            } else { ui.weak("Run diagnostics for available space"); }
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Rebind…").clicked() { pick = Some(FolderTarget::RebindOverflow(i)); }
                                if ui.add_enabled(i > 0, egui::Button::new("Move up")).clicked() { move_entry = Some((i, i - 1)); }
                                if ui.add_enabled(i + 1 < count, egui::Button::new("Move down")).clicked() { move_entry = Some((i, i + 1)); }
                                if ui.button("Remove from pool").on_hover_text("Files remain on the drive; add the folder again to access them.").clicked() { remove_entry = Some(i); }
                            });
                        });
                    }
                    if let Some((a, b)) = move_entry { self.config.overflow_outputs.swap(a, b); }
                    if let Some(i) = remove_entry { self.config.overflow_outputs.remove(i); }
                    if count > 0 && self.config.max_job_mib > 0 {
                        ui.label("A configured maximum job allowance limits each batch to one volume.");
                    }
                },
                5 => vision_settings_ui(ui, &mut self.config),
                6 => ocr_fields(ui, &mut self.config),
                7 => {
                    ui.label("GPU-first protection remains enabled. Critical and unavailable telemetry hold dispatch. Active units may finish before a safe switch.");
                    let p=&mut self.config.thermal_policy;
                    ui.checkbox(&mut p.allow_cpu_fallback,"Allow supported CPU fallback during sustained Serious pressure");
                    ui.horizontal(|ui| { ui.label("Serious cooling delay");ui.add(egui::DragValue::new(&mut p.serious_seconds).range(10..=300).suffix(" s")); });
                    ui.horizontal(|ui| { ui.label("Stable Nominal/Fair recovery");ui.add(egui::DragValue::new(&mut p.recovery_seconds).range(10..=300).suffix(" s")); });
                    if let Err(e)=p.validate(){ui.label(e.to_string());}
                },
                _ => {
                    if application_fields(ui, &mut self.config) {
                        pick = Some(FolderTarget::MountedSource);
                    }
                }
            }
            if !self.location_status.is_empty() { ui.label(&self.location_status); }
            ui.separator();
            ui.label(format!("Active configuration: {}", self.config_path));
            if ui.button("Save configuration").clicked() {
                self.config_save_status = match save_active_configuration(Path::new(&self.config_path), &self.config) {
                    Ok(()) => "Saved active configuration. Previous settings backed up.".into(),
                    Err(error) => format!("Save failed: {error:#}"),
                };
                self.logs.push(self.config_save_status.clone());
            }
            ui.collapsing("Export configuration copy", |ui| {
                field(ui, "Save copy", &mut self.save_path, "Export a separate configuration file.");
                if ui.button("Export copy").clicked() {
                    let result = toml::to_string_pretty(&self.config).map_err(anyhow::Error::from)
                        .and_then(|text| safety::write_new(Path::new(&self.save_path), text.as_bytes()));
                    self.config_save_status = match result {
                        Ok(()) => format!("Exported {}", self.save_path),
                        Err(error) => format!("Export failed: {error:#}"),
                    };
                }
            });
            if !self.config_save_status.is_empty() {
                ui.add(egui::Label::new(&self.config_save_status).selectable(true));
            }
        });

        self.invalidate_after_config_edit(old);
        if bind {
            self.start(Job::BindStorage);
        } else if let Some(target) = pick {
            self.choose_folder(target);
        }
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
fn application_fields(ui: &mut egui::Ui, c: &mut Config) -> bool {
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
    let choose = ui.button("Choose source folder…").clicked();
    toggle(ui, "Discover still images", &mut c.discover_still_images, "Opt in to JPEG, PNG, HEIC/HEIF, TIFF and WebP discovery; rescan to update the library. Animated and multi-image files are rejected by the worker.");
    toggle(ui,"Direct WebDAV range streaming",&mut c.direct_stream,"Experimental; requires strong ETag, byte ranges and exact Content-Length. Blank mount required. No fallback.");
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
    application_processing_fields(ui, c);
    choose
}
fn storage_fields(ui: &mut egui::Ui, c: &mut Config) -> bool {
    field(
        ui,
        "Output root",
        &mut c.output,
        "Existing separate absolute folder; local disk or mounted SMB share.",
    );
    let choose = ui.button("Choose output folder…").clicked();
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
    ui.label("Primary output folder. Create the chosen folder before running Diagnostics.");
    number(
        ui,
        "Minimum free GiB",
        &mut c.min_free_gib,
        "Reserve space, no automatic cleanup.",
    );
    number(ui, "Maximum artifact MiB", &mut c.max_artifact_mib,
        "Per-file logical limit for Rust writers and supervised media tools. Zero disables this cap.");
    number(ui, "Maximum job writes MiB", &mut c.max_job_mib,
        "Cumulative allowance for guarded writes and full child output ceilings, including failed attempts. Requires a positive artifact cap. Zero disables the job allowance. Resume starts a new allowance.");
    choose
}
fn application_processing_fields(ui: &mut egui::Ui, c: &mut Config) {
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
    toggle(ui, "Automatically extract required audio", &mut c.include_required_wav, "Opt in to WAV extraction before speech or enabled sound classification, including automatic jobs.");
    ui.label("Automatic stage preferences are retained, but automatic inference is held until storage limits are verified.");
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
    sound_settings_ui(ui, &mut c.sound_settings);
}
fn ocr_fields(ui: &mut egui::Ui, c: &mut Config) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Sample interval (ms)");
        ui.add(egui::DragValue::new(&mut c.sample_interval_ms).range(100..=60_000));
        for (ms, label) in [(500, "0.5 s"), (700, "0.7 s"), (1000, "1 s"), (2000, "2 s")] {
            if ui.button(label).clicked() {
                c.sample_interval_ms = ms;
            }
        }
    });
    toggle(ui, "Experimental FFmpeg screenshot-file OCR", &mut c.ocr_file_extraction, "Extract lossless PNG screenshots and recognize them with the native file worker. Native validation pending; use disposable media only.");
    ui.add_enabled(c.ocr_file_extraction, egui::Checkbox::new(&mut c.ocr_selected_png_encoding, "Encode only sampled frames (experimental)"))
        .on_hover_text("Uses a persistent FFmpeg PNG encoder for selected raw frames. Disable for the earlier all-frame PNG transport if unsupported; requires native validation.");
    ui.add_enabled(c.ocr_file_extraction, egui::Checkbox::new(&mut c.ocr_keep_screenshots, "Keep extracted screenshots"))
        .on_hover_text("Off: remove only current-attempt screenshots after validated recognition. On: retain one per observed slot; prior exports never removed.");
    egui::CollapsingHeader::new("Tag-based OCR recommendations (manual only)").show(ui, |ui| {
        ui.label("These rules never run OCR or exclude media automatically. Invalid or conflicting rules require review.");
        for (i, rule) in c.ocr_rules.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.text_edit_singleline(&mut rule.tag);
                    egui::ComboBox::from_id_salt("action").selected_text(rule.action.label()).show_ui(ui, |ui| {
                        for action in ocr_policy::Action::ALL { ui.selectable_value(&mut rule.action,action,action.label()); }
                    });
                    ui.add(egui::DragValue::new(&mut rule.interval_ms).range(100..=60_000).suffix(" ms"));
                });
                ui.text_edit_singleline(&mut rule.explanation);
            });
        }
        if ui.button("Add rule").clicked() { c.ocr_rules.push(ocr_policy::Rule { tag:String::new(), action:ocr_policy::Action::Review, interval_ms:1000, explanation:String::new() }); }
        if ui.button("Restore default recommendations").clicked() { c.ocr_rules=ocr_policy::defaults(); }
    });
    toggle(ui, "OCR language correction", &mut c.ocr_language_correction, "Also recognize natural-language spellings; literal readings remain searchable. Disable for faster raw-text recognition.");
}

fn bundle_resources(executable: Option<&Path>) -> Option<PathBuf> {
    let macos = executable?.parent()?;
    let contents = macos.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && contents.parent()?.extension()? == "app")
        .then(|| contents.join("Resources"))
}

/// Runs on a background thread: the system dialog may stay open indefinitely.
fn pick_folder(prompt: &str, initial: &str) -> Result<Option<String>> {
    let initial = if Path::new(initial).is_absolute() && Path::new(initial).is_dir() {
        initial
    } else {
        ""
    };
    let script = r#"on run argv
        try
            if item 2 of argv is "" then
                set picked to choose folder with prompt (item 1 of argv)
            else
                set picked to choose folder with prompt (item 1 of argv) default location (POSIX file (item 2 of argv) as alias)
            end if
            return POSIX path of picked
        on error number -128
            return ""
        end try
    end run"#;
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", script, prompt, initial])
        .output()?;
    ensure!(
        output.status.success(),
        "Folder chooser: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let stdout = String::from_utf8(output.stdout)?;
    let folder = stdout.strip_suffix('\n').unwrap_or(&stdout);
    if folder.is_empty() {
        return Ok(None);
    }
    let path = Path::new(folder);
    ensure!(
        path.is_absolute() && path.is_dir(),
        "Choose an existing folder"
    );
    Ok(Some(
        path.canonicalize()?
            .to_str()
            .context("Folder path is not UTF-8")?
            .to_owned(),
    ))
}

fn open_output(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "Folder path must be absolute");
    let mut child = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Finder"])
        .arg(path)
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn open_media_file(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "Media path must be absolute");
    let mut child = std::process::Command::new("/usr/bin/open")
        .arg(path)
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn reveal_original(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "Original path must be absolute");
    let mut child = std::process::Command::new("/usr/bin/open")
        .args(["-R"])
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
    egui::ComboBox::from_label("Inference backend")
        .selected_text(c.vision_model.backend.as_str())
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut c.vision_model.backend, "oMLX".into(), "oMLX");
            ui.selectable_value(&mut c.vision_model.backend, "llama.cpp".into(), "llama.cpp");
        });
    if c.vision_model.backend == "oMLX" {
        field(
            ui,
            "oMLX URL",
            &mut c.vision_model.base_url,
            "Local server only; run diagnostics after changing.",
        );
        field(
            ui,
            "Vision model ID",
            &mut c.vision_model.model_id,
            "Leave blank to discover a compatible model; diagnostics reports the selected ID.",
        );
    } else {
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
    }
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
        Box::new(|cc| {
            ui::apply_style(&cc.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    )
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn batch_progress_weights_known_durations_and_never_rewinds() {
        let positions = Mutex::new(BatchPositions {
            fractions: vec![0., 0.],
            weights: vec![10., 90.],
            total_weight: 100.,
            completed_weight: 0.,
        });
        assert!((update_batch_progress(&positions, 0, 1.) - 0.1).abs() < 0.001);
        assert!((update_batch_progress(&positions, 0, 0.5) - 0.1).abs() < 0.001);
        assert!((update_batch_progress(&positions, 1, 0.5) - 0.55).abs() < 0.001);
    }

    #[test]
    fn whisper_edit_keeps_storage_ready_and_existing_selection() {
        let mut app = App::empty(Config::default(), "config.toml".into(), "Fixture".into());
        app.ready = true;
        app.stage_ready = [true; 6];
        app.selected.insert("selected-recording".into());
        let previous = serde_json::to_vec(&app.config).ok();
        app.config.whisper_settings.beam += 1;
        app.invalidate_after_config_edit(previous);
        assert!(app.ready);
        assert!(app.stage_ready[0]);
        assert!(!app.stage_ready[1]);
        assert!(app.stage_ready[3]);
        assert!(app.selected.contains("selected-recording"));
    }

    #[test]
    fn save_configuration_updates_active_file_and_keeps_backup() {
        let directory = std::env::temp_dir().join(safety::id());
        fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let path = directory.join("config.toml");
        let original = "min_free_gib = 5\n";
        safety::write_new(&path, original.as_bytes()).unwrap();
        let config = Config {
            min_free_gib: 8,
            ..Config::default()
        };
        save_active_configuration(&path, &config).unwrap();
        let saved: Config = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.min_free_gib, 8);
        let backup = fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|file| {
                file.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("config-backup-")
            })
            .unwrap();
        assert_eq!(fs::read_to_string(backup).unwrap(), original);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn folder_selection_invalidates_readiness_and_preserves_storage_binding_rules() {
        let mut config = Config::default();
        config.output = "/Volumes/Old/Output".into();
        config.output_require_smb = true;
        config.output_identity = Some(safety::OutputIdentity {
            canonical_path: PathBuf::from(&config.output),
            device: "1".into(),
            inode: "2".into(),
        });
        config.direct_stream = true;
        let mut app = App::empty(config, "config.toml".into(), "Fixture".into());
        app.ready = true;
        app.apply_folder(FolderTarget::MountedSource, "/Volumes/Originals".into());
        assert_eq!(app.config.mounted_source, "/Volumes/Originals");
        assert!(!app.config.direct_stream);
        assert!(!app.ready);
        assert!(app.config.output_identity.is_some());
        app.apply_folder(FolderTarget::Output, "/Volumes/New Drive/Results".into());
        assert_eq!(app.config.output, "/Volumes/New Drive/Results");
        assert!(app.config.output_identity.is_none());
        assert!(app.config.output_require_smb);
        assert!(!app.ready);
    }

    #[test]
    fn library_shows_locations_selects_filename_and_reports_saved_stages() {
        use egui::accesskit::{Action, ActionRequest};
        let config = Config {
            source: "https://example.invalid/originals/".into(),
            mounted_source: "/Volumes/Originals".into(),
            output: "/Volumes/Results".into(),
            ..Config::default()
        };
        let mut app = App::empty(config, "config.toml".into(), "Fixture".into());
        app.folder_scope = Some("Camera Roll/2025".into());
        let row = Row {
            output_root: PathBuf::new(),
            media: Media {
                kind: webdav::MediaKind::Video,
                url: "https://example.invalid/originals/Camera%20Roll/2025/clip.mp4".into(),
                relative: "Camera Roll/2025/clip.mp4".into(),
                etag: String::new(),
                modified: String::new(),
                bytes: Some(1234),
                key: "fixture".into(),
                revision: "revision".into(),
                reliable: false,
            },
            compatible: [true, false, false, false, false],
            observed_stage_bytes: [None; 5],
            stage_paths: [
                Some(PathBuf::from("/Volumes/Results/audio/run")),
                None,
                None,
                None,
                None,
            ],
            date: None,
            audio: true,
            transcript: false,
            tags: false,
            category: None,
            vision_frames: None,
            ocr_samples: None,
            legacy_ocr_samples: None,
            tag_names: vec![],
            review: false,
            approval: None,
            duration: None,
            audio_duration: None,
            video_duration: None,
            storage_probe: None,
            no_audio: false,
        };
        assert_eq!(row.stage_status(0), "Done");
        assert_eq!(row.stage_status(1), "Pending");
        let mut other = row.clone();
        other.media.key = "other".into();
        other.media.relative = "Camera Roll/20250/other.mp4".into();
        app.rows = vec![row, other];
        app.selected.insert("other".into());
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440., 1000.),
            )),
            ..Default::default()
        };
        let render = |ctx: &egui::Context, app: &mut App| {
            app.show_inspector_panel(ctx, false);
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    app.show_locations(ui, false);
                    app.show_library(ui, false);
                });
            });
        };
        let frame = ctx.run(input(), |ctx| render(ctx, &mut app));
        let tree = frame.platform_output.accesskit_update.unwrap();
        for label in [
            "Choose source folder…",
            "Choose output folder…",
            "Open output folder",
            "clip.mp4",
        ] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(label)
                        && node.supports_action(Action::Click)),
                "Missing {label}"
            );
        }
        assert!(!tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("other.mp4")));
        let id = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label() == Some("clip.mp4") && node.supports_action(Action::Click)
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
                ..input()
            },
            |ctx| render(ctx, &mut app),
        );
        assert_eq!(app.selected, HashSet::from(["fixture".to_owned()]));
        assert_eq!(app.inspected_key.as_deref(), Some("fixture"));
        let frame = ctx.run(input(), |ctx| render(ctx, &mut app));
        let tree = frame.platform_output.accesskit_update.unwrap();
        for label in [
            "Copy original URL",
            "Reveal original in Finder",
            "Open WAV folder",
        ] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(label)
                        && node.supports_action(Action::Click)),
                "Missing {label}"
            );
        }
        app.selected.clear();
        app.inspected_key = None;
        let frame = ctx.run(input(), |ctx| render(ctx, &mut app));
        let tree = frame.platform_output.accesskit_update.unwrap();
        let id = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Info") && node.supports_action(Action::Click))
            .unwrap()
            .0;
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target: id,
                    data: None,
                })],
                ..input()
            },
            |ctx| render(ctx, &mut app),
        );
        assert_eq!(app.inspected_key.as_deref(), Some("fixture"));
        assert!(app.selected.is_empty());
        app.selected.insert("other".into());
        let frame = ctx.run(input(), |ctx| render(ctx, &mut app));
        let tree = frame.platform_output.accesskit_update.unwrap();
        let close = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Close") && node.supports_action(Action::Click))
            .expect("Inspector close must be accessible")
            .0;
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target: close,
                    data: None,
                })],
                ..input()
            },
            |ctx| render(ctx, &mut app),
        );
        assert!(app.inspected_key.is_none());
        assert_eq!(app.selected, HashSet::from(["other".to_owned()]));
    }

    fn synthetic_library_row(i: usize) -> Row {
        let key = format!("synthetic-{i}");
        Row {
            output_root: PathBuf::new(),
            media: Media {
                kind: webdav::MediaKind::Video,
                url: format!("http://127.0.0.1/{key}.mp4"),
                relative: format!("{key}.mp4"),
                etag: String::new(),
                modified: String::new(),
                bytes: Some(1),
                key,
                revision: String::new(),
                reliable: false,
            },
            compatible: [false; 5],
            observed_stage_bytes: [None; 5],
            stage_paths: std::array::from_fn(|_| None),
            date: None,
            audio: false,
            transcript: false,
            tags: false,
            category: None,
            vision_frames: None,
            ocr_samples: None,
            legacy_ocr_samples: None,
            tag_names: vec![],
            review: false,
            approval: None,
            duration: None,
            audio_duration: None,
            video_duration: None,
            storage_probe: None,
            no_audio: false,
        }
    }

    #[test]
    fn waiting_selection_survives_restart_and_rejects_duplicate_or_changed_work() {
        let folder = std::env::temp_dir().join(safety::id());
        fs::create_dir(&folder).unwrap();
        let mut app = App::empty(
            Config::default(),
            folder.join("config.toml").to_string_lossy().into_owned(),
            "Fixture".into(),
        );
        app.rows = (0..4).map(synthetic_library_row).collect();
        for row in &mut app.rows {
            row.output_root = folder.clone();
        }
        app.ready = true;
        app.stage_ready = [true; 6];
        let (tx, rx) = mpsc::channel();
        app.rx = Some(rx);
        app.active_job = Job::Stages([true; 5]);
        app.active_keys.insert("synthetic-0".into());
        let stages = [true, false, false, false, false];
        app.selected.insert("synthetic-0".into());
        app.enqueue(stages);
        assert!(app.pending.batches.is_empty());
        app.selected = HashSet::from(["synthetic-1".into(), "synthetic-2".into()]);
        app.enqueue(stages);
        assert!(app.selected.is_empty());
        let restored = waiting::Pending::load(&app.queue_path()).unwrap();
        assert_eq!(restored.batches.len(), 1);
        let request = &restored.batches[0];
        assert_eq!(request.items.len(), 2);
        assert_eq!(request.stages, stages);
        app.selected.insert("synthetic-2".into());
        app.enqueue(stages);
        assert_eq!(app.pending.batches.len(), 1);
        app.config.whisper_settings.beam += 1;
        assert!(request
            .validate(&app.config, app.rows.iter().map(|r| &r.media))
            .is_err());
        app.config.whisper_settings.beam -= 1;
        // A failed worker must leave the next request waiting for explicit review.
        tx.send(Msg::Done(false)).unwrap();
        app.poll(&egui::Context::default());
        assert!(app.rx.is_none());
        assert!(!app.queue_running);
        assert_eq!(app.pending.batches.len(), 1);
        let (tx, rx) = mpsc::channel();
        app.rx = Some(rx);
        app.queue_running = true;
        app.rows[1].media.revision = "changed".into();
        tx.send(Msg::Done(true)).unwrap();
        app.poll(&egui::Context::default());
        assert!(app.rx.is_none());
        assert!(app.queue_notice.contains("changed"));
        assert_eq!(app.pending.batches.len(), 1);

        // Simulate a worker handing the first request to the existing retry journal.
        let (tx, rx) = mpsc::channel();
        app.rx = Some(rx);
        app.claimed_batch = true;
        app.queue_running = true;
        app.pending.launching = true;
        tx.send(Msg::PlanSaved(HashSet::from(["synthetic-1".into()])))
            .unwrap();
        tx.send(Msg::Done(false)).unwrap();
        app.poll(&egui::Context::default());
        let saved = waiting::Pending::load(&app.queue_path()).unwrap();
        assert!(saved.batches.is_empty());
        assert!(!saved.launching);
        let mut stale = restored;
        assert!(stale.save(&app.queue_path()).is_err());
    }

    #[test]
    fn storage_estimate_accepts_one_thousand_selected_videos() {
        let mut app = App::empty(Config::default(), "config.toml".into(), "Fixture".into());
        app.ready = true;
        for i in 0..1000 {
            let row = synthetic_library_row(i);
            app.selected.insert(row.media.key.clone());
            app.rows.push(row);
        }
        let context = egui::Context::default();
        context.enable_accesskit();
        let frame = context.run(egui::RawInput::default(), |ctx| app.render(ctx));
        let tree = frame.platform_output.accesskit_update.unwrap();
        assert!(tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Estimate storage")
                && node.supports_action(egui::accesskit::Action::Click)));
    }

    #[test]
    fn large_library_caches_and_invalidates_views() {
        let mut app = App::empty(Config::default(), "config.toml".into(), "Fixture".into());
        app.rows = (0..6300)
            .map(|i| {
                let mut row = synthetic_library_row(i);
                row.media.bytes = Some(if i % 2 == 0 { 1_000_000_001 } else { 1 });
                row
            })
            .collect();
        let started = Instant::now();
        for _ in 0..50 {
            std::hint::black_box(RowSummary::from_rows(&app.rows));
        }
        let uncached = started.elapsed();
        let warm = app.summary(false);
        let started = Instant::now();
        for _ in 0..50 {
            std::hint::black_box(app.summary(false));
        }
        let cached = started.elapsed();
        assert_eq!(warm.total, 6300);
        println!("6300-row summaries, 50 iterations: uncached {uncached:?}; cached {cached:?}");
        let ctx = egui::Context::default();
        let render = |app: &mut App| {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.show_library_page(ui, false));
            });
        };
        app.search.min_mib = "1 GB".into();
        render(&mut app);
        let old = app.library_view.as_ref().unwrap().1.clone();
        assert_eq!(old.len(), 3150);
        render(&mut app);
        assert!(Arc::ptr_eq(&old, &app.library_view.as_ref().unwrap().1));
        app.rows[0].media.bytes = Some(0);
        app.rows_generation += 1;
        render(&mut app);
        assert_eq!(app.library_view.as_ref().unwrap().1.len(), 3149);
        app.search.min_mib.clear();
        render(&mut app);
        assert_eq!(app.library_view.as_ref().unwrap().1.len(), 6300);
        app.selected.insert(app.rows[0].media.key.clone());
        assert_eq!(app.summary(true).total, 1);
    }

    #[test]
    #[ignore = "requires explicitly supplied live WebDAV config; metadata only"]
    fn live_library_size_filter_and_render() -> Result<()> {
        let path =
            std::env::var_os("ORGANIZER_LIVE_CONFIG").context("Set ORGANIZER_LIVE_CONFIG")?;
        let config: Config = toml::from_str(&fs::read_to_string(path)?)?;
        let cancel = AtomicBool::new(false);
        let media = Dav::connect(&config, &cancel)?.scan(&cancel, |_| {})?;
        let mut app = App::empty(Config::default(), "config.toml".into(), "Fixture".into());
        app.rows = media
            .into_iter()
            .enumerate()
            .map(|(index, media)| {
                let mut row = synthetic_library_row(index);
                row.date = library::filename_date(&media.relative);
                row.media = media;
                row
            })
            .collect();
        ensure!(!app.rows.is_empty(), "Live source contains no media");
        app.search.min_mib = "1 GB".into();
        let expected = app
            .rows
            .iter()
            .filter(|row| row.media.bytes.is_some_and(|bytes| bytes >= 1_000_000_000))
            .count();
        let bytes: u128 = app
            .rows
            .iter()
            .filter_map(|row| row.media.bytes.filter(|&size| size >= 1_000_000_000))
            .map(u128::from)
            .sum();
        let ctx = egui::Context::default();
        let started = Instant::now();
        for _ in 0..30 {
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1250., 850.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.show_library_page(ui, false));
                },
            );
            assert!(!frame.shapes.is_empty());
            assert_eq!(app.library_view.as_ref().unwrap().1.len(), expected);
        }
        println!(
            "{} live rows; {expected} at least 1 GB ({}); 30 filtered frames in {:?}",
            app.rows.len(),
            library::source_size(bytes),
            started.elapsed()
        );
        Ok(())
    }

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
                    Stage::Classification,
                    Stage::Ocr,
                ],
            ),
        ] {
            let mut app = App::empty(
                Config::default(),
                "config.toml".into(),
                "Fixture configuration".into(),
            );
            app.ready = true;
            app.stage_ready = [true; 6];
            let media = Media {
                kind: webdav::MediaKind::Video,
                url: "http://127.0.0.1/synthetic.mp4".into(),
                relative: "synthetic.mp4".into(),
                etag: String::new(),
                modified: String::new(),
                bytes: None,
                key: "synthetic-test-selection".into(),
                revision: String::new(),
                reliable: false,
            };
            app.rows.push(Row {
                output_root: PathBuf::from("/fixture/output"),
                media,
                compatible: [false; 5],
                observed_stage_bytes: [None; 5],
                stage_paths: std::array::from_fn(|_| None),
                date: None,
                audio: false,
                transcript: false,
                tags: false,
                category: None,
                vision_frames: None,
                ocr_samples: None,
                legacy_ocr_samples: None,
                tag_names: vec![],
                review: false,
                approval: None,
                duration: None,
                audio_duration: None,
                video_duration: None,
                storage_probe: None,
                no_audio: false,
            });
            app.selected.insert("synthetic-test-selection".into());
            app.confirm_library = true;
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
            let toggled = ctx.run(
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
            let current = toggled.platform_output.accesskit_update.unwrap();
            let id = current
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
    fn retry_action_is_visible_on_processing_screen_and_dispatches_resume() {
        use egui::accesskit::{Action, ActionRequest};
        let mut app = App::empty(Config::default(), "config.toml".into(), "Fixture".into());
        app.ready = true;
        app.stage_page = 1;
        app.retry_state = Some(Ok(3));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440., 900.),
            )),
            ..Default::default()
        };
        let frame = ctx.run(input(), |ctx| app.render(ctx));
        let tree = frame.platform_output.accesskit_update.unwrap();
        let target = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label() == Some("Retry / resume batch (3)")
                    && node.supports_action(Action::Click)
            })
            .expect("Retry action must be accessible on Processing & logs")
            .0;
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target,
                    data: None,
                })],
                ..input()
            },
            |ctx| app.render(ctx),
        );
        assert!(matches!(app.active_job, Job::Resume));
    }

    #[test]
    fn retry_discovery_error_can_be_opened_without_starting_a_job() {
        use egui::accesskit::{Action, ActionRequest};
        let mut app = App::empty(Config::default(), "config.toml".into(), "Fixture".into());
        app.ready = true;
        app.retry_state = Some(Err("Storage unavailable".into()));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let render = |ctx: &egui::Context, app: &mut App| {
            egui::CentralPanel::default().show(ctx, |ui| app.show_retry_action(ui, false));
        };
        let frame = ctx.run(Default::default(), |ctx| render(ctx, &mut app));
        let tree = frame.platform_output.accesskit_update.unwrap();
        let target = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label() == Some("Saved batches unavailable")
                    && node.supports_action(Action::Click)
            })
            .expect("Saved-batch error must be expandable")
            .0;
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target,
                    data: None,
                })],
                ..Default::default()
            },
            |ctx| render(ctx, &mut app),
        );
        let frame = ctx.run(Default::default(), |ctx| render(ctx, &mut app));
        let tree = frame.platform_output.accesskit_update.unwrap();
        assert!(tree
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some("Storage unavailable")));
        assert!(!matches!(app.active_job, Job::Resume));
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
            "Text from Video / Images",
            "Automatically extract required audio",
            "Reprocess completed stages",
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
            .find(|(_, node)| node.label() == Some("Settings…"))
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
            "Diagnostics",
            "Whisper",
            "Processing and application",
            "PhotoPrism",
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
                for screen in 0_usize..15 {
                    app.examples_open = screen == 5;
                    app.ocr_open = screen == 6;
                    app.options_open = screen >= 7;
                    app.stage_page = screen.min(4);
                    app.tab = screen.saturating_sub(7);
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
    fn start_thumbnails(&mut self, media: Vec<Media>) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        let media: Vec<_> = media
            .into_iter()
            .filter(|m| {
                !self
                    .thumbnails
                    .contains_key(&(m.key.clone(), m.revision.clone()))
            })
            .collect();
        if media.is_empty() {
            return;
        }
        let config = self.config.clone();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.active_job = Job::Load;
        self.progress = ("Loading thumbnails".into(), 0.);
        self.stage_progress = None;
        self.scan_count = None;
        thread::spawn(move || {
            let result = (|| -> Result<()> {
                let dav = Dav::connect(&config, &cancel)?;
                for (index, item) in media.iter().enumerate() {
                    safety::check_cancel(&cancel)?;
                    let _ = tx.send(Msg::Progress(
                        format!("Thumbnail · {}", item.relative),
                        index as f32 / media.len() as f32,
                    ));
                    match player::thumbnail(&config, &dav, item, &cancel) {
                        Ok(pixels) => {
                            let _ = tx.send(Msg::Thumbnail(
                                item.key.clone(),
                                item.revision.clone(),
                                pixels,
                            ));
                        }
                        Err(error) => {
                            let _ = tx.send(Msg::Status(format!("{} · {error:#}", item.relative)));
                        }
                    }
                }
                Ok(())
            })();
            if let Err(error) = &result {
                let _ = tx.send(Msg::Status(format!("{error:#}")));
            }
            let _ = tx.send(Msg::Done(result.is_ok()));
        });
    }

    fn search_query(&self) -> search_preferences::Query {
        search_preferences::Query {
            text: self.evidence_query.clone(),
            scope: Some(self.evidence_scope),
            library: self.search.clone(),
            processing: self.processing_filter,
            folder: self.folder_scope.clone(),
            category: self.category_filter.clone(),
            tag: self.tag_filter.clone(),
            favorites_only: self.favorites_only,
        }
    }

    fn restore_search(&mut self, query: search_preferences::Query) {
        self.evidence_query = query.text;
        self.evidence_scope = query.scope.unwrap_or(index::Scope::All);
        self.search = query.library;
        self.processing_filter = query.processing;
        self.folder_scope = query.folder;
        self.category_filter = query.category;
        self.tag_filter = query.tag;
        self.favorites_only = query.favorites_only;
        self.evidence_key = None;
        self.evidence_anchor = None;
        self.evidence_page = 0;
        self.evidence_loaded = false;
    }

    fn change_search_preferences(&mut self, change: search_preferences::Change) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        let config = self.config.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.active_job = Job::Load;
        self.progress = ("Loading search preferences".into(), 0.);
        self.stage_progress = None;
        self.scan_count = None;
        thread::spawn(move || {
            let result = (|| -> Result<search_preferences::Preferences> {
                let (volumes, _) = storage_pool::connected(&config);
                let control = storage_pool::control(&config, &volumes)?;
                let _lock = safety::lock_configured_root(&control.root, &control.config)?;
                let source =
                    safety::hash_bytes(&serde_json::to_vec(&(&config.source, &config.username))?);
                search_preferences::update(&control.root, &source, change)
            })();
            let ok = result.is_ok();
            let _ = tx.send(Msg::SearchPreferences(result.map_err(|e| format!("{e:#}"))));
            let _ = tx.send(Msg::Done(ok));
        });
    }

    fn start_evidence(&mut self) {
        if self.rx.is_some() || self.folder_picker.is_some() {
            return;
        }
        let shared_active = self.search != library::Search::default()
            || self.folder_scope.is_some()
            || self.processing_filter != library::Processing::All
            || !self.category_filter.is_empty()
            || !self.tag_filter.is_empty();
        let mut filtered_keys: Option<HashSet<_>> =
            if self.ocr_open && self.evidence_key.is_none() && self.ocr_view.is_some() {
                self.ocr_view.as_ref().map(|view| view.match_keys.clone())
            } else if self.evidence_key.is_none() && shared_active {
                match self.filtered_media() {
                    Ok((indices, _)) => Some(
                        indices
                            .iter()
                            .map(|&i| self.rows[i].media.key.clone())
                            .collect(),
                    ),
                    Err(error) => {
                        self.evidence_status = error.into();
                        return;
                    }
                }
            } else {
                None
            };
        if self.favorites_only && self.evidence_key.is_none() {
            let favorites = &self.search_preferences.favorites;
            match &mut filtered_keys {
                Some(keys) => keys.retain(|key| favorites.contains(key)),
                None => filtered_keys = Some(favorites.iter().cloned().collect()),
            }
        }
        let recent = (self.evidence_key.is_none() && !self.evidence_query.trim().is_empty())
            .then(|| self.search_query());
        let config = self.config.clone();
        let mut routes: std::collections::HashMap<_, _> = self
            .rows
            .iter()
            .map(|r| (r.media.key.clone(), r.output_root.clone()))
            .collect();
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
                let (volumes, _) = storage_pool::connected(&config);
                let control = storage_pool::control(&config, &volumes)?;
                let root = control.root;
                let _lock = safety::lock_configured_root(&root, &control.config)?;
                let source =
                    safety::hash_bytes(&serde_json::to_vec(&(&config.source, &config.username))?);
                let mut media =
                    index::load_pool_scan(volumes.iter().map(|v| v.root.as_path()), &source)?;
                if !config.discover_still_images {
                    media.retain(|m| !m.is_still());
                }
                for m in &media {
                    if !routes
                        .get(&m.key)
                        .is_some_and(|path| volumes.iter().any(|v| &v.root == path))
                    {
                        let row = best_media_row(
                            &config,
                            &volumes,
                            m,
                            &reuse_preview::Profiles::default(),
                            &cancel,
                        )?;
                        routes.insert(m.key.clone(), row.output_root);
                    }
                }
                let (evidence, total) = index::search_evidence_pooled(
                    &root,
                    &media,
                    Some(&routes),
                    filtered_keys.as_ref(),
                    scope,
                    &query,
                    key.as_deref(),
                    anchor,
                    tracks,
                    page,
                    &cancel,
                    |n, total| {
                        let _ = tx.send(Msg::Progress(
                            format!("Checking/indexing evidence · {n}/{total} media"),
                            if total == 0 {
                                0.
                            } else {
                                n as f32 / total as f32
                            },
                        ));
                    },
                )?;
                let _ = tx.send(Msg::Evidence(evidence, total));
                if let Some(query) = recent {
                    let prefs = search_preferences::update(
                        &root,
                        &source,
                        search_preferences::Change::Recent(query),
                    );
                    let _ = tx.send(Msg::SearchPreferences(prefs.map_err(|e| format!("{e:#}"))));
                }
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
        let mut preference_change = None;
        if !self.ocr_open {
            if let Some(media) = self
                .evidence_key
                .as_ref()
                .and_then(|key| self.rows.iter().find(|r| &r.media.key == key))
                .filter(|r| !r.media.is_still())
                .and_then(|r| r.duration.map(|duration| (r.media.clone(), duration)))
            {
                ui.collapsing("Add bookmark or note", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Seconds");
                        ui.add(
                            egui::DragValue::new(&mut self.annotation_seconds)
                                .range(0. ..=media.1)
                                .speed(0.1),
                        );
                        ui.text_edit_singleline(&mut self.annotation_text);
                        let ms = (self.annotation_seconds * 1000.).round() as u64;
                        let valid = (ms as f64) < media.1 * 1000.;
                        if ui
                            .add_enabled(!busy && valid, egui::Button::new("Bookmark"))
                            .clicked()
                        {
                            let text = if self.annotation_text.trim().is_empty() {
                                format!("Bookmark {}", format_time_ms(ms))
                            } else {
                                self.annotation_text.clone()
                            };
                            self.save_annotation(media.0.clone(), media.1, ms, text);
                        }
                    });
                });
            }
        }
        if self.evidence_key.is_none() && !self.ocr_open {
            ui.collapsing("Saved searches and favorites", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Search name");
                    ui.text_edit_singleline(&mut self.saved_search_name);
                    if ui
                        .add_enabled(
                            !busy && !self.saved_search_name.trim().is_empty(),
                            egui::Button::new("Save search"),
                        )
                        .clicked()
                    {
                        preference_change = Some(search_preferences::Change::Save(
                            self.saved_search_name.clone(),
                            self.search_query(),
                        ));
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Reload saved searches"))
                        .clicked()
                    {
                        preference_change = Some(search_preferences::Change::Load);
                    }
                });
                for (name, query) in self.search_preferences.saved.clone() {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!busy, egui::Button::new(&name)).clicked() {
                            self.restore_search(query);
                            run = true;
                        }
                        if ui.add_enabled(!busy, egui::Button::new("Remove")).clicked() {
                            preference_change = Some(search_preferences::Change::Remove(name));
                        }
                    });
                }
                ui.collapsing("Recent searches", |ui| {
                    for query in self.search_preferences.recent.clone() {
                        if ui
                            .add_enabled(!busy, egui::Button::new(&query.text))
                            .clicked()
                        {
                            self.restore_search(query);
                            run = true;
                        }
                    }
                });
            });
            if ui
                .add_enabled(
                    !busy,
                    egui::Checkbox::new(&mut self.favorites_only, "Favorites only"),
                )
                .changed()
            {
                changed = true;
                run = true;
            }
        }
        if self.evidence_key.is_none() && !self.ocr_open {
            ui.horizontal(|ui| {
                ui.label("Filename");
                changed |= ui.text_edit_singleline(&mut self.search.text).changed();
            });
            changed |= self.shared_media_filters(ui, false);
        }
        ui.horizontal_wrapped(|ui| {
            if self.evidence_key.is_some() {
                if ui
                    .add_enabled(!busy, egui::Button::new("All media"))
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
        let mut playback = None;
        egui::Grid::new("evidence-table")
            .num_columns(5)
            .striped(true)
            .show(ui, |ui| {
                for h in ["Favorite", "Media", "Source", "Time", "Text"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (n, e) in self.evidence.iter().enumerate() {
                    ui.push_id((e.key.as_str(), e.start, n), |ui| {
                        let favorite = self.search_preferences.favorites.contains(&e.key);
                        if ui
                            .add_enabled(!busy, egui::Button::new(if favorite { "★" } else { "☆" }))
                            .on_hover_text(if favorite {
                                "Remove favorite"
                            } else {
                                "Mark favorite"
                            })
                            .clicked()
                        {
                            preference_change =
                                Some(search_preferences::Change::Favorite(e.key.clone()));
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new(&e.filename))
                            .on_hover_text("Open media evidence")
                            .clicked()
                        {
                            target = Some((
                                e.key.clone(),
                                if matches!(e.time_basis.as_str(), "audio_relative" | "image")
                                    || e.source == "filename"
                                {
                                    None
                                } else {
                                    Some(e.start)
                                },
                            ));
                        }
                        ui.label(e.label());
                        if e.time_basis == "image" {
                            ui.label("Image (no timestamp)");
                        } else if e.source == "filename" {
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
                            let response = ui
                                .horizontal(|ui| {
                                    let label = ui.label(label);
                                    if matches!(
                                        e.time_basis.as_str(),
                                        "video_sample" | "audio_estimated"
                                    ) && ui
                                        .add_enabled(!busy, egui::Button::new("Play here"))
                                        .clicked()
                                    {
                                        playback = Some((
                                            e.key.clone(),
                                            e.start,
                                            e.time_basis == "video_sample",
                                        ));
                                    }
                                    label
                                })
                                .inner;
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
        if let Some((key, at, relative)) = playback {
            if let Some(media) = self
                .rows
                .iter()
                .find(|r| r.media.key == key)
                .map(|r| r.media.clone())
            {
                self.start_playback(media, Some((at, relative)), false, false);
                return;
            }
        }
        if let Some((key, start)) = target {
            self.annotation_seconds = start.unwrap_or(0) as f64 / 1000.;
            self.evidence_key = Some(key);
            self.evidence_anchor = start;
            self.evidence_scope = index::Scope::All;
            self.evidence_tracks = [true; 3];
            self.evidence_query.clear();
            self.evidence_page = 0;
            run = true;
        }
        if self.annotation_refresh && !busy {
            self.annotation_refresh = false;
            self.start_evidence();
        } else if let Some(change) = preference_change {
            self.change_search_preferences(change);
        } else if run {
            self.start_evidence();
        } else if !busy
            && !self.search_preferences_loaded
            && self.evidence_key.is_none()
            && !self.ocr_open
        {
            self.search_preferences_loaded = true;
            self.change_search_preferences(search_preferences::Change::Load);
        }
    }
}
fn format_processed_date(time: std::time::SystemTime) -> Option<String> {
    let seconds: libc::time_t = time
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs()
        .try_into()
        .ok()?;
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    if unsafe { libc::localtime_r(&seconds, local.as_mut_ptr()) }.is_null() {
        return None;
    }
    let local = unsafe { local.assume_init() };
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.tm_year + 1900,
        local.tm_mon + 1,
        local.tm_mday,
        local.tm_hour,
        local.tm_min
    ))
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
