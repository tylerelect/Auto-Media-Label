//! Conservative metadata-only forecast. Data-dependent outputs remain unknown.
use crate::{config::Config, pipeline::Stage};

#[derive(Clone, Copy, Debug)]
pub struct Probe {
    pub video_seconds: Option<f64>,
    pub audio_seconds: Option<f64>,
}

pub fn probe_video(
    c: &Config,
    dav: &crate::webdav::Dav,
    media: &crate::webdav::Media,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<Probe> {
    anyhow::ensure!(!media.is_still(), "Storage duration probe requires a video");
    let bridge = crate::stream::Bridge::for_probe(dav, media, cancel.clone())?;
    let result = crate::process::MediaSandbox {
        bridge_port: Some(bridge.port),
        ..Default::default()
    }
    .run(
        &c.ffprobe,
        &[
            "-v",
            "error",
            "-protocol_whitelist",
            "http,tcp",
            "-format_whitelist",
            crate::pipeline::STREAM_FORMATS,
            "-probesize",
            "1048576",
            "-analyzeduration",
            "1000000",
            "-nofind_stream_info",
            "-show_entries",
            "stream=codec_type,duration",
            "-of",
            "json",
            &bridge.url,
        ]
        .map(str::to_owned),
        cancel,
        std::time::Duration::from_secs(12),
    )?;
    bridge.finish()?;
    anyhow::ensure!(
        !result.truncated && result.stderr.is_empty(),
        "FFprobe could not verify metadata"
    );
    dav.verify(media, cancel)?;
    let json: serde_json::Value = serde_json::from_str(&result.stdout)?;
    let streams = json["streams"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("FFprobe returned no streams"))?;
    let duration = |kind: &str| {
        streams
            .iter()
            .find(|stream| stream["codec_type"].as_str() == Some(kind))
            .and_then(|stream| stream["duration"].as_str()?.parse::<f64>().ok())
            .filter(|value| *value > 0. && *value <= 31_536_000.)
    };
    Ok(Probe {
        video_seconds: duration("video"),
        audio_seconds: duration("audio"),
    })
}

pub fn probe_selected(
    c: &Config,
    dav: &crate::webdav::Dav,
    media: &[crate::webdav::Media],
    selected: &std::collections::HashSet<String>,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    mut progress: impl FnMut(usize, usize),
    mut found: impl FnMut(&crate::webdav::Media, Probe),
) -> anyhow::Result<(usize, usize)> {
    let targets: Vec<_> = media
        .iter()
        .filter(|m| selected.contains(&m.key) && !m.is_still())
        .collect();
    anyhow::ensure!(
        !targets.is_empty(),
        "Select at least one video for a storage estimate"
    );
    let mut measured = 0;
    for (i, m) in targets.iter().enumerate() {
        crate::safety::check_cancel(cancel)?;
        progress(i, targets.len());
        let probe = probe_video(c, dav, m, cancel).unwrap_or(Probe {
            video_seconds: None,
            audio_seconds: None,
        });
        crate::safety::check_cancel(cancel)?;
        measured += usize::from(probe.video_seconds.is_some() || probe.audio_seconds.is_some());
        found(m, probe);
    }
    Ok((measured, targets.len()))
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Input {
    pub kind: crate::webdav::MediaKind,
    pub source_bytes: Option<u64>,
    /// Presentation duration candidate from a validated video artifact, never a WAV duration.
    pub duration_seconds: Option<f64>,
    /// Decoded audio duration candidate; video duration may estimate when absent.
    pub audio_duration_seconds: Option<f64>,
    pub known_silent: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bounded_probe: bool,
    pub interval_ms: Option<u64>,
    /// Compatibility snapshot indexed by the existing stage flags.
    pub saved: [bool; 5],
}

#[derive(Default, Debug, serde::Serialize)]
pub struct Forecast {
    pub items: usize,
    pub source_bytes: u128,
    pub source_unknown: usize,
    pub possible_cache_bytes: u128,
    pub cache_unknown: usize,
    pub wav_payload_bytes: u128,
    pub wav_unknown: usize,
    pub ocr_slots: u128,
    pub still_observations: usize,
    pub still_metadata_checks: usize,
    pub still_conflicts: usize,
    pub ocr_unknown: usize,
    pub unbounded_outputs: usize,
    pub reuse_candidates: usize,
    pub stage_attempts: [usize; 5],
    pub stage_reuse_candidates: [usize; 5],
    pub potential_stage_files: u128,
    pub named_stage_files: [u128; 5],
    pub cache_cap_conflicts: usize,
    pub wav_cap_conflicts: usize,
}

pub fn slots(seconds: f64, interval_ms: u64) -> Option<u128> {
    if !seconds.is_finite()
        || !(0.0..=31_536_000.).contains(&seconds)
        || !(100..=60_000).contains(&interval_ms)
    {
        return None;
    }
    Some((seconds * 1000. / interval_ms as f64).ceil() as u128)
}

pub fn forecast(
    c: &Config,
    stages: &[Stage],
    force: bool,
    inputs: impl IntoIterator<Item = Input>,
) -> Forecast {
    let mut f = Forecast::default();
    let counts = [
        Stage::Audio,
        Stage::Transcript,
        Stage::Vision,
        Stage::Ocr,
        Stage::Classification,
    ]
    .map(|stage| {
        [false, true].map(|audio| {
            crate::inventory::outputs(stage, audio, c)
                .iter()
                .filter(|out| out.name != "frames")
                .count() as u128
        })
    });
    for i in inputs {
        if !stages.iter().any(|s| s.applies_to(i.kind)) {
            continue;
        }
        f.items += 1;
        if let Some(n) = i.source_bytes {
            f.source_bytes += u128::from(n);
        } else {
            f.source_unknown += 1;
        }
        if i.kind == crate::webdav::MediaKind::StillImage
            && (c.direct_stream
                || i.source_bytes
                    .is_some_and(|n| n == 0 || n > crate::webdav::MAX_STILL_BYTES))
        {
            f.still_conflicts += 1;
        }
        let mut cache_possible = false;
        for &stage in stages {
            if !stage.applies_to(i.kind) {
                continue;
            }
            let index = match stage {
                Stage::Audio => 0,
                Stage::Transcript => 1,
                Stage::Vision => 2,
                Stage::Ocr => 3,
                Stage::Classification => 4,
            };
            if i.known_silent
                && c.mounted_source.is_empty()
                && matches!(stage, Stage::Audio | Stage::Transcript)
                && !force
            {
                continue;
            }
            // A snapshot is a candidate, not a promise. Still budget a possible new run.
            f.stage_attempts[index] += 1;
            let files = if i.kind == crate::webdav::MediaKind::StillImage {
                if stage == Stage::Classification {
                    2
                } else {
                    4
                }
            } else {
                counts[index][usize::from(!i.known_silent)]
            };
            f.potential_stage_files += files;
            f.named_stage_files[index] += files;
            if !force && i.saved[index] {
                f.reuse_candidates += 1;
                f.stage_reuse_candidates[index] += 1;
            }
            if matches!(stage, Stage::Audio | Stage::Vision | Stage::Ocr)
                || (stage == Stage::Classification
                    && i.kind == crate::webdav::MediaKind::StillImage)
            {
                cache_possible = true;
            }
            match stage {
                Stage::Audio => match i
                    .audio_duration_seconds
                    .or(i.duration_seconds)
                    .filter(|d| d.is_finite() && *d > 0. && *d <= 31_536_000.)
                {
                    Some(d) => {
                        let bytes = (d * 32_000.).ceil() as u128;
                        f.wav_payload_bytes += bytes;
                        if c.max_artifact_mib > 0
                            && bytes > u128::from(c.max_artifact_mib) * (1u128 << 20)
                        {
                            f.wav_cap_conflicts += 1;
                        }
                    }
                    None => f.wav_unknown += 1,
                },
                Stage::Ocr | Stage::Classification
                    if i.kind == crate::webdav::MediaKind::StillImage =>
                {
                    if stage == Stage::Ocr {
                        f.still_observations += 1;
                    } else {
                        f.still_metadata_checks += 1;
                    }
                }
                Stage::Ocr => match i
                    .duration_seconds
                    .and_then(|d| slots(d, i.interval_ms.unwrap_or(c.sample_interval_ms)))
                {
                    Some(n) if n > 0 => f.ocr_slots += n,
                    _ => f.ocr_unknown += 1,
                },
                _ => (),
            }
            // All stages may generate data-dependent metadata/logs, WAV headers, scratch, etc.
            f.unbounded_outputs += 1;
        }
        if cache_possible && !c.direct_stream && c.mounted_source.is_empty() {
            if let Some(n) = i.source_bytes {
                f.possible_cache_bytes += u128::from(n);
                if c.max_artifact_mib > 0
                    && u128::from(n) > u128::from(c.max_artifact_mib) * (1u128 << 20)
                {
                    f.cache_cap_conflicts += 1;
                }
            } else {
                f.cache_unknown += 1;
            }
        }
    }
    f
}

/// Snapshot fit applies only to the configured logical write allowance, not
/// predicted output or guaranteed allocation. None means unconfigured or invalid.
pub fn allowance_remaining(c: &Config, free: u64) -> Option<i128> {
    if c.max_job_mib == 0 || c.max_artifact_mib == 0 || c.max_artifact_mib > c.max_job_mib {
        return None;
    }
    let reserve = c.min_free_gib.checked_mul(1 << 30)?;
    let allowance = c.max_job_mib.checked_mul(1 << 20)?;
    Some(i128::from(free) - i128::from(reserve) - i128::from(allowance))
}

pub fn show(ui: &mut eframe::egui::Ui, f: &Forecast, c: &Config, capacity: Option<(u64, u64)>) {
    use crate::library::source_size;
    ui.label(format!(
        "Storage forecast · {} targets · listed originals {} ({} unknown)",
        f.items,
        source_size(f.source_bytes),
        f.source_unknown
    ));
    if f.possible_cache_bytes > 0 || f.cache_unknown > 0 {
        ui.label(format!(
            "Possible new cache on output volume: {} ({} unknown; reuse may reduce this)",
            source_size(f.possible_cache_bytes),
            f.cache_unknown
        ));
    }
    if f.wav_payload_bytes > 0 || f.wav_unknown > 0 {
        ui.label(format!("Estimated WAV payload {} ({} unknown durations; excludes headers; saved durations may differ from decoded audio)", source_size(f.wav_payload_bytes), f.wav_unknown));
    }
    if f.ocr_slots > 0 || f.ocr_unknown > 0 {
        ui.label(format!(
            "Estimated OCR slots {} ({} unknown durations)",
            f.ocr_slots, f.ocr_unknown
        ));
    }
    if f.still_observations > 0 || f.still_metadata_checks > 0 {
        ui.label(format!(
            "Still images: {} metadata checks, {} OCR observations, {} known mode/size conflicts.",
            f.still_metadata_checks, f.still_observations, f.still_conflicts
        ));
    }
    for (index, label) in [
        (0, "WAV"),
        (1, "Speech"),
        (2, "Selected frames"),
        (4, "Classification"),
        (3, "OCR"),
    ] {
        if f.stage_attempts[index] > 0 {
            let ceiling = if c.max_artifact_mib > 0 {
                format!(
                    " · named-file cap sum {}",
                    source_size(
                        f.named_stage_files[index]
                            .saturating_mul(u128::from(c.max_artifact_mib) * (1u128 << 20))
                    )
                )
            } else {
                String::new()
            };
            ui.label(format!(
                "{label}: {} possible attempts ({} reuse candidates){ceiling}",
                f.stage_attempts[index], f.stage_reuse_candidates[index]
            ));
        }
    }
    if c.ocr_file_extraction && f.stage_attempts[3] > 0 {
        let frame_cap = if c.max_artifact_mib > 0 {
            u128::from(c.max_artifact_mib).min(128)
        } else {
            128
        } * (1u128 << 20);
        let known_slot_write_ceiling = f.ocr_slots.saturating_mul(frame_cap);
        ui.label(format!("Screenshot cap per image: {}. Estimated-slot write ceiling: {} ({} unknown durations; one attempt, not an exact bound).", source_size(frame_cap), source_size(known_slot_write_ceiling), f.ocr_unknown));
        if c.ocr_keep_screenshots {
            ui.label("Retain one screenshot per observed slot; screenshot writes contribute to final output.");
        } else {
            ui.label(format!("Temporary screenshots: up to {} active per OCR worker; removed screenshots still consume the cumulative job write allowance. Failed attempts may retain scratch.", source_size(frame_cap)));
        }
    }
    if c.max_artifact_mib > 0 {
        ui.label(format!("Per-artifact cap {}. {} potential cache and {} estimated WAV conflicts; validated reuse may avoid new writes.", source_size(u128::from(c.max_artifact_mib) * (1u128 << 20)), f.cache_cap_conflicts, f.wav_cap_conflicts));
    }
    ui.label(format!("{} potential named stage files per single attempt, excluding screenshots and retry artifacts.", f.potential_stage_files));
    let reserve = u128::from(c.min_free_gib) * (1u128 << 30);
    ui.label(format!("{} reuse candidates; reserve {}. Actual output and scratch estimates remain incomplete ({} stage attempts).", f.reuse_candidates, source_size(reserve), f.unbounded_outputs));
    if c.max_job_mib > 0 {
        ui.label(format!(
            "Guarded job write allowance {} (child ceilings charged in full; not a disk quota).",
            source_size(u128::from(c.max_job_mib) * (1u128 << 20))
        ));
    }
    if let Some((free, age)) = capacity {
        ui.label(format!(
            "Last available space: {} ({} s ago); after reserve {}.",
            source_size(u128::from(free)),
            age,
            source_size(u128::from(free).saturating_sub(reserve))
        ));
        match allowance_remaining(c, free) {
            Some(remaining) if remaining >= 0 => {
                ui.label(format!("Configured allowance fits last reading: {} remains after allowance and reserve; actual fit unverified.", source_size(remaining as u128)));
            }
            Some(deficit) => {
                ui.label(format!(
                    "Configured allowance exceeds last reading by {}; Run preflight will recheck.",
                    source_size((-deficit) as u128)
                ));
            }
            None => {
                ui.label("No valid bounded job allowance; total fit not established.");
            }
        }
    } else {
        ui.label("Available space unknown; run diagnostics for a fresh reading.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_forecast_does_not_charge_video_stages() {
        let c = Config::default();
        let f = forecast(
            &c,
            &[Stage::Audio, Stage::Vision, Stage::Ocr],
            false,
            [Input {
                kind: crate::webdav::MediaKind::StillImage,
                source_bytes: Some(42),
                duration_seconds: None,
                audio_duration_seconds: None,
                bounded_probe: false,
                known_silent: false,
                interval_ms: None,
                saved: [false; 5],
            }],
        );
        assert_eq!(f.stage_attempts, [0, 0, 0, 1, 0]);
        assert_eq!(f.still_observations, 1);
        assert_eq!(f.ocr_unknown, 0);
        assert_eq!(f.possible_cache_bytes, 42);
        let mut c = Config::default();
        c.min_free_gib = 1;
        c.max_artifact_mib = 64;
        c.max_job_mib = 128;
        assert_eq!(allowance_remaining(&c, (1 << 30) + (128 << 20)), Some(0));
        assert_eq!(allowance_remaining(&c, 1 << 30), Some(-(128 << 20)));
    }
    #[test]
    fn separate_audio_and_video_durations_and_override() {
        let c = Config::default();
        let input = Input {
            kind: crate::webdav::MediaKind::Video,
            source_bytes: Some(100),
            duration_seconds: Some(6.),
            audio_duration_seconds: Some(2.),
            bounded_probe: false,
            known_silent: false,
            interval_ms: Some(500),
            saved: [false; 5],
        };
        let f = forecast(&c, &[Stage::Audio, Stage::Ocr], false, [input]);
        assert_eq!(f.wav_payload_bytes, 64_000);
        assert_eq!(f.ocr_slots, 12);
        let f = forecast(
            &c,
            &[Stage::Ocr],
            false,
            [Input {
                duration_seconds: None,
                ..input
            }],
        );
        assert_eq!(f.ocr_slots, 0);
        assert_eq!(f.ocr_unknown, 1);
        let f = forecast(
            &c,
            &[Stage::Audio],
            false,
            [Input {
                kind: crate::webdav::MediaKind::StillImage,
                ..input
            }],
        );
        assert_eq!(f.items, 0);
    }
    #[test]
    fn per_video_ceiling_and_unknown() {
        assert_eq!(slots(2.1, 700), Some(3));
        assert_eq!(slots(0.01, 500), Some(1));
        assert_eq!(slots(f64::NAN, 500), None);
        assert_eq!(slots(1., 0), None);
        let c = Config::default();
        let f = forecast(
            &c,
            &[Stage::Audio, Stage::Ocr],
            false,
            [
                Input {
                    kind: crate::webdav::MediaKind::Video,
                    source_bytes: Some(100),
                    duration_seconds: Some(60.),
                    audio_duration_seconds: None,
                    bounded_probe: false,
                    known_silent: false,
                    interval_ms: None,
                    saved: [false; 5],
                },
                Input {
                    kind: crate::webdav::MediaKind::Video,
                    source_bytes: None,
                    duration_seconds: None,
                    audio_duration_seconds: None,
                    bounded_probe: false,
                    known_silent: false,
                    interval_ms: None,
                    saved: [false; 5],
                },
            ],
        );
        assert_eq!(f.wav_payload_bytes, 1_920_000);
        assert_eq!(f.ocr_slots, 60);
        assert_eq!(f.source_unknown, 1);
        assert_eq!(f.cache_unknown, 1);
        assert_eq!(f.wav_unknown, 1);
        assert_eq!(f.ocr_unknown, 1);
    }
}
