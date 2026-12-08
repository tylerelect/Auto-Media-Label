//! Read-only output preview; explicit local validation runs off the UI thread.
use crate::{config::Config, pipeline::Stage, safety, webdav::Media};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};

const RUN: &str = "<new-run-id>";
const EXAMPLES: [(&str, &str, bool); 3] = [
    ("Example 1", "2026/Recital.mov", true),
    ("Example 2", "2026/Screen recording.mp4", true),
    ("Example 3", "2026/Silent clip.mkv", false),
];

fn media(relative: &str) -> Media {
    let url = format!(
        "https://example.invalid/originals/{}",
        relative.replace(' ', "%20")
    );
    Media {
        kind: crate::webdav::MediaKind::Video,
        key: safety::hash_bytes(url.as_bytes()),
        url,
        relative: relative.into(),
        revision: safety::hash_bytes(b"synthetic-preview"),
        etag: String::new(),
        modified: String::new(),
        bytes: None,
        reliable: false,
    }
}

/// Use the execution path convention with an explicit placeholder for the not-yet-created run ID.
fn directory(c: &Config, m: &Media, stage: Stage) -> anyhow::Result<PathBuf> {
    let root = if c.output.trim().is_empty() {
        PathBuf::from("<output-folder>")
    } else {
        c.root()
    };
    Ok(root
        .join(safety::mirrored_parent(stage.folder(), m)?)
        .join(RUN))
}

use crate::inventory::outputs;

