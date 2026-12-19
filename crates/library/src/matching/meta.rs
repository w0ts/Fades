//! The tag facts matching reads, each taken from the best source there is:
//! the online release match first, the file's tags after.

use std::sync::LazyLock;

use regex::Regex;

use crate::TrackRow;
use crate::retag::fields::Record;
use crate::retag::labels::canonical_label;

/// Genre tags that mean nobody filled it in.
const EMPTY_GENRES: [&str; 13] = [
    "other",
    "others",
    "unknown",
    "misc",
    "miscellaneous",
    "various",
    "genre",
    "none",
    "n a",
    "na",
    "default",
    "undefined",
    "unclassifiable",
];

static WEBBY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)https?://|www\.|\.(?:com|net|org|ru|info|io|fm|biz)\b|\bwww\b|\bhttps?\b")
        .expect("valid pattern")
});

static TAG_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(\d{4})/(\d{1,2})/(\d{1,2})").expect("valid pattern"));

/// The genre tag, or "" when it is a web address or says nothing.
pub fn clean_genre(genre: &str) -> &str {
    let text = genre.trim();
    if text.is_empty() || WEBBY.is_match(text) {
        return "";
    }
    let folded: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect();
    if EMPTY_GENRES.contains(&folded.join(" ").as_str()) {
        ""
    } else {
        text
    }
}

/// The genre matching reads: the release match's genres and styles, else
/// the cleaned tag.
pub fn genre(track: &TrackRow, matched: Option<&Record>) -> String {
    let mut names: Vec<&str> = Vec::new();
    if let Some(r) = matched {
        for n in r.genres.iter().chain(&r.styles) {
            if !n.is_empty() && !names.contains(&n.as_str()) {
                names.push(n);
            }
        }
    }
    if names.is_empty() {
        clean_genre(&track.genre).to_owned()
    } else {
        names.join(", ")
    }
}

/// The label matching reads: the tag's, else the release match's.
pub fn label(track: &TrackRow, matched: Option<&Record>) -> String {
    let own = canonical_label(&track.label);
    if own.is_empty() {
        matched.map_or_else(String::new, |r| canonical_label(&r.label))
    } else {
        own
    }
}

fn year_in(n: i64) -> Option<i64> {
    (1000..=9999).contains(&n).then_some(n)
}

/// When the record came out: the release match's original year, else its
/// year, else the streaming service's release date, else the tag's.
pub fn year(track: &TrackRow, matched: Option<&Record>, streamed: Option<&str>) -> Option<i64> {
    if let Some(r) = matched
        && let Some(y) = r
            .original_year
            .and_then(year_in)
            .or(r.year.and_then(year_in))
    {
        return Some(y);
    }
    if let Some(y) = streamed
        .and_then(|d| d.get(..4))
        .and_then(|y| y.parse().ok())
        .and_then(year_in)
    {
        return Some(y);
    }
    let c = TAG_DATE.captures(&track.release_date)?;
    c[1].parse().ok().and_then(year_in)
}

/// Days since 0001-01-01 (that day being 1) of a calendar date.
pub fn day_number(year: i64, month: u32, day: u32) -> Option<i64> {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let lengths = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    if day == 0 || day > lengths[month as usize - 1] {
        return None;
    }
    let y = year - 1;
    let before_year = y * 365 + y / 4 - y / 100 + y / 400;
    let before_month: u32 = lengths[..month as usize - 1].iter().sum();
    Some(before_year + i64::from(before_month) + i64::from(day))
}

/// Today, as a day number.
pub fn today() -> i64 {
    let now = crate::clock::LocalTime::now();
    day_number(i64::from(now.year), now.month, now.day).unwrap_or_default()
}

/// The day the track entered the collection, as a day number.
pub fn import_day(track: &TrackRow) -> Option<i64> {
    let c = TAG_DATE.captures(&track.import_date)?;
    day_number(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)
}

/// The rating in stars, 0..5.
pub fn stars(track: &TrackRow) -> f64 {
    (f64::from(track.rating) / 51.0).round().min(5.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> TrackRow {
        TrackRow::default()
    }

    #[test]
    fn junk_genres_count_as_none() {
        assert_eq!(clean_genre(" Techno "), "Techno");
        assert_eq!(clean_genre("www.shop.com"), "");
        assert_eq!(clean_genre("N/A"), "");
        assert_eq!(clean_genre("Other"), "");
    }

    #[test]
    fn the_release_match_comes_first() {
        let mut t = row();
        t.genre = "Electronic".into();
        t.label = "Planet Rhythm Records".into();
        t.release_date = "2006/5/15".into();
        t.import_date = "2000/1/1".into();
        t.rating = 204;
        let r = Record {
            genres: vec!["Electronic".into()],
            styles: vec!["Techno".into(), "Electronic".into()],
            label: "Other Label".into(),
            year: Some(2001),
            original_year: Some(1999),
            ..Record::default()
        };
        assert_eq!(genre(&t, Some(&r)), "Electronic, Techno");
        assert_eq!(genre(&t, None), "Electronic");
        assert_eq!(label(&t, Some(&r)), "planet rhythm");
        assert_eq!(year(&t, Some(&r), Some("2010-01-01")), Some(1999));
        assert_eq!(year(&t, None, Some("2010-01-01")), Some(2010));
        assert_eq!(year(&t, None, None), Some(2006));
        assert_eq!(import_day(&t), Some(730_120));
        assert_eq!(stars(&t), 4.0);
        assert_eq!(day_number(2035, 1, 1), Some(742_904));
        assert_eq!(day_number(2001, 2, 29), None);
    }
}
