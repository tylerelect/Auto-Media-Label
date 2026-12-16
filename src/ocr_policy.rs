//! Advisory only: never changes approved tags, queue targets, or execution settings.
use crate::{classification::Semantic, pipeline::Tag, vision::VisualEvidence};
use serde::{Deserialize, Serialize};

pub const REEL: &str = "media-form:reel";
pub const JOURNAL: &str = "media-form:journal";
pub const SCREEN: &str = "media-form:screen-recording";
pub const STILL: &str = "media-form:still-image";
pub const AUDIO: &str = "media-form:audio-only";
pub const OTHER: &str = "media-form:other";
pub const UNKNOWN: &str = "media-form:unknown";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Recommend,
    Review,
    NotApplicable,
}
impl Action {
    pub const ALL: [Self; 3] = [Self::Recommend, Self::Review, Self::NotApplicable];
    pub fn label(self) -> &'static str {
        match self {
            Self::Recommend => "Recommend OCR",
            Self::Review => "Review / optional",
            Self::NotApplicable => "Not applicable (advisory)",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub tag: String,
    pub action: Action,
    pub interval_ms: u64,
    pub explanation: String,
}
pub fn defaults() -> Vec<Rule> {
    [
        (
            REEL,
            Action::Recommend,
            700,
            "Captions and social overlays may be important",
        ),
        (
            SCREEN,
            Action::Recommend,
            500,
            "Screen contents may change quickly",
        ),
        (
            STILL,
            Action::Recommend,
            1000,
            "One independent image observation; no sampling interval",
        ),
        (
            JOURNAL,
            Action::Review,
            2000,
            "Journal videos may still contain important text",
        ),
        (
            AUDIO,
            Action::NotApplicable,
            1000,
            "Only actual audio-only media cannot contain video frames",
        ),
        (OTHER, Action::Review, 1000, "Inspect the visual evidence"),
        (UNKNOWN, Action::Review, 1000, "No reliable media-form tag"),
    ]
    .into_iter()
    .map(|(tag, action, interval_ms, explanation)| Rule {
        tag: tag.into(),
        action,
        interval_ms,
        explanation: explanation.into(),
    })
    .collect()
}
pub fn is_default(rules: &[Rule]) -> bool {
    rules == defaults()
}

/// Conservative proposals from existing validated evidence, not confidence scores.
/// Screen recording and audio-only remain unknown unless explicitly reviewed.
pub fn propose(semantic: &Semantic, visual: &VisualEvidence, category: &str) -> Tag {
    let (label, evidence) = if crate::classification::session_category(category).is_some() {
        (
            OTHER,
            format!("Recording format suggested by {category} evidence"),
        )
    } else if crate::classification::short_form_status(category, visual.sf_status) == Some(true) {
        (
            REEL,
            visual
                .sf_basis
                .clone()
                .unwrap_or_else(|| "Short-form visual suggestion; verify manually".into()),
        )
    } else if visual.sf_status == Some(false)
        && semantic.status == "analyzed"
        && matches!(
            semantic.category.as_str(),
            "Journal entry" | "Journal-programming ideas"
        )
        && !semantic.evidence.is_empty()
    {
        (
            JOURNAL,
            format!(
                "Non-short-form evidence plus {} analyzed transcript cues; verify journal form",
                semantic.evidence.len()
            ),
        )
    } else if category == crate::classification::JOURNAL_ENTRY
        && visual.subject.as_deref() == Some(crate::classification::JOURNAL_ENTRY)
    {
        (
            JOURNAL,
            "Selected frames suggest a personal recording and the transcript contains speech"
                .into(),
        )
    } else {
        (
            UNKNOWN,
            "Insufficient or conflicting media-form evidence; do not infer form from file size"
                .into(),
        )
    };
    Tag {
        label: label.into(),
        confidence: None,
        evidence,
    }
}

pub fn visible_tags(approval: Option<bool>, include_provisional: bool) -> bool {
    approval.unwrap_or(include_provisional)
}

pub fn recommend(
    rules: &[Rule],
    still: bool,
    tags: &[String],
    approved: bool,
    provisional: bool,
) -> (Action, Option<u64>, String) {
    if still {
        return (
            Action::Recommend,
            None,
            "Discovered still image; explicit manual selection required".into(),
        );
    }
    if !approved && !provisional {
        return (Action::Review, None, "No approved media-form tags".into());
    }
    let matches: Vec<_> = rules
        .iter()
        .filter(|r| tags.iter().any(|t| t.eq_ignore_ascii_case(&r.tag)))
        .collect();
    if matches.is_empty() {
        return (
            Action::Review,
            None,
            "No matching recommendation rule".into(),
        );
    }
    let first = matches[0];
    if matches
        .iter()
        .any(|r| r.action != first.action || r.interval_ms != first.interval_ms)
        || !(100..=60_000).contains(&first.interval_ms)
    {
        return (
            Action::Review,
            None,
            "Conflicting or invalid recommendation rules".into(),
        );
    }
    // A tag alone never proves absence of video. Never exclude a video.
    let action = if first.action == Action::NotApplicable {
        Action::Review
    } else {
        first.action
    };
    (
        action,
        Some(first.interval_ms),
        format!(
            "{}: {} ({})",
            first.tag,
            first.explanation,
            if approved { "approved" } else { "provisional" }
        ),
    )
}

pub fn recommend_for_category(
    rules: &[Rule],
    still: bool,
    tags: &[String],
    approved: bool,
    provisional: bool,
    category: Option<&str>,
) -> (Action, Option<u64>, String) {
    if !still && (approved || provisional) && matches!(category, Some("Food" | "SF – food")) {
        return (
            Action::Recommend,
            None,
            "Check recipes, ingredients and food captions at the current sampling interval".into(),
        );
    }
    recommend(rules, still, tags, approved, provisional)
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejected_tags_never_match_as_provisional() {
        use super::visible_tags;
        for provisional in [false, true] {
            assert!(visible_tags(Some(true), provisional));
            assert!(!visible_tags(Some(false), provisional));
            assert_eq!(visible_tags(None, provisional), provisional);
        }
    }

    use super::*;
    #[test]
    fn recommendations_never_exclude_videos() {
        let rules = defaults();
        assert_eq!(
            recommend(&rules, false, &[REEL.into()], false, false).0,
            Action::Review
        );
        assert_eq!(
            recommend(&rules, false, &[REEL.into()], true, false).0,
            Action::Recommend
        );
        assert_eq!(
            recommend(&rules, false, &[REEL.into(), JOURNAL.into()], true, false).0,
            Action::Review
        );
        assert_eq!(
            recommend(&rules, false, &[AUDIO.into()], true, false).0,
            Action::Review
        );
        assert_eq!(recommend(&rules, true, &[], false, false).1, None);
    }
}