type Verified = Vec<(String, Result<crate::reuse_preview::Preview, String>)>;
#[derive(Default)]
pub struct Verification {
    key: Option<(String, Vec<(String, String)>, Vec<Stage>, bool)>,
    rx: Option<mpsc::Receiver<Verified>>,
    results: Verified,
    cancel: Option<Arc<AtomicBool>>,
}
impl Verification {
    pub(crate) fn reset(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.rx = None;
        self.results.clear();
    }
    fn update(
        &mut self,
        ui: &mut egui::Ui,
        c: &Config,
        media: &[&Media],
        plan: &[Stage],
        force: bool,
    ) {
        let key = (
            serde_json::to_string(c).unwrap_or_default(),
            media
                .iter()
                .map(|m| (m.key.clone(), m.revision.clone()))
                .collect(),
            plan.to_vec(),
            force,
        );
        if self.key.as_ref() != Some(&key) {
            self.reset();
            self.key = Some(key);
        }
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(results) => {
                    self.results = results;
                    self.rx = None;
                    self.cancel = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    self.cancel = None;
                    ui.label("Local verification worker ended unexpectedly.");
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
        }
        let busy = self.rx.is_some();
        ui.horizontal(|ui| {
            if crate::ribbon::refresh(
                ui,
                !busy && !media.is_empty() && !plan.is_empty() && !c.output.trim().is_empty(),
                "Verify saved exports and reuse",
            )
            .clicked()
            {
                self.reset();
                let config = c.clone();
                let plan = plan.to_vec();
                let items: Vec<Media> = media.iter().map(|m| (**m).clone()).collect();
                let (tx, rx) = mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                let ctx = ui.ctx().clone();
                self.rx = Some(rx);
                self.cancel = Some(cancel);
                std::thread::spawn(move || {
                    let mut results = Vec::new();
                    let checked_root = crate::root(&config);
                    let profiles = crate::reuse_preview::Profiles::default();
                    for m in items {
                        if worker_cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let result = match &checked_root {
                            Ok(root) => crate::reuse_preview::evaluate(
                                &config,
                                root,
                                &m,
                                &plan,
                                force,
                                &profiles,
                                &worker_cancel,
                            )
                            .map_err(|e| format!("{e:#}")),
                            Err(e) => Err(format!("{e:#}")),
                        };
                        results.push((m.key.clone(), result));
                    }
                    let _ = tx.send(results);
                    ctx.request_repaint();
                });
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
            if busy && ui.button("Cancel verification").clicked() {
                self.reset();
            }
        });
        ui.label(if busy {"Checking local files, model/tool identities and stage lineage…"} else {"Explicit verification reads saved files and local tool capabilities; no WebDAV or model inference. Mounted files may reside on a network share. Source and runtime readiness are checked again at execution."});
    }
}
impl Drop for Verification {
    fn drop(&mut self) {
        self.reset();
    }
}

/// Render synthetic and selected-media previews only. File verification is explicitly initiated.
pub fn show<'a>(
    ui: &mut egui::Ui,
    c: &Config,
    selected: [bool; 5],
    force: bool,
    real: impl Iterator<Item = &'a Media>,
    verification: &mut Verification,
) {
    let requested = crate::selected_stages(selected);
    let plan = crate::stage_plan::resolve(requested.clone(), c.include_required_wav, c.sound);
    let selected = crate::RUNNABLE_STAGES.map(|(stage, _)| plan.contains(&stage));
    if plan != requested {
        ui.label("Includes WAV extraction by explicit prerequisite setting.");
    }
    ui.label(if force {
        "Force: new runs are requested instead of reuse."
    } else {
        "Reuse: matching validated runs may be reused; otherwise a new run is created."
    });
    ui.label("Synthetic examples · no files are created. Run IDs and source hashes vary for real videos.");
    if c.output.trim().is_empty() {
        ui.label("Set the output folder in Options to preview its full path.");
    }
    if plan.is_empty() {
        verification.reset();
        ui.label("Select stages above to preview their outputs.");
        return;
    }
    for (title, relative, audio) in EXAMPLES {
        let m = media(relative);
        egui::CollapsingHeader::new(format!("{title} — {relative}"))
            .id_salt(relative).default_open(true).show(ui, |ui| {
                ui.label(if audio { "Audio and video" } else { "Video without audio" });
                if c.direct_stream { ui.label("Direct stream: no local source cache; OCR uses the range bridge and the configured decoder."); }
                else if c.mounted_source.is_empty() {
                    let root = if c.output.trim().is_empty() { PathBuf::from("<output-folder>") } else { c.root() };
                    let path = root.join("cache").join(&m.key).join(RUN);
                    egui::CollapsingHeader::new("Source cache (if required)").show(ui, |ui| {
                        path_label(ui, &path);
                        ui.label("source.video — verified local copy");
                        path_label(ui, &path.join("source.video"));
                        ui.label("receipt.json — source identity and checksum; existing verified copies may be reused.");
                        path_label(ui, &path.join("receipt.json"));
                    });
                } else { ui.label("Mounted input: read original in place after verification; no source cache."); }
                for n in [0, 1, 2, 4, 3] {
                    let (stage, label) = crate::RUNNABLE_STAGES[n];
                    if !selected[n] { continue; }
                    egui::CollapsingHeader::new(label).id_salt((relative, stage.folder())).default_open(true).show(ui, |ui| {
                        if !audio && matches!(stage, Stage::Audio | Stage::Transcript) { ui.label("No audio stream: no successful audio or speech artifact."); return; }
                        if stage == Stage::Ocr && c.direct_stream { ui.label("Requires strong ETag, known size and working byte ranges."); }
                        if stage == Stage::Transcript && !selected[0] { ui.label("Requires a previously validated WAV for this source revision. Select Extract WAV if missing."); }
                        if stage == Stage::Classification {
                            if !audio && !selected[2] { ui.label("Requires previously validated selected-frame evidence for this silent example."); }
                            ui.label("Requires validated audio or selected-frame evidence and an available classification engine. SoundAnalysis additionally requires WAV.");
                        }
                        let path = match directory(c, &m, stage) { Ok(p) => p, Err(e) => { ui.label(e.to_string()); return; } };
                        path_label(ui, &path);
                        for output in outputs(stage, audio, c) {
                            egui::CollapsingHeader::new(output.name).id_salt(output.name).show(ui, |ui| {
                                ui.label(output.description);
                                if !output.name.contains(['*', '…', '/']) { path_label(ui, &path.join(output.name)); }
                            });
                        }
                    });
                }
            });
    }
    ui.separator();
    let real: Vec<_> = real.collect();
    verification.update(ui, c, &real, &plan, force);
    egui::CollapsingHeader::new("Selected library media — saved and projected paths").show(ui, |ui| {
        let mut count = 0;
        for m in real {
            count += 1;
            egui::CollapsingHeader::new(&m.relative).id_salt(&m.key).show(ui, |ui| {
                ui.label("Saved paths and compatibility checks are local snapshots. Source audio availability and remote verification are resolved at execution.");
                let preview=verification.results.iter().find(|(key,_)|key==&m.key).map(|(_,p)|p);
                if let Some(Err(e))=preview {ui.label(format!("Verification failed: {e}"));}
                let preview=preview.and_then(|p|p.as_ref().ok());
                if let Some(cache)=preview.and_then(|p|p.cache.as_ref()) {
                    egui::CollapsingHeader::new("Verified local source cache").show(ui,|ui|{path_label(ui,cache);if let Some(parent)=cache.parent(){path_label(ui,&parent.join("receipt.json"));}});
                }
                for stage in &plan {
                    if !stage.applies_to(m.kind) { ui.label(format!("{} — not applicable to still images", stage.folder())); continue; }
                    if *stage == Stage::Ocr && c.direct_stream { ui.label("Direct OCR requires strong ETag, known size and byte ranges."); }
                    if let Some((_,saved,decision))=preview.and_then(|p|p.stages.iter().find(|(s,_,_)|s==stage)) {
                        ui.label(format!("{} — {}",stage.folder(),decision.label()));
                        if let Some(saved)=saved {
                            egui::CollapsingHeader::new(format!("{} — verified saved run",stage.folder())).id_salt((stage.folder(),"verified")).show(ui,|ui|{
                                path_label(ui,&saved.path);
                                for name in saved.artifact.files.keys(){egui::CollapsingHeader::new(name).id_salt(name).show(ui,|ui|{
                                    if let Some(output)=crate::inventory::outputs_for(*stage,true,c,m.kind).into_iter().find(|o|o.name==name.as_str()){ui.label(output.description);}else{ui.label("Additional file recorded and checksum-validated by the manifest.");}
                                    path_label(ui,&saved.path.join(name));
                                });}path_label(ui,&saved.path.join("manifest.json"));
                            });
                        }
                        if let Some((_,extra))=preview.and_then(|p|p.scratch.iter().find(|(s,_)|s==stage)) {
                            if !extra.paths.is_empty() || extra.truncated {
                                egui::CollapsingHeader::new(format!("{} — extra or incomplete files (not validated)",stage.folder())).id_salt((stage.folder(),"extra")).show(ui,|ui|{
                                    for path in &extra.paths {path_label(ui,path);}
                                    if extra.truncated {ui.label("Inventory capped at 512 entries / four directory levels. More files may exist.");}
                                });
                            }
                        }
                        if matches!(decision,crate::reuse_preview::Decision::Reuse(_)|crate::reuse_preview::Decision::Blocked(_)){continue;}
                    } else {ui.label(format!("{} — projected; verify to check compatibility",stage.folder()));}
                    if let Ok(path) = directory(c, m, *stage) {
                        path_label(ui, &path);
                        for output in crate::inventory::outputs_for(*stage, true, c,m.kind) {
                            egui::CollapsingHeader::new(output.name).id_salt((stage.folder(), output.name)).show(ui, |ui| {
                                ui.label(output.description);
                                if !output.name.contains(['*', '…', '/']) { path_label(ui, &path.join(output.name)); }
                            });
                        }
                    }
                }
            });
        }
        if count == 0 { ui.label("Select videos in Media Library to preview their projected export paths."); }
    });
    egui::CollapsingHeader::new("Local support files — conditional").show(ui, |ui| {
        let root = if c.output.trim().is_empty() {
            PathBuf::from("<output-folder>")
        } else {
            c.root()
        };
        for (name, description) in [
            ("logs/<id>.json", "Stage outcome logs"),
            ("queue/batches/<run-id>/batch.json", "Saved batch plan"),
            (
                "content-index/snapshots/<run-id>/index.sqlite",
                "Local search index, built on evidence refresh/search",
            ),
            (
                "content-index/snapshots/<run-id>/manifest.json",
                "Index snapshot validation manifest",
            ),
        ] {
            ui.label(description);
            path_label(ui, &root.join(name));
        }
    });
    ui.label("Validated artifacts can be reused instead of creating a new run. Failed or cancelled runs may retain partial files without a successful manifest. OCR and speech are separate outputs.");
}

fn path_label(ui: &mut egui::Ui, path: &std::path::Path) {
    let text = path.to_string_lossy();
    ui.label(text.as_ref());
    if ui.small_button("Copy path").clicked() {
        ui.ctx().copy_text(text.into_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_real_stage_path_layout_without_creating_directories() {
        let c = Config::default();
        let m = media(EXAMPLES[0].1);
        let path = directory(&c, &m, Stage::Ocr).unwrap();
        assert!(path.ends_with(safety::mirrored_parent("ocr", &m).unwrap().join(RUN)));
        assert!(outputs(Stage::Ocr, true, &c)
            .iter()
            .any(|f| f.name == "ocr.csv"));
        assert!(!outputs(Stage::Transcript, true, &c)
            .iter()
            .any(|f| f.name == "ocr.csv"));
    }
}
