//! Local discovery presentation, filtering and artifact status. It does not perform processing or mutate the remote library.

use crate::webdav::Media;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Date(u32, u32, u32);

impl Date {
    fn parse(text: &str) -> Option<Self> {
        let (year, month, day) = match text.len() {
            8 if text.bytes().all(|b| b.is_ascii_digit()) => (&text[..4], &text[4..6], &text[6..]),
            10 if text.is_ascii() => {
                let sep = text.as_bytes()[4];
                if !matches!(sep, b'-' | b'_') || text.as_bytes()[7] != sep {
                    return None;
                }
                (&text[..4], &text[5..7], &text[8..])
            }
            _ => return None,
        };
        if ![year, month, day]
            .iter()
            .all(|part| part.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let year: u32 = year.parse().ok()?;
        let month: u32 = month.parse().ok()?;
        let day: u32 = day.parse().ok()?;
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return None,
        };
        (year > 0 && (1..=days).contains(&day)).then_some(Self(year, month, day))
    }
}

impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.0, self.1, self.2)
    }
}

pub fn filename_date(path: &str) -> Option<Date> {
    let name = Path::new(path).file_stem()?.to_str()?;
    let bytes = name.as_bytes();
    for (start, byte) in bytes.iter().enumerate() {
        if !byte.is_ascii_digit() || (start > 0 && bytes[start - 1].is_ascii_digit()) {
            continue;
        }
        for len in [10, 8] {
            let end = start + len;
            if bytes.get(end).is_some_and(u8::is_ascii_digit) {
                continue;
            }
            if let Some(date) = name.get(start..end).and_then(Date::parse) {
                return Some(date);
            }
        }
    }
    None
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sort {
    #[default]
    Path,
    Newest,
    Oldest,
    Largest,
    Smallest,
}

impl Sort {
    pub const ALL: [Self; 5] = [
        Self::Path,
        Self::Newest,
        Self::Oldest,
        Self::Largest,
        Self::Smallest,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Path => "Path",
            Self::Newest => "Newest filename date",
            Self::Oldest => "Oldest filename date",
            Self::Largest => "Largest file",
            Self::Smallest => "Smallest file",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Processing {
    #[default]
    All,
    Unprocessed,
    Partial,
    Complete,
}

#[cfg(test)]
pub fn known_source_bytes<'a>(media: impl IntoIterator<Item = &'a Media>) -> (u128, usize) {
    media
        .into_iter()
        .fold((0, 0), |(total, missing), item| match item.bytes {
            Some(bytes) => (total + u128::from(bytes), missing),
            None => (total, missing + 1),
        })
}

pub fn decimal_units(bytes: u128, unit: u128) -> String {
    let thousandths = ((bytes % unit) * 1_000 + unit / 2) / unit;
    let whole = bytes / unit + u128::from(thousandths == 1_000);
    let fraction = thousandths % 1_000;
    format!("{whole}.{fraction:03}")
}

pub fn source_size(bytes: u128) -> String {
    if bytes >= 1_000_000_000 {
        format!("{} GB", decimal_units(bytes, 1_000_000_000))
    } else {
        format!("{} MB", decimal_units(bytes, 1_000_000))
    }
}
impl Processing {
    pub const ALL: [Self; 4] = [Self::All, Self::Unprocessed, Self::Partial, Self::Complete];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Unprocessed => "Unprocessed",
            Self::Partial => "Partial",
            Self::Complete => "All stages saved",
        }
    }
}

#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Search {
    pub text: String,
    pub folder: String,
    pub extension: String,
    pub from: String,
    pub through: String,
    pub min_mib: String,
    pub max_mib: String,
    pub missing_date: bool,
    pub needs_transcript: bool,
    pub needs_tags: bool,
    pub sort: Sort,
}

pub struct Filter {
    text: String,
    folder: String,
    extension: String,
    from: Option<Date>,
    through: Option<Date>,
    min: Option<u64>,
    max: Option<u64>,
    missing_date: bool,
    needs_transcript: bool,
    needs_tags: bool,
}

