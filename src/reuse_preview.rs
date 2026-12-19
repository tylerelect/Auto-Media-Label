//! Explicit local compatibility check. It never processes media, contacts WebDAV,
//! starts inference, downloads models or writes output. Runtime source verification
//! and the actual stage pipeline remain authoritative.
use crate::{
    config::Config,
    ocr,
    pipeline::{self, Saved, Stage},
    safety, vision,
    webdav::{self, Media},
};
use anyhow::{ensure, Context, Result};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, OnceLock},
};

#[derive(Clone, Debug)]
pub enum Decision {
    Reuse(Saved),
    New(&'static str),
    Blocked(String),
    Conditional(String),
}
impl Decision {
    pub fn label(&self) -> String {
        match self {
            Self::Reuse(s) => format!(
                "Reuse candidate: {} (source rechecked at execution)",
                s.artifact.id
            ),
            Self::New(reason) => format!("New run: {reason}"),
            Self::Blocked(reason) => format!("Blocked: {reason}"),
            Self::Conditional(reason) => format!("Conditional: {reason}"),
        }
    }
    fn changes_parent(&self) -> bool {
        !matches!(self, Self::Reuse(_))
    }
}
#[derive(Default)]
pub struct Profiles {
    audio: OnceLock<Result<String, String>>,
    speech: OnceLock<Result<String, String>>,
    vision: OnceLock<Result<vision::VisionProfile, String>>,
    ocr: OnceLock<Result<ocr::ToolProfile, String>>,
    still: OnceLock<Result<crate::still_ocr::Profile, String>>,
}
fn check<T>(result: &Result<T, String>) -> Result<&T> {
    result.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
}
fn capture<T>(r: Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("{e:#}"))
}

// Compare exactly the candidate execution would use; the newest valid run is
// authoritative for subsequent stages, even when an older run matched settings.
fn compare(saved: Option<&Saved>, fp: &str, force: bool, eligible: bool) -> Decision {
    if force {
        return Decision::New("Force is enabled");
    }
    match saved {
        Some(s) if eligible && s.artifact.fingerprint == fp => Decision::Reuse(s.clone()),
        Some(_) => Decision::New("settings, tools, source identity or engine status changed"),
        None => Decision::New("no validated run for this lineage"),
    }
}
struct Source {
    hash: Option<String>,
    cache: Option<PathBuf>,
}
fn source(c: &Config, root: &Path, m: &Media, cancel: &AtomicBool) -> Result<Source> {
    if c.direct_stream {
        ensure!(
            c.mounted_source.is_empty() && m.reliable && m.bytes.is_some_and(|n| n > 0),
            "Direct mode requires strong ETag, size and no mount"
        );
        return Ok(Source {
            hash: None,
            cache: None,
        });
    }
    if !c.mounted_source.is_empty() {
        let path = webdav::mounted(c, m)?;
        ensure!(!path.starts_with(root), "Input overlaps output root");
        return Ok(Source {
            hash: Some(safety::hash_file(&path, cancel)?),
            cache: None,
        });
    }
    Ok(match webdav::existing_cached_input(root, m, cancel)? {
        Some((path, hash)) => Source {
            hash: Some(hash),
            cache: Some(path),
        },
        None => Source {
            hash: None,
            cache: None,
        },
    })
}

