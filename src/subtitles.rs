//! Validates Whisper SRT and produces separate annotated views. Original transcript artifacts retain their exact bytes and timing.

use crate::pipeline::MusicWindow;
use anyhow::{ensure, Context, Result};
use std::fmt::Write;

pub(crate) struct Cue {
    pub start: u64,
    pub end: u64,
    pub text: String,
}

fn timestamp(s: &str) -> Result<u64> {
    let (h, rest) = s.split_once(':').context("Bad timestamp")?;
    let (m, rest) = rest.split_once(':').context("Bad timestamp")?;
    let (sec, ms) = rest.split_once(',').context("Bad timestamp")?;
    ensure!(
        h.len() >= 2 && m.len() == 2 && sec.len() == 2 && ms.len() == 3,
        "Bad timestamp width"
    );
    let h: u64 = h.parse()?;
    let m: u64 = m.parse()?;
    let sec: u64 = sec.parse()?;
    let ms: u64 = ms.parse()?;
    ensure!(
        h < 100000 && m < 60 && sec < 60 && ms < 1000,
        "Timestamp out of range"
    );
    Ok(((h * 60 + m) * 60 + sec) * 1000 + ms)
}
pub(crate) fn cues(srt: &str, seconds: f64) -> Result<Vec<Cue>> {
    ensure!(
        seconds.is_finite() && seconds > 0.,
        "Invalid audio duration"
    );
    ensure!(!srt.contains('\0'), "Unexpected NUL in transcript");
    let clean = srt.replace("\r\n", "\n");
    let mut prev = 0;
    let mut prev_end = 0;
    let mut cues = Vec::new();
    for block in clean.trim().split("\n\n").filter(|x| !x.trim().is_empty()) {
        let mut lines = block.lines();
        let n: usize = lines.next().context("Missing cue number")?.trim().parse()?;
        ensure!(n == cues.len() + 1, "SRT cue order invalid");
        let (a, b) = lines
            .next()
            .context("Missing cue timestamp")?
            .split_once(" --> ")
            .context("Bad SRT timestamp separator")?;
        let a = timestamp(a.trim())?;
        let b = timestamp(b.trim())?;
        ensure!(
            a >= prev && b >= prev_end && b >= a && b as f64 <= seconds * 1000. + 1500.,
            "SRT timestamps out of sequence or outside audio"
        );
        let text = lines.collect::<Vec<_>>().join("\n");
        ensure!(!text.trim().is_empty(), "SRT cue missing text");
        cues.push(Cue {
            start: a,
            end: b,
            text,
        });
        prev = a;
        prev_end = b;
    }
    Ok(cues)
}

fn validate_text(txt: &str, cues: &[Cue]) -> Result<()> {
    let expected = cues
        .iter()
        .flat_map(|cue| cue.text.chars())
        .filter(|c| !c.is_whitespace());
    ensure!(
        txt.chars().filter(|c| !c.is_whitespace()).eq(expected),
        "TXT/SRT text differs beyond whitespace; review outputs"
    );
    Ok(())
}

pub fn validate(txt: &str, srt: &str, seconds: f64) -> Result<usize> {
    let cues = cues(srt, seconds)?;
    validate_text(txt, &cues)?;
    Ok(cues.len())
}

pub(crate) fn render_time(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1_000 % 60,
        ms % 1_000
    )
}

/// Add one marker per sustained music interval. When it begins during speech,
/// include it in that caption. In a gap, use a short standalone timed cue.
pub fn annotate(
    txt: &str,
    srt: &str,
    seconds: f64,
    windows: &[MusicWindow],
) -> Result<Option<(String, String)>> {
    let mut speech = cues(srt, seconds)?;
    validate_text(txt, &speech)?;
    let mut standalone = Vec::new();
    let mut inserted = false;
    for window in windows.iter().filter(|w| w.evidence_count >= 2) {
        let start = (window.start * 1_000.).round() as u64;
        let end = (window.end * 1_000.).round() as u64;
        let next = speech.partition_point(|cue| cue.end <= start);
        if let Some(cue) = speech.get_mut(next).filter(|cue| cue.start <= start) {
            if !cue
                .text
                .lines()
                .any(|line| line.trim().eq_ignore_ascii_case("[music]"))
            {
                cue.text.insert_str(0, "[music]\n");
                inserted = true;
            }
        } else {
            let marker_end = speech
                .get(next)
                .map_or(end, |cue| cue.start.min(end))
                .min(start.saturating_add(1_000));
            if start < marker_end {
                standalone.push(Cue {
                    start,
                    end: marker_end,
                    text: "[music]".into(),
                });
                inserted = true;
            }
        }
    }
    if !inserted {
        return Ok(None);
    }
    speech.extend(standalone);
    speech.sort_by_key(|cue| (cue.start, cue.end));
    let mut txt = String::new();
    let mut srt = String::new();
    for (index, cue) in speech.iter().enumerate() {
        writeln!(txt, "{}", cue.text)?;
        writeln!(
            srt,
            "{}\n{} --> {}\n{}\n",
            index + 1,
            render_time(cue.start),
            render_time(cue.end),
            cue.text
        )?;
    }
    validate(&txt, &srt, seconds)?;
    Ok(Some((txt, srt)))
}