impl Search {
    pub fn filter(&self) -> Result<Filter, &'static str> {
        fn parse<T>(
            raw: &str,
            f: impl FnOnce(&str) -> Option<T>,
            error: &'static str,
        ) -> Result<Option<T>, &'static str> {
            let text = raw.trim();
            if text.is_empty() {
                Ok(None)
            } else {
                f(text).map(Some).ok_or(error)
            }
        }
        fn size(text: &str) -> Option<u64> {
            let lower = text.to_ascii_lowercase();
            let (number, unit) = [
                ("gib", 1_073_741_824.),
                ("mib", 1_048_576.),
                ("gb", 1_000_000_000.),
                ("mb", 1_000_000.),
            ]
            .into_iter()
            .find_map(|(suffix, factor)| lower.strip_suffix(suffix).map(|n| (n.trim(), factor)))
            .unwrap_or((lower.as_str(), 1_048_576.));
            let bytes = number.parse::<f64>().ok()? * unit;
            (bytes.is_finite() && bytes >= 0. && bytes < u64::MAX as f64)
                .then_some(bytes.round() as u64)
        }
        let from = parse(
            &self.from,
            Date::parse,
            "Enter a valid From date (YYYY-MM-DD).",
        )?;
        let through = parse(
            &self.through,
            Date::parse,
            "Enter a valid Through date (YYYY-MM-DD).",
        )?;
        let min = parse(
            &self.min_mib,
            size,
            "Enter a nonnegative minimum size (MiB by default, or MB, GB, GiB).",
        )?;
        let max = parse(
            &self.max_mib,
            size,
            "Enter a nonnegative maximum size (MiB by default, or MB, GB, GiB).",
        )?;
        if from.zip(through).is_some_and(|(a, b)| a > b) {
            return Err("From date is after Through date.");
        }
        if min.zip(max).is_some_and(|(a, b)| a > b) {
            return Err("Minimum size is greater than maximum size.");
        }
        Ok(Filter {
            text: self.text.trim().to_lowercase(),
            folder: self.folder.trim().to_lowercase(),
            extension: self
                .extension
                .trim()
                .trim_start_matches('.')
                .to_ascii_lowercase(),
            from,
            through,
            min,
            max,
            missing_date: self.missing_date,
            needs_transcript: self.needs_transcript,
            needs_tags: self.needs_tags,
        })
    }
}

