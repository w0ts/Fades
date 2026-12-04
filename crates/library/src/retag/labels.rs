//! Record labels: what identifies one, and the label in a copyright line.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::json;
use super::pattern;
use super::text::casefold;

/// A web address or a shop's name stuffed into a tag.
static URLISH: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?i)https?://|www\.|\.(?:com|net|org|ru|info|io|fm|biz)\b|\bwww\b|\bhttps?\b")
});
/// A trailing word that names the company, not the imprint.
static LABEL_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)\s+(?:records?|recordings?|rec\.?|music|musik|ltd\.?|inc\.?|limited|label|digital|productions?|audio)$",
    )
});
static TRAILING_PAREN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*[\(\[][^)\]]*[\)\]]\s*$"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+\(\d+\)$"));
/// Not an imprint: distributors, aggregators, pressing and mastering houses.
static NOT_A_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)^(?:not on label|self[- ]released|white label|unknown|none|n/?a|various|believe|label ?worx|distrokid|tunecore|cd ?baby|awal|the orchard|fuga|symphonic|ingrooves|amuse|routenote|spinnup|zebralution|finetunes|rebeat|feiyr|iip-dds|dig ?dis|soundrop|revelator|kontor new media|triple vision(?: music group)?|kompakt distribution|word and sound|\d+ records dk|.*\bmastering\b.*|.*\bpressing\b.*|.*\bschallplattenfabrik\b.*|.*\bpressworks?\b.*)$",
    )
});

/// A label reduced to what identifies it, or "" when it is not a label. "Name
/// Records" and "Name" are one label; a URL, a distributor or a pressing plant is none.
pub fn canonical_label(label: &str) -> String {
    let text = label.trim();
    if text.is_empty() || URLISH.is_match(text) {
        return String::new();
    }
    let text = NUMBER.replace_all(text, "");
    let mut text = TRAILING_PAREN.replace_all(&text, "").trim().to_owned();
    if NOT_A_LABEL.is_match(&text) {
        return String::new();
    }
    for _ in 0..2 {
        text = LABEL_SUFFIX.replace_all(&text, "").trim().to_owned();
    }
    casefold(&text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

static MARKS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(?:\s|℗|©|\([PpCc]\))*(?:\d{4}\b)?[\s,]*"));
static RIGHTS_FIRST: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^all\s+rights\s+reserved\s*(?:to|by|for)?\s*"));
static ALL_RIGHTS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?is)[\s.,;·\-]*\ball\s+rights\b.*$"));
static LICENSE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(?:under|exclusive|licen[cs]e|distributed)\b"));
static TRAILING_YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\s,]+(?:19|20)\d{2}$"));
/// A catalogue number that landed in the copyright line: three digits at least, so
/// a short label name like "ISH11" is kept.
static CATNO: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Z]{3,}\d{3,}$"));
/// Names a label-services company generates for a self-distributing artist.
static AUTO_LABEL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^\d{5,}(?:\s+Records?(?:\s+DK)?)?$"));

fn trim_separators(text: &str) -> &str {
    text.trim_matches(|c: char| " ,;-–".contains(c))
}

/// A label from a copyright line, or "" when it names none: the year, the ℗/©
/// marks, "All rights reserved" and anything from "under exclusive licence to" on
/// are taken off; a distributor, a generated name or a catalogue number is refused.
pub fn clean_label(text: &str) -> String {
    let text = MARKS.replace(text, "");
    let text = RIGHTS_FIRST.replace(text.trim(), "");
    let text = ALL_RIGHTS.replace_all(&text, "");
    let first = LICENSE.splitn(&text, 2).next().unwrap_or_default();
    let text = TRAILING_YEAR.replace_all(trim_separators(first), "");
    let text = trim_separators(&text);
    if text.is_empty() || CATNO.is_match(text) || AUTO_LABEL.is_match(text) {
        return String::new();
    }
    if canonical_label(text).is_empty() {
        String::new()
    } else {
        text.to_owned()
    }
}

/// The label from an album's copyright lines, the ℗ line first.
pub fn label_of(copyrights: &[Value]) -> String {
    let (phono, rest): (Vec<&Value>, Vec<&Value>) = copyrights
        .iter()
        .partition(|c| c.get("type").and_then(Value::as_str) == Some("P"));
    phono
        .into_iter()
        .chain(rest)
        .map(|c| clean_label(&json::text(c, "text")))
        .find(|label| !label.is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn labels_from_copyright_lines() {
        let cases = [
            ("℗ 2017 Ninja Tune", "Ninja Tune"),
            ("(P) 2023 Mutual Rytm", "Mutual Rytm"),
            ("2021 Isaiah. All Rights Reserved", "Isaiah"),
            (
                "℗ 2020 Arcade Fire Music Under Exclusive License to Sony Music Entertainment",
                "Arcade Fire Music",
            ),
            (
                "© 2019 Soma Quality Recordings, distributed by Believe",
                "Soma Quality Recordings",
            ),
            ("℗ 2022 Believe", ""),
            ("℗ 2022 FUGA", ""),
            ("℗ 2018 2429111 Records DK", ""),
            ("℗ 2023 AKIVV011", ""),
            ("ISH11", "ISH11"),
            ("UFO Inc.", "UFO Inc."),
            ("Smile Sessions - all rights reserved", "Smile Sessions"),
            ("℗ Night Service, All Rights Reserved", "Night Service"),
            ("All rights reserved to Format Records", "Format Records"),
            ("©Vibrant Collective 2023", "Vibrant Collective"),
            (
                "Frenzy Recordings 2024. All rights of the producer reserved. Unauthorised copying prohibited.",
                "Frenzy Recordings",
            ),
            ("", ""),
        ];
        for (text, want) in cases {
            assert_eq!(clean_label(text), want, "{text}");
        }
    }

    #[test]
    fn the_p_line_first_and_a_distributor_skipped() {
        let lines = [
            json!({"type": "C", "text": "© 2020 Some Imprint"}),
            json!({"type": "P", "text": "℗ 2020 Believe"}),
        ];
        assert_eq!(label_of(&lines), "Some Imprint");
    }

    #[test]
    fn one_label_however_written() {
        assert_eq!(canonical_label("Planet Rhythm Records"), "planet rhythm");
        assert_eq!(canonical_label("Planet Rhythm (2)"), "planet rhythm");
        assert_eq!(canonical_label("www.shop.com"), "");
        assert_eq!(canonical_label("Northern Mastering"), "");
    }
}
