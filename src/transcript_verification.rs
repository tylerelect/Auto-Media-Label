//! Conservative ASR review hints and bounded retry planning. Text patterns alone cannot establish acoustic truth.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

pub const MAX_RETRY_WINDOWS: usize = 12;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub auto_retry: bool,
    pub detect_repetition: bool,
    pub detect_gaps: bool,
    pub detect_timing: bool,
    pub detect_low_confidence: bool,
    pub token_probability_threshold: f32,
    pub max_attempts: u32,
    pub chunk_seconds: u32,
    pub overlap_seconds: u32,
    pub max_word_rate: u32,
    pub alternate_vad: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub enhanced_audio: bool,
}
fn is_false(value: &bool) -> bool {
    !*value
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_retry: true,
            detect_repetition: true,
            detect_gaps: true,
            detect_timing: true,
            detect_low_confidence: true,
            token_probability_threshold: 0.35,
            max_attempts: 3,
            chunk_seconds: 15,
            overlap_seconds: 3,
            max_word_rate: 8,
            alternate_vad: true,
            enhanced_audio: false,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.token_probability_threshold.is_finite()
                && (0.0..=1.0).contains(&self.token_probability_threshold),
            "Invalid token probability threshold"
        );
        ensure!(
            [1, 2, 3, 5].contains(&self.max_attempts),
            "Verification attempts must be 1, 2, 3 or 5"
        );
        ensure!(
            (10..=30).contains(&self.chunk_seconds)
                && (2..=5).contains(&self.overlap_seconds)
                && self.overlap_seconds * 2 < self.chunk_seconds,
            "Invalid verification chunk length or overlap"
        );
        ensure!(
            (3..=20).contains(&self.max_word_rate),
            "Invalid verification words per second"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlaggedRange {
    pub start_ms: u64,
    pub end_ms: u64,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub ranges: Vec<FlaggedRange>,
    pub speech_evidence_available: bool,
    pub confidence_available: bool,
    pub attempts: Vec<Attempt>,
    #[serde(default)]
    pub comparisons: Vec<Comparison>,
}
/// Time aligned evidence for review; agreement never authorizes an automatic edit.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub attempt: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub matching_cues: usize,
    pub differing_cues: usize,
    pub repetition_flag: bool,
    pub selection: String,
}
pub fn compare(
    original: &str,
    candidate: &str,
    duration: f64,
    attempt: usize,
    start_ms: u64,
    end_ms: u64,
) -> Result<Comparison> {
    let original = crate::subtitles::cues(original, duration)?;
    let candidate = crate::subtitles::cues(candidate, duration)?;
    let mut result = Comparison {
        attempt,
        start_ms,
        end_ms,
        matching_cues: 0,
        differing_cues: 0,
        repetition_flag: false,
        selection: "needs review".into(),
    };
    for cue in candidate
        .iter()
        .filter(|c| c.end > start_ms && c.start < end_ms)
    {
        let normalized = words(&cue.text);
        result.repetition_flag |= repeated(&normalized);
        let matches = original.iter().any(|old| {
            old.end > cue.start && old.start < cue.end && words(&old.text) == normalized
        });
        if matches {
            result.matching_cues += 1;
        } else {
            result.differing_cues += 1;
        }
    }
    Ok(result)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub start_ms: u64,
    pub end_ms: u64,
    pub args: Vec<String>,
    pub txt: Option<String>,
    pub srt: Option<String>,
    pub log: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub enhanced_audio: bool,
}
impl Report {
    pub fn requires_review(&self) -> bool {
        !self.ranges.is_empty()
    }
    pub fn retry_windows(&self, settings: &Settings, duration_ms: u64) -> Vec<(u64, u64)> {
        if !settings.enabled || !settings.auto_retry {
            return Vec::new();
        }
        let chunk = u64::from(settings.chunk_seconds) * 1000;
        let overlap = u64::from(settings.overlap_seconds) * 1000;
        let mut windows = Vec::new();
        // A fixed total budget bounds long-loop recovery. Unattempted ranges stay flagged.
        for range in &self.ranges {
            let mut start = range.start_ms.saturating_sub(overlap);
            let end = range.end_ms.saturating_add(overlap).min(duration_ms);
            while start < end && windows.len() < MAX_RETRY_WINDOWS {
                let next = start.saturating_add(chunk).min(end);
                windows.push((start, next));
                if next == end {
                    break;
                }
                start = next - overlap;
            }
        }
        windows
    }
}
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn repeated(words: &[String]) -> bool {
    // Three adjacent copies of a multi-word phrase, or six identical words.
    (1..=12).any(|n| {
        let copies = if n == 1 { 6 } else { 3 };
        words
            .windows(n * copies)
            .any(|window| window.chunks_exact(n).all(|part| part == &window[..n]))
    })
}
fn flag(ranges: &mut Vec<FlaggedRange>, start_ms: u64, end_ms: u64, reason: &str) {
    if end_ms > start_ms {
        ranges.push(FlaggedRange {
            start_ms,
            end_ms,
            reasons: vec![reason.into()],
        });
    }
}