impl Filter {
    pub fn matches(&self, media: &Media, date: Option<Date>, transcript: bool, tags: bool) -> bool {
        if self.needs_transcript && transcript || self.needs_tags && tags {
            return false;
        }
        if !self.text.is_empty() && !media.relative.to_lowercase().contains(&self.text) {
            return false;
        }
        let path = Path::new(&media.relative);
        if !self.folder.is_empty()
            && !path
                .parent()
                .is_some_and(|p| p.to_string_lossy().to_lowercase().contains(&self.folder))
        {
            return false;
        }
        if !self.extension.is_empty()
            && !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(&self.extension))
        {
            return false;
        }
        if self.missing_date && date.is_some() {
            return false;
        }
        if self.from.is_some_and(|min| date.is_none_or(|d| d < min))
            || self.through.is_some_and(|max| date.is_none_or(|d| d > max))
        {
            return false;
        }
        if self
            .min
            .is_some_and(|min| media.bytes.is_none_or(|size| size < min))
            || self
                .max
                .is_some_and(|max| media.bytes.is_none_or(|size| size > max))
        {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_camera_roll_dates_from_titles_only() {
        for name in [
            "Camera Roll/2026/11/20261128_230828000_iOS.mp4",
            "VID_2026-11-28_23-08.MOV",
            "Camera_2026_11_28.mp4",
        ] {
            assert_eq!(filename_date(name).unwrap().to_string(), "2026-11-28");
        }
        assert!(filename_date("2026/11/ordinary.mp4").is_none());
        assert!(filename_date("20260229.mp4").is_none());
        assert!(filename_date("20240229.mp4").is_some());
        assert!(filename_date("IMG_20261128999.mp4").is_none());
    }

    #[test]
    fn combines_filters_and_excludes_unknown_metadata_from_ranges() {
        let mut media = Media {
            kind: crate::webdav::MediaKind::Video,
            relative: "Camera Roll/2026/20261128_230828000_iOS.MP4".into(),
            bytes: Some(2 * 1_048_576),
            url: String::new(),
            etag: String::new(),
            modified: String::new(),
            key: String::new(),
            revision: String::new(),
            reliable: false,
        };
        let search = Search {
            from: "2026-11-28".into(),
            through: "2026-11-28".into(),
            min_mib: "1.5".into(),
            max_mib: "2".into(),
            folder: "camera roll".into(),
            extension: ".mp4".into(),
            needs_transcript: true,
            ..Search::default()
        };
        let filter = search.filter().unwrap();
        let date = filename_date(&media.relative);
        assert!(filter.matches(&media, date, false, false));
        assert!(!filter.matches(&media, date, true, false));
        assert!(!filter.matches(&media, None, false, false));
        media.bytes = None;
        assert!(!filter.matches(&media, date, false, false));
    }

    #[test]
    fn decimal_and_binary_size_suffixes() {
        let search = Search {
            min_mib: "1 GB".into(),
            max_mib: "1GiB".into(),
            ..Search::default()
        };
        let filter = search.filter().unwrap();
        assert_eq!(filter.min, Some(1_000_000_000));
        assert_eq!(filter.max, Some(1_073_741_824));
        assert!(Search {
            min_mib: "2 GB".into(),
            max_mib: "1GiB".into(),
            ..Search::default()
        }
        .filter()
        .is_err());
    }

    #[test]
    fn size_range_includes_both_boundaries_and_excludes_unknown() {
        let filter = Search {
            min_mib: "1 GB".into(),
            max_mib: "1 GiB".into(),
            ..Search::default()
        }
        .filter()
        .unwrap();
        let mut media = Media {
            kind: crate::webdav::MediaKind::Video,
            relative: "clip.mp4".into(),
            bytes: None,
            url: String::new(),
            etag: String::new(),
            modified: String::new(),
            key: String::new(),
            revision: String::new(),
            reliable: false,
        };
        for (bytes, expected) in [
            (None, false),
            (Some(999_999_999), false),
            (Some(1_000_000_000), true),
            (Some(1_073_741_824), true),
            (Some(1_073_741_825), false),
        ] {
            media.bytes = bytes;
            assert_eq!(filter.matches(&media, None, false, false), expected);
        }
    }
    #[test]
    fn totals_known_source_bytes_without_treating_missing_sizes_as_zero_files() {
        let mut first = Media {
            kind: crate::webdav::MediaKind::Video,
            relative: "a.mp4".into(),
            bytes: Some(u64::MAX),
            url: String::new(),
            etag: String::new(),
            modified: String::new(),
            key: String::new(),
            revision: String::new(),
            reliable: false,
        };
        let mut second = first.clone();
        second.bytes = Some(1);
        let mut missing = first.clone();
        missing.bytes = None;
        let (bytes, unknown) = known_source_bytes([&first, &second, &missing]);
        assert_eq!(bytes, u128::from(u64::MAX) + 1);
        assert_eq!(unknown, 1);

        first.bytes = None;
        let (bytes, unknown) = known_source_bytes([&first]);
        assert_eq!(bytes, 0);
        assert_eq!(unknown, 1);
    }

    #[test]
    fn formats_decimal_storage_units_from_exact_bytes() {
        assert_eq!(decimal_units(1_234_567, 1_000_000), "1.235");
        assert_eq!(decimal_units(1_000_000_000, 1_000_000_000), "1.000");
        assert_eq!(source_size(999_999_999), "1000.000 MB");
        assert_eq!(source_size(1_000_000_000), "1.000 GB");
    }
}