pub struct Preview {
    pub stages: Vec<(Stage, Option<Saved>, Decision)>,
    pub cache: Option<PathBuf>,
    pub scratch: Vec<(Stage, crate::inventory::ExtraFiles)>,
}
/// Predict execution without contacting WebDAV or starting inference. Upstream changes make downstream results conditional.
pub fn evaluate(
    c: &Config,
    root: &Path,
    m: &Media,
    plan: &[Stage],
    force: bool,
    profiles: &Profiles,
    cancel: &AtomicBool,
) -> Result<Preview> {
    evaluate_inner(c, root, m, plan, force, profiles, cancel, None)
}
/// The library already validated these runs for the same row. Share that
/// snapshot within this refresh only; execution independently revalidates.
pub(crate) fn evaluate_status(
    c: &Config,
    root: &Path,
    m: &Media,
    plan: &[Stage],
    profiles: &Profiles,
    cancel: &AtomicBool,
    validated: &[(Stage, Option<&Saved>)],
) -> Result<Preview> {
    evaluate_inner(c, root, m, plan, false, profiles, cancel, Some(validated))
}
fn evaluate_inner(
    c: &Config,
    root: &Path,
    m: &Media,
    plan: &[Stage],
    force: bool,
    profiles: &Profiles,
    cancel: &AtomicBool,
    validated: Option<&[(Stage, Option<&Saved>)]>,
) -> Result<Preview> {
    safety::check_cancel(cancel)?;
    let status_only = validated.is_some();
    let latest = |stage, parent: Option<&str>| {
        if let Some((_, known)) = validated.and_then(|runs| runs.iter().find(|(s, _)| *s == stage))
        {
            Ok(known.cloned())
        } else {
            pipeline::latest(root, m, stage, parent, None, cancel)
        }
    };
    if m.is_still() {
        let source_info = OnceLock::new();
        let mut preview = Preview {
            stages: vec![],
            cache: None,
            scratch: vec![],
        };
        for &stage in plan {
            if !stage.applies_to(m.kind) {
                preview.stages.push((
                    stage,
                    None,
                    Decision::Blocked("Not applicable to a still image".into()),
                ));
                continue;
            }
            let saved = latest(stage, None)?;
            let decision = if c.direct_stream {
                Decision::Blocked(
                    "Still-image processing needs mounted input or explicit cache mode".into(),
                )
            } else if m
                .bytes
                .is_some_and(|n| n == 0 || n > webdav::MAX_STILL_BYTES)
            {
                Decision::Blocked("Unsupported still-image size".into())
            } else if force || saved.is_none() {
                Decision::New("No reusable image result requested")
            } else {
                match (|| -> Result<Decision> {
                    let src =
                        check(source_info.get_or_init(|| capture(source(c, root, m, cancel))))?;
                    preview.cache = src.cache.clone();
                    Ok(match src.hash.as_deref() {
                        Some(hash) => compare(
                            saved.as_ref(),
                            &if stage == Stage::Classification {
                                pipeline::still_classification_fingerprint(m, hash)?
                            } else {
                                let profile = check(profiles.still.get_or_init(|| {
                                    capture(crate::still_ocr::Profile::read(c, cancel))
                                }))?;
                                profile.fingerprint(c, m, hash)?
                            },
                            false,
                            m.reliable || !c.mounted_source.is_empty(),
                        ),
                        None => Decision::Conditional(
                            "Source bytes must be verified at execution".into(),
                        ),
                    })
                })() {
                    Ok(d) => d,
                    Err(e) => Decision::Blocked(format!("{e:#}")),
                }
            };
            if !status_only {
                preview.scratch.push((
                    stage,
                    crate::inventory::extra_files(root, m, stage, saved.as_ref(), cancel)?,
                ));
            }
            preview.stages.push((stage, saved.clone(), decision));
        }
        return Ok(preview);
    }
    let audio = latest(Stage::Audio, None)?;
    let vision = latest(Stage::Vision, None)?;
    let speech = if let Some(a) = &audio {
        latest(Stage::Transcript, Some(&a.artifact.id))?
    } else {
        None
    };
    let parent = speech.as_ref().or(audio.as_ref()).or(vision.as_ref());
    let classification = if let Some(p) = parent {
        latest(Stage::Classification, Some(&p.artifact.id))?
    } else {
        None
    };
    let ocr = latest(Stage::Ocr, None)?;
    let src = if plan
        .iter()
        .any(|s| matches!(s, Stage::Audio | Stage::Vision | Stage::Ocr))
    {
        Some(if status_only && !c.direct_stream {
            Ok(Source {
                hash: None,
                cache: None,
            })
        } else {
            source(c, root, m, cancel)
        })
    } else {
        None
    };
    let known_silent = !force
        && m.reliable
        && c.mounted_source.is_empty()
        && audio.is_none()
        && crate::journal::known_no_audio(root, m)?;
    let mut stages = Vec::new();
    let mut audio_changes = false;
    let mut speech_changes = false;
    let mut vision_changes = false;
    for &stage in plan {
        safety::check_cancel(cancel)?;
        let saved = match stage {
            Stage::Audio => audio.as_ref(),
            Stage::Transcript => speech.as_ref(),
            Stage::Vision => vision.as_ref(),
            Stage::Ocr => ocr.as_ref(),
            Stage::Classification => classification.as_ref(),
        };
        let decision=(|| -> Result<Decision> {
            let require_source=||src.as_ref().context("Missing source check")?.as_ref().map_err(|e|anyhow::anyhow!("{e:#}"));
            Ok(match stage {
                Stage::Audio if known_silent => Decision::Blocked("known silent source; Force rechecks audio availability".into()),
                Stage::Audio=> {
                    let src=require_source()?;
                    let fp=check(profiles.audio.get_or_init(||capture(pipeline::audio_profile(c,cancel).map(|p|p.1))))?;
                    let same_mount=c.mounted_source.is_empty() || saved.is_some_and(|s|s.artifact.detail["source_hash"].as_str()==src.hash.as_deref());
                    if !m.reliable && !force && saved.is_some() {Decision::New("source has no strong ETag; audio is regenerated")} else {compare(saved,fp,force,same_mount)}
                },
                Stage::Transcript if known_silent => Decision::Blocked("source has no audio".into()),
                Stage::Transcript if audio_changes=> Decision::Conditional("depends on WAV extraction and its new lineage".into()),
                Stage::Transcript if audio.is_none()=> Decision::Blocked("no validated WAV; select Extract WAV or Include required WAV".into()),
                Stage::Transcript=> {let fp=check(profiles.speech.get_or_init(||capture(pipeline::whisper_profile(c,cancel).map(|p|p.1))))?;compare(saved,fp,force,true)},
                Stage::Vision if speech_changes && c.vision_model.configured()=> Decision::Conditional("depends on the new transcript".into()),
                Stage::Vision|Stage::Ocr=> {
                    let src=require_source()?;
                    if force {Decision::New("Force is enabled")}
                    else if saved.is_none(){Decision::New("no validated saved run")}
                    else if !c.direct_stream && src.hash.is_none(){Decision::Conditional("no verified cached source; exact fingerprint requires source preparation".into())}
                    else if stage==Stage::Ocr {
                        let profile=check(profiles.ocr.get_or_init(||capture(ocr::ToolProfile::read(c,cancel))))?;
                        compare(saved,&profile.fingerprint(c,m,&src.hash)?,false,true)
                    }else{
                        let profile=check(profiles.vision.get_or_init(||capture(vision::VisionProfile::read(c,cancel))))?;
                        if profile.reduced || profile.local_model.is_err(){Decision::Conditional("local model or memory readiness must be rechecked".into())}
                        else{
                            let transcript_id = speech.as_ref().filter(|_| c.vision_model.configured()).map(|run| run.artifact.id.as_str());
                            compare(saved,&profile.fingerprint(c,m,&src.hash,transcript_id)?,false,saved.is_some_and(|s|!matches!(s.artifact.detail["local_model_status"].as_str(),Some("failed"|"deferred"))))
                        }
                    }
                },
                Stage::Classification if audio_changes || speech_changes || vision_changes => Decision::Conditional("depends on new or conditional upstream evidence".into()),
                Stage::Classification if parent.is_none()=> Decision::Blocked("no validated audio or selected-frame evidence".into()),
                Stage::Classification if !(c.sound && audio.is_some()) && vision.is_none() && (c.ollama_model.is_empty() || speech.is_none()) => Decision::Blocked("no usable classification engine or selected-frame evidence".into()),
                Stage::Classification if force=>Decision::New("Force is enabled"),
                Stage::Classification if !c.ollama_model.is_empty() && speech.is_some()=>Decision::Conditional("local Ollama model digest is checked at execution; preview does not contact the service".into()),
                Stage::Classification=> {
                    let (_,fp)=pipeline::classification_fingerprint(c,audio.as_ref(),vision.as_ref(),"",cancel)?;
                    compare(saved,&fp,false,saved.is_some_and(|s|s.artifact.detail["semantic_status"]!="unavailable"))
                },
            })
        })().unwrap_or_else(|e|Decision::Blocked(format!("{e:#}")));
        match stage {
            Stage::Audio => audio_changes = decision.changes_parent() && !known_silent,
            Stage::Transcript => speech_changes = decision.changes_parent() && !known_silent,
            Stage::Vision => vision_changes = decision.changes_parent(),
            _ => {}
        }
        stages.push((stage, saved.cloned(), decision));
    }
    let cache = src.and_then(|s| s.ok()).and_then(|s| s.cache);
    let mut scratch = Vec::new();
    if !status_only {
        for (stage, saved, _) in &stages {
            scratch.push((
                *stage,
                crate::inventory::extra_files(root, m, *stage, saved.as_ref(), cancel)?,
            ));
        }
    }
    safety::check_cancel(cancel)?;
    Ok(Preview {
        stages,
        cache,
        scratch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn force_and_missing_are_new_runs() {
        assert!(matches!(compare(None, "fp", false, true), Decision::New(_)));
        assert!(matches!(
            compare(None, "fp", true, true),
            Decision::New("Force is enabled")
        ));
    }
}