/// Consume actual Whisper full JSON probabilities. Missing values remain unknown.
pub fn apply_token_evidence(
    report: &mut Report,
    json: &serde_json::Value,
    duration: f64,
    settings: &Settings,
) {
    let Some(segments) = json["transcription"].as_array() else {
        return;
    };
    for segment in segments {
        let Some(tokens) = segment["tokens"].as_array() else {
            continue;
        };
        for token in tokens {
            let Some(p) = token["p"].as_f64().filter(|p| (0.0..=1.0).contains(p)) else {
                continue;
            };
            let text = token["text"].as_str().unwrap_or_default();
            if !text.chars().any(char::is_alphanumeric)
                || text.starts_with("[_")
                || text.starts_with("<|")
            {
                continue;
            }
            report.confidence_available = true;
            if !settings.enabled
                || !settings.detect_low_confidence
                || p >= f64::from(settings.token_probability_threshold)
            {
                continue;
            }
            let offsets = if token["offsets"].is_object() {
                &token["offsets"]
            } else {
                &segment["offsets"]
            };
            let (Some(start), Some(end)) = (offsets["from"].as_u64(), offsets["to"].as_u64())
            else {
                continue;
            };
            let end = end.min((duration.max(0.) * 1000.) as u64);
            flag(&mut report.ranges, start, end, "low token probability");
        }
    }
    merge_ranges(&mut report.ranges);
}

fn merge_ranges(ranges: &mut Vec<FlaggedRange>) {
    ranges.sort_by_key(|r| (r.start_ms, r.end_ms));
    let mut merged: Vec<FlaggedRange> = Vec::new();
    for range in ranges.drain(..) {
        if let Some(last) = merged
            .last_mut()
            .filter(|last| range.start_ms <= last.end_ms)
        {
            last.end_ms = last.end_ms.max(range.end_ms);
            for reason in range.reasons {
                if !last.reasons.contains(&reason) {
                    last.reasons.push(reason);
                }
            }
        } else {
            merged.push(range);
        }
    }
    *ranges = merged;
}

