//! Derived subtitle formatting; raw words, timestamps and annotations remain available.
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PunctuationStyle {
    #[default]
    Original,
    Minimal,
    None,
}

fn text(input: &str, style: PunctuationStyle) -> String {
    if style == PunctuationStyle::Original {
        return input.into();
    }
    let mut output = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut annotation = false;
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '[' {
            annotation = true;
        }
        let before = i.checked_sub(1).and_then(|p| chars.get(p)).copied();
        let after = chars.get(i + 1).copied();
        let decimal = ch == '.'
            && before.is_some_and(|p| p.is_ascii_digit())
            && after.is_some_and(|p| p.is_ascii_digit());
        // Periods within abbreviations such as U.S. are significant.
        let abbreviation = ch == '.'
            && (after.is_some_and(|p| p.is_alphabetic()) || (i >= 2 && chars[i - 2] == '.'));
        let sentence = matches!(
            ch,
            '.' | ',' | '!' | '?' | ';' | ':' | '。' | '、' | '！' | '？' | '；' | '：' | '…'
        );
        let redundant = before == Some(ch) && sentence;
        if annotation
            || decimal
            || abbreviation
            || !sentence
            || (style == PunctuationStyle::Minimal && !redundant)
        {
            output.push(ch);
        }
        if ch == ']' {
            annotation = false;
        }
    }
    output
}
pub fn format(
    txt: &str,
    srt: &str,
    duration: f64,
    style: PunctuationStyle,
) -> Result<(String, String)> {
    crate::subtitles::validate(txt, srt, duration)?;
    if style == PunctuationStyle::Original {
        return Ok((txt.into(), srt.into()));
    }
    let mut result_txt = String::new();
    let mut result_srt = String::new();
    for block in srt
        .replace("\r\n", "\n")
        .trim()
        .split("\n\n")
        .filter(|s| !s.trim().is_empty())
    {
        let mut lines = block.lines();
        let number = lines.next().unwrap_or_default();
        let time = lines.next().unwrap_or_default();
        let raw = lines.collect::<Vec<_>>().join("\n");
        let formatted = text(&raw, style);
        let formatted = if formatted.trim().is_empty() {
            raw
        } else {
            formatted
        };
        result_txt.push_str(&formatted);
        result_txt.push('\n');
        result_srt.push_str(&format!("{number}\n{time}\n{formatted}\n\n"));
    }
    crate::subtitles::validate(&result_txt, &result_srt, duration)?;
    Ok((result_txt, result_srt))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_words_decimal_annotations_and_timestamp() {
        let t = "I can't, U.S. 3.14!! [music]。";
        let s = format!("1\n00:00:00,000 --> 00:00:02,000\n{t}\n");
        let (txt, srt) = format(t, &s, 2., PunctuationStyle::None).unwrap();
        assert_eq!(txt, "I can't U.S. 3.14 [music]\n");
        assert!(srt.contains("00:00:00,000 --> 00:00:02,000"));
    }
}
