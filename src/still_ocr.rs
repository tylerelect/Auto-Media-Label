//! Independent, bounded still-image recognition. An image is not a video at t=0.
use crate::{
    config::Config,
    ocr::{self, Line},
    pipeline::{self, Saved, Stage},
    process::{MediaSandbox, RawOcrWorker},
    safety,
    webdav::{self, Dav, Media},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path, sync::atomic::AtomicBool};

pub const VERSION: &str = "still-image-ocr-v1";
pub const FILES: &[&str] = &["image.json", "ocr.txt", "image.csv"];
const MAX_REPORT: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    helper: String,
    os: String,
    revision: u64,
}
impl Profile {
    pub fn read(c: &Config, cancel: &AtomicBool) -> Result<Self> {
        let helper = safety::executable_hash(&c.native_helper, cancel)?;
        let sandbox = MediaSandbox::default();
        let os = sandbox
            .short("/usr/bin/sw_vers", &["-buildVersion"], cancel)?
            .stdout;
        let v: serde_json::Value = serde_json::from_str(
            &sandbox
                .short(&c.native_helper, &["ocr-profile"], cancel)?
                .stdout,
        )?;
        ensure!(
            v["image_file_protocol"].as_u64() == Some(1)
                && v["still_image_validation"].as_u64() == Some(1),
            "Rebuild native helper for bounded still-image OCR"
        );
        let revision = v["revision"]
            .as_u64()
            .filter(|n| *n > 0)
            .context("Invalid OCR revision")?;
        Ok(Self {
            helper,
            os,
            revision,
        })
    }
    pub fn fingerprint(&self, c: &Config, m: &Media, hash: &str) -> Result<String> {
        Ok(safety::hash_bytes(&serde_json::to_vec(&(
            VERSION,
            self,
            c.ocr_language_correction,
            &m.revision,
            hash,
        ))?))
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub source_sha256: String,
    pub source_bytes: u64,
    pub text: Vec<Line>,
}
impl Observation {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.source_bytes > 0
                && self.source_bytes <= webdav::MAX_STILL_BYTES
                && self.source_sha256.len() == 64
                && self.source_sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid still-image provenance"
        );
        ocr::validate_lines(&self.text)
    }
    fn text(&self) -> String {
        let mut out = String::from("Still image OCR\n");
        for line in &self.text {
            out.push_str(&line.label);
            out.push('\n');
        }
        out
    }
    fn csv(&self) -> String {
        let mut out = String::from("text,confidence\n");
        for line in &self.text {
            out.push_str(&format!("{},{}\n", ocr::csv_text(&line.label), line.score));
        }
        out
    }
}
fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let file = safety::open_artifact(path)?;
    ensure!(
        file.metadata()?.len() <= MAX_REPORT,
        "Image OCR report too large"
    );
    let mut bytes = Vec::new();
    file.take(MAX_REPORT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_REPORT,
        "Image OCR report too large"
    );
    Ok(bytes)
}
pub fn read(s: &Saved) -> Result<Observation> {
    let obs: Observation = serde_json::from_slice(&read_bounded(&s.path.join(FILES[0]))?)?;
    obs.validate()?;
    Ok(obs)
}
pub fn validate_saved(s: &Saved, cancel: &AtomicBool) -> Result<()> {
    safety::check_cancel(cancel)?;
    let obs = read(s)?;
    ensure!(
        s.artifact.duration == 0.
            && s.artifact.parent == obs.source_sha256
            && s.artifact.detail["source_bytes"].as_u64() == Some(obs.source_bytes)
            && s.artifact.detail["line_count"].as_u64() == Some(obs.text.len() as u64),
        "Invalid still-image manifest"
    );
    ensure!(
        read_bounded(&s.path.join(FILES[1]))? == obs.text().into_bytes()
            && read_bounded(&s.path.join(FILES[2]))? == obs.csv().into_bytes(),
        "Inconsistent still-image OCR exports"
    );
    safety::check_cancel(cancel)
}
pub fn analyze(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
    force: bool,
    mut progress: impl FnMut(f32, &str),
) -> Result<Saved> {
    ensure!(m.is_still() && !c.direct_stream, "Still OCR requires mounted originals or explicit caching; no implicit direct-stream download");
    ensure!(
        m.bytes
            .is_none_or(|n| n > 0 && n <= webdav::MAX_STILL_BYTES),
        "Still image exceeds supported byte bound"
    );
    safety::free(root, c.min_free_gib, 0)?;
    dav.verify(m, cancel)?;
    let input = if c.mounted_source.is_empty() {
        webdav::cached_input(c, root, dav, m, cancel, |n| {
            progress(n * 0.2, "Caching image")
        })?
    } else {
        let p = webdav::mounted(c, m)?;
        ensure!(!p.starts_with(root), "Input overlaps output root");
        p
    };
    let len = std::fs::metadata(&input)?.len();
    ensure!(
        len > 0 && len <= webdav::MAX_STILL_BYTES,
        "Still image exceeds supported byte bound"
    );
    let hash = safety::hash_file(&input, cancel)?;
    if !c.mounted_source.is_empty() {
        let (_, expected) =
            dav.original_hashes(m, cancel, |n| progress(n * 0.2, "Verifying mounted image"))?;
        ensure!(
            expected == hash,
            "Mounted image differs from WebDAV original"
        );
    }
    let profile = Profile::read(c, cancel)?;
    let fingerprint = profile.fingerprint(c, m, &hash)?;
    if !force {
        if let Some(saved) = pipeline::reusable(root, m, Stage::Ocr, None, &fingerprint, cancel)? {
            progress(1., "Reused validated image text");
            return Ok(saved);
        }
    }
    crate::thermal::dispatch(&c.native_helper, &c.thermal_policy, cancel, false, || {
        progress(0.2, "Paused: thermal pressure or monitor unavailable")
    })?;
    safety::check_output_path(root, None)?;
    progress(0.3, "Recognizing still image");
    let mut worker = RawOcrWorker::start_images(
        &c.native_helper,
        if c.ocr_language_correction {
            "corrected"
        } else {
            "raw"
        },
        cancel,
    )?;
    let text = serde_json::from_str(&worker.recognize_file(&input, cancel, || {
        crate::thermal::check_active(&c.native_helper, &c.thermal_policy, cancel, false)
    })?)?;
    worker.finish(cancel)?;
    ensure!(
        safety::hash_file(&input, cancel)? == hash
            && safety::executable_hash(&c.native_helper, cancel)? == profile.helper,
        "Image or OCR helper changed during recognition"
    );
    dav.verify(m, cancel)?;
    let observation = Observation {
        source_sha256: hash.clone(),
        source_bytes: len,
        text,
    };
    observation.validate()?;
    let report = serde_json::to_vec_pretty(&observation)?;
    ensure!(
        report.len() as u64 <= MAX_REPORT,
        "Image OCR report exceeds bound"
    );
    let run = safety::new_media_run(root, Stage::Ocr.folder(), m)?;
    safety::write_new(&run.join(FILES[0]), &report)?;
    safety::write_new(&run.join(FILES[1]), observation.text().as_bytes())?;
    safety::write_new(&run.join(FILES[2]), observation.csv().as_bytes())?;
    let saved = pipeline::commit(
        root,
        run,
        m,
        Stage::Ocr,
        fingerprint,
        hash,
        0.,
        FILES,
        serde_json::json!({"algorithm":VERSION,"source_bytes":len,"line_count":observation.text.len(),"profile":profile,"language_correction":c.ocr_language_correction,"time_basis":"image"}),
        cancel,
    )?;
    progress(1., "Validated image text");
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webdav::MediaKind;
    #[test]
    fn image_artifact_roundtrip_search_and_corruption() {
        let tmp = std::env::temp_dir().join(safety::id());
        std::fs::create_dir(&tmp).unwrap();
        let root = tmp.canonicalize().unwrap();
        let cancel = AtomicBool::new(false);
        let url = "http://127.0.0.1/synthetic/screenshot.png".to_owned();
        let m = Media {
            kind: MediaKind::StillImage,
            key: safety::hash_bytes(url.as_bytes()),
            url,
            relative: "screenshot.png".into(),
            etag: "\"synthetic\"".into(),
            modified: String::new(),
            bytes: Some(123),
            revision: safety::hash_bytes(b"image revision"),
            reliable: false,
        };
        let obs = Observation {
            source_sha256: safety::hash_bytes(b"image"),
            source_bytes: 123,
            text: vec![Line {
                label: "ALPHA 100".into(),
                normalized: "ALPHA 100".into(),
                score: 0.9,
                bbox: [0.1, 0.2, 0.3, 0.4],
                alternatives: vec![ocr::Candidate {
                    label: "ALPHA 1OO".into(),
                    score: 0.8,
                }],
            }],
        };
        let p = safety::new_media_run(&root, "ocr", &m).unwrap();
        safety::json_new(&p.join(FILES[0]), &obs).unwrap();
        safety::write_new(&p.join(FILES[1]), obs.text().as_bytes()).unwrap();
        safety::write_new(&p.join(FILES[2]), obs.csv().as_bytes()).unwrap();
        let saved = pipeline::commit(
            &root,
            p,
            &m,
            Stage::Ocr,
            "fixture".into(),
            obs.source_sha256.clone(),
            0.,
            FILES,
            serde_json::json!({"algorithm":VERSION,"source_bytes":123,"line_count":1}),
            &cancel,
        )
        .unwrap();
        assert_eq!(read(&saved).unwrap().text, obs.text);
        let (hits, total) = crate::index::search_evidence(
            &root,
            std::slice::from_ref(&m),
            crate::index::Scope::Ocr,
            "alpha",
            None,
            None,
            [true, true, true],
            0,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(total, 2);
        assert!(hits.iter().all(|h| h.time_basis == "image"
            && h.requested_start.is_none()
            && h.requested_end.is_none()));
        assert!(
            pipeline::latest(&root, &m, Stage::Audio, None, None, &cancel)
                .unwrap()
                .is_none()
        );
        let mut wrong_kind = m.clone();
        wrong_kind.kind = MediaKind::Video;
        assert!(
            pipeline::latest(&root, &wrong_kind, Stage::Ocr, None, None, &cancel)
                .unwrap()
                .is_none()
        );
        // Only corrupt a file created by this disposable fixture.
        std::fs::write(saved.path.join(FILES[1]), b"tampered").unwrap();
        assert!(pipeline::validate_saved(&root, &saved, &cancel).is_err());
        std::fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn reject_invalid_image_observation() {
        let mut obs = Observation {
            source_sha256: safety::hash_bytes(b"fixture"),
            source_bytes: 1,
            text: vec![],
        };
        assert!(obs.validate().is_ok());
        obs.source_bytes = webdav::MAX_STILL_BYTES + 1;
        assert!(obs.validate().is_err());
    }
}
