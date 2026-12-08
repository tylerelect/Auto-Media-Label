//! Parses and aggregates local SoundAnalysis output. Detection confidence is not volume, and sound evidence stays separate from speech.

use crate::{
    classification::{Sound, SoundAccumulator},
    config::Config,
    pipeline::SoundEvent,
    process::MediaSandbox,
    safety,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io::Write, path::Path, sync::atomic::AtomicBool, time::Duration};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    classifier: String,
    window_seconds: f64,
    overlap_factor: f64,
    labels: Vec<String>,
}

#[derive(Default, Serialize)]
pub struct Coverage {
    duration: f64,
    pub analyzed_seconds: f64,
    pub event_count: usize,
    window_count: usize,
    #[serde(skip)]
    previous: Option<(f64, f64)>,
    #[serde(skip)]
    maximum_end: f64,
    #[serde(skip)]
    names: BTreeSet<String>,
    profile: Option<Profile>,
    completed: bool,
}
impl Coverage {
    fn record(&mut self, line: &str) -> Result<Option<SoundEvent>> {
        ensure!(!self.completed, "SoundAnalysis data after completion");
        if line == r#"{"completed":true}"# {
            self.completed = true;
            return Ok(None);
        }
        if self.profile.is_none() && self.event_count == 0 && line.contains("\"classifier\"") {
            let profile: Profile = serde_json::from_str(line)?;
            ensure!(
                profile.classifier == "version1"
                    && (0.01..=60.).contains(&profile.window_seconds)
                    && (0.0..1.).contains(&profile.overlap_factor)
                    && !profile.labels.is_empty()
                    && profile.labels.len() <= 4096
                    && profile.labels.windows(2).all(|p| p[0] < p[1])
                    && profile.labels.iter().all(|label| valid_label(label)),
                "Invalid SoundAnalysis classifier profile"
            );
            self.profile = Some(profile);
            return Ok(None);
        }
        let event: SoundEvent = serde_json::from_str(line)?;
        let end = event.start + event.duration;
        ensure!(
            event.start.is_finite()
                && event.start >= 0.
                && event.duration > 0.
                && event.start < self.duration
                && end <= self.duration + 3.
                && (0.0..=1.0).contains(&event.confidence)
                && valid_label(&event.label)
                && self
                    .profile
                    .as_ref()
                    .is_none_or(|p| p.labels.binary_search(&event.label).is_ok()),
            "Invalid SoundAnalysis event"
        );
        if let Some((start, prev_end)) = self.previous {
            ensure!(
                event.start >= start && (event.start != start || end == prev_end),
                "SoundAnalysis windows are unordered or inconsistent"
            );
        }
        if self.previous.is_none_or(|(start, _)| start != event.start) {
            self.names.clear();
            let start = event.start.max(self.maximum_end);
            self.analyzed_seconds += (end.min(self.duration) - start).max(0.);
            self.window_count += 1;
            self.maximum_end = self.maximum_end.max(end);
        }
        ensure!(
            self.names.insert(event.label.clone()),
            "Duplicate SoundAnalysis label in a window"
        );
        self.previous = Some((event.start, end));
        self.event_count += 1;
        Ok(Some(event))
    }
}

fn valid_label(label: &str) -> bool {
    !label.trim().is_empty() && label.len() <= 200 && !label.chars().any(char::is_control)
}

pub fn analyze(
    config: &Config,
    root: &Path,
    directory: &Path,
    audio: &Path,
    duration: f64,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
) -> Result<(Coverage, Vec<Sound>)> {
    crate::thermal::dispatch(
        &config.native_helper,
        &config.thermal_policy,
        cancel,
        false,
        || {},
    )?;
    safety::free(root, config.min_free_gib, 0)?;
    let mut coverage = Coverage {
        duration,
        ..Default::default()
    };
    let mut events = SoundAccumulator::new(duration, &config.sound_settings);
    // The parent writes the raw stream into a new file. Failed recordings keep their partial log.
    let mut output = safety::create_new(&directory.join("sound-events.jsonl"))?;
    let result = MediaSandbox::default().stream_stdout(
        &config.native_helper,
        &[
            "analyze".into(),
            audio.to_str().context("Non-UTF8 WAV path")?.into(),
        ],
        cancel,
        Duration::from_secs(86_400),
        &mut |line| {
            writeln!(output, "{line}")?;
            if let Some(event) = coverage.record(line)? {
                progress(((event.start + event.duration) / duration).clamp(0., 1.) as f32);
                events.push(&event);
            }
            Ok(())
        },
        || {
            crate::thermal::check_active(
                &config.native_helper,
                &config.thermal_policy,
                cancel,
                false,
            )?;
            safety::free(root, config.min_free_gib, 0).map(|_| ())
        },
    );
    output.sync_all()?;
    result?;
    ensure!(
        coverage.completed,
        "SoundAnalysis completion marker missing"
    );
    Ok((coverage, events.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_duplicates_reversed_windows_and_reports_unanalyzed_time() {
        let mut coverage = Coverage {
            duration: 12.,
            ..Default::default()
        };
        let event = r#"{"start":2,"duration":3,"label":"music","confidence":0.8}"#;
        coverage.record(event).unwrap();
        assert!(coverage.record(event).is_err());
        assert!(coverage
            .record(&event.replace("\"start\":2", "\"start\":1"))
            .is_err());
        coverage
            .record(&event.replace("\"start\":2", "\"start\":4"))
            .unwrap();
        coverage.record(r#"{"completed":true}"#).unwrap();
        assert!(coverage.record(event).is_err());
        assert_eq!(coverage.analyzed_seconds, 5.);
    }
}