#[derive(serde::Serialize)]
pub struct Marker {
    pub at_ms: u64,
    pub label: &'static str,
}

pub fn annotate_events(
    txt: &str,
    srt: &str,
    seconds: f64,
    mut markers: Vec<Marker>,
) -> Result<(String, String, Vec<Marker>)> {
    let mut speech = cues(srt, seconds)?;
    validate_text(txt, &speech)?;
    let end_ms = (seconds * 1000.).round() as u64;
    ensure!(
        markers.iter().all(|marker| marker.at_ms <= end_ms),
        "Sound marker outside audio"
    );
    markers.sort_by_key(|marker| (marker.at_ms, marker.label));
    markers.dedup_by_key(|marker| (marker.at_ms, marker.label));
    let mut standalone = Vec::new();
    let mut in_speech = vec![Vec::new(); speech.len()];
    let mut index = 0;
    while index < markers.len() {
        let at = markers[index].at_ms;
        let next = index + markers[index..].partition_point(|marker| marker.at_ms == at);
        let text = markers[index..next]
            .iter()
            .map(|marker| marker.label)
            .collect::<Vec<_>>()
            .join("\n");
        let speech_index = speech.partition_point(|cue| cue.end <= at);
        if let Some(cue) = speech.get(speech_index).filter(|cue| cue.start <= at) {
            in_speech[speech_index].push((at == cue.start, text));
        } else {
            let next_speech = speech
                .get(speech_index)
                .map_or(end_ms, |cue| cue.start.min(end_ms));
            let next_marker = markers.get(next).map_or(end_ms, |marker| marker.at_ms);
            let end = next_speech.min(next_marker).min(at.saturating_add(1_000));
            if at < end {
                standalone.push(Cue {
                    start: at,
                    end,
                    text,
                });
            }
        }
        index = next;
    }
    for (cue, entries) in speech.iter_mut().zip(in_speech) {
        let (head, tail): (Vec<_>, Vec<_>) = entries.into_iter().partition(|(first, _)| *first);
        let mut lines: Vec<_> = head.into_iter().map(|(_, text)| text).collect();
        lines.push(std::mem::take(&mut cue.text));
        lines.extend(tail.into_iter().map(|(_, text)| text));
        cue.text = lines.join("\n");
    }
    speech.extend(standalone);
    speech.sort_by_key(|cue| (cue.start, cue.end));
    let mut text = String::new();
    let mut subtitles = String::new();
    for (index, cue) in speech.iter().enumerate() {
        writeln!(text, "{}", cue.text)?;
        writeln!(
            subtitles,
            "{}\n{} --> {}\n{}\n",
            index + 1,
            render_time(cue.start),
            render_time(cue.end),
            cue.text
        )?;
    }
    validate(&text, &subtitles, seconds)?;
    Ok((text, subtitles, markers))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(start: f64, end: f64, evidence_count: usize) -> MusicWindow {
        MusicWindow {
            start,
            end,
            peak_confidence: 0.83,
            evidence_count,
        }
    }

    #[test]
    fn marks_music_around_speech_and_skips_isolated_detection() {
        let input = "1\n00:00:02,000 --> 00:00:04,000\nHello there\n\n2\n00:00:09,000 --> 00:00:11,000\nMore speech\n";
        let (text, srt) = annotate(
            "Hello there\nMore speech\n",
            input,
            20.,
            &[window(3., 6., 2), window(8., 11., 2), window(14., 17., 1)],
        )
        .unwrap()
        .unwrap();
        assert_eq!(text, "[music]\nHello there\n[music]\nMore speech\n");
        assert!(srt.contains("1\n00:00:02,000 --> 00:00:04,000\n[music]\nHello there"));
        assert!(srt.contains("2\n00:00:08,000 --> 00:00:09,000\n[music]"));
        assert!(srt.contains("3\n00:00:09,000 --> 00:00:11,000\nMore speech"));
        assert_eq!(validate(&text, &srt, 20.).unwrap(), 3);
        assert!(annotate("", "", 20., &[window(14., 17., 1)])
            .unwrap()
            .is_none());
    }
}