/// Replace only complete cues inside the decoded window. Boundary cues stay
/// intact; overlapping candidate cues are omitted rather than duplicating text.
pub fn select_candidate(
    current: &str,
    candidate: &str,
    duration: f64,
    start: u64,
    end: u64,
) -> Result<(String, String)> {
    ensure!(start < end, "Invalid candidate range");
    let original = crate::subtitles::cues(current, duration)?;
    let alternative = crate::subtitles::cues(candidate, duration)?;
    let mut kept = Vec::new();
    for cue in original {
        if cue.start < start || cue.end > end {
            kept.push(cue);
        }
    }
    let mut added = 0;
    for cue in alternative {
        if cue.start >= start
            && cue.end <= end
            && !kept
                .iter()
                .any(|old| old.start < cue.end && cue.start < old.end)
        {
            kept.push(cue);
            added += 1;
        }
    }
    ensure!(
        added > 0,
        "No candidate cues fit the range without overlapping boundary cues"
    );
    kept.sort_by_key(|cue| (cue.start, cue.end));
    let mut txt = String::new();
    let mut srt = String::new();
    for (index, cue) in kept.iter().enumerate() {
        txt.push_str(&cue.text);
        txt.push('\n');
        srt.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            crate::subtitles::render_time(cue.start),
            crate::subtitles::render_time(cue.end),
            cue.text
        ));
    }
    crate::subtitles::validate(&txt, &srt, duration)?;
    Ok((txt, srt))
}
pub fn inspect(
    srt: &str,
    duration_seconds: f64,
    speech: &[(u64, u64)],
    settings: &Settings,
) -> Result<Report> {
    settings.validate()?;
    let cues = crate::subtitles::cues(srt, duration_seconds)?;
    let mut report = Report {
        ranges: Vec::new(),
        speech_evidence_available: !speech.is_empty(),
        confidence_available: false,
        attempts: Vec::new(),
        comparisons: Vec::new(),
    };
    if !settings.enabled {
        return Ok(report);
    }
    let mut same_start = 0;
    let mut previous = Vec::new();
    let mut same = 0;
    for cue in &cues {
        let current = words(&cue.text);
        if settings.detect_repetition {
            if repeated(&current) {
                flag(
                    &mut report.ranges,
                    cue.start,
                    cue.end,
                    "repeated phrase within cue",
                );
            }
            if current == previous && !current.is_empty() {
                same += 1;
                if same >= 3 || (current.len() >= 4 && cue.end - same_start >= 20_000) {
                    flag(
                        &mut report.ranges,
                        same_start,
                        cue.end,
                        "consecutive matching cues",
                    );
                }
            } else {
                same = 1;
                same_start = cue.start;
            }
        }
        if settings.detect_timing
            && current.len() as u64 * 1000
                > u64::from(settings.max_word_rate) * (cue.end - cue.start).max(250)
        {
            flag(
                &mut report.ranges,
                cue.start,
                cue.end.max(cue.start + 1),
                "implausible word rate",
            );
        }
        previous = current;
    }
    if settings.detect_gaps {
        for &(start, end) in speech {
            let mut at = start;
            for cue in cues.iter().filter(|cue| cue.end > start && cue.start < end) {
                let gap_end = cue.start.min(end);
                if gap_end.saturating_sub(at) >= 3000 {
                    flag(
                        &mut report.ranges,
                        at,
                        gap_end,
                        "speech evidence without transcript",
                    );
                }
                at = at.max(cue.end);
            }
            if end.saturating_sub(at) >= 3000 {
                flag(
                    &mut report.ranges,
                    at,
                    end,
                    "speech evidence without transcript",
                );
            }
        }
    }
    merge_ranges(&mut report.ranges);
    Ok(report)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_evidence_distinguishes_missing_and_low_probability() {
        let settings = Settings::default();
        let mut report = inspect("", 10., &[], &settings).unwrap();
        apply_token_evidence(
            &mut report,
            &serde_json::json!({"transcription": []}),
            10.,
            &settings,
        );
        assert!(!report.confidence_available);
        let evidence = serde_json::json!({"transcription": [{"offsets": {"from": 1000, "to": 2000}, "tokens": [{"text": " word", "p": 0.2}]}]});
        apply_token_evidence(&mut report, &evidence, 10., &settings);
        assert!(report.confidence_available);
        assert_eq!(
            (report.ranges[0].start_ms, report.ranges[0].end_ms),
            (1000, 2000)
        );
    }
    #[test]
    fn selection_preserves_boundary_cues_and_replaces_only_complete_cues() {
        let original = "1\n00:00:00,000 --> 00:00:03,000\nBefore\n\n2\n00:00:03,000 --> 00:00:05,000\nOld\n\n3\n00:00:05,000 --> 00:00:08,000\nAfter\n";
        let candidate =
            "1\n00:00:02,000 --> 00:00:04,000\nOverlap\n\n2\n00:00:04,000 --> 00:00:05,000\nNew\n";
        let (txt, srt) = select_candidate(original, candidate, 8., 2000, 5000).unwrap();
        assert_eq!(txt, "Before\nNew\nAfter\n");
        assert_eq!(crate::subtitles::validate(&txt, &srt, 8.).unwrap(), 3);
        assert!(select_candidate(original, candidate, 8., 6000, 7000).is_err());
    }
    #[test]
    fn flags_repeated_long_segments_and_bounds_windows() {
        let text = "1\n00:00:00,000 --> 00:00:30,000\nI live in the city\n\n2\n00:00:30,000 --> 00:01:00,000\nI live in the city\n";
        let settings = Settings::default();
        let report = inspect(text, 60., &[], &settings).unwrap();
        assert_eq!(
            (report.ranges[0].start_ms, report.ranges[0].end_ms),
            (0, 60000)
        );
        let windows = report.retry_windows(&settings, 60000);
        assert_eq!(windows[0], (0, 15000));
        assert_eq!(windows[1], (12000, 27000));
    }
    #[test]
    fn legitimate_short_repetition_requires_no_automatic_changes() {
        let text = "1\n00:00:00,000 --> 00:00:03,000\nYes yes yes\n";
        assert!(!inspect(text, 10., &[], &Settings::default())
            .unwrap()
            .requires_review());
        assert!(inspect(text, 10., &[(0, 10000)], &Settings::default())
            .unwrap()
            .requires_review());
    }
}
