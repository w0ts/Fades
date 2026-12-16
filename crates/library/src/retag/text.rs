//! Titles and artist names folded for comparing: case, accents, punctuation, mix
//! descriptors that name no different recording, featured artists, and the
//! database's own artist decorations ("Name (2)", "Name*").

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

use super::{partition, pattern, seq, unique};

/// "(Original Mix)", "[Extended Mix]", "(Remastered 2009)": the same recording.
/// A remix keeps its name: "(Name Remix)" is another track.
static GENERIC_MIX: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)[\(\[]\s*(original|extended|club|album|radio|single)?\s*(mix|version|edit|remaster(ed)?(\s+\d{4})?)\s*[\)\]]",
    )
});
static FEAT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\s+(feat\.?|ft\.?|featuring)\s+.*$"));
/// "(2014)" after a title: a year some libraries add and the database mostly not.
static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\(\[]\s*(?:19|20)\d{2}\s*[\)\]]"));
/// Between the names in one artist field: "A/B", "A, B", "A & B", "A vs B".
static ARTIST_SPLIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i),|&|/|;| vs\.? | and | x "));
/// The database's disambiguation number: "Name (2)".
pub(crate) static DB_NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+\(\d+\)$"));

/// Letters Unicode does not decompose into a base letter and a mark.
const LETTERS: [(char, &str); 16] = [
    ('ø', "o"),
    ('Ø', "O"),
    ('æ', "ae"),
    ('Æ', "AE"),
    ('œ', "oe"),
    ('Œ', "OE"),
    ('ß', "ss"),
    ('đ', "d"),
    ('Đ', "D"),
    ('ł', "l"),
    ('Ł', "L"),
    ('þ', "th"),
    ('Þ', "TH"),
    ('ð', "d"),
    ('Ð', "D"),
    ('ı', "i"),
];

/// Lower case for comparing: also "ß" as "ss" and a final sigma as a sigma.
pub(crate) fn casefold(text: &str) -> String {
    text.to_lowercase().replace('ß', "ss").replace('ς', "σ")
}

/// A letter, digit or underscore.
pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Accents, case and punctuation off; "&" read as "and"; single spaces.
pub fn fold(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        match LETTERS.iter().find(|(letter, _)| *letter == c) {
            Some((_, with)) => plain.push_str(with),
            None => plain.push(c),
        }
    }
    let bare: String = plain
        .nfkd()
        .filter(|c| canonical_combining_class(*c) == 0)
        .collect();
    let lower = casefold(&bare).replace('&', " and ");
    let spaced: String = lower
        .chars()
        .map(|c| {
            if is_word(c) || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    words(&spaced)
}

/// The words of `text`, single-spaced.
pub(crate) fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A title without generic mix descriptors, a bracketed year or featured artists.
pub fn norm_title(title: &str) -> String {
    let no_mix = GENERIC_MIX.replace_all(title, " ");
    let no_year = YEAR.replace_all(&no_mix, " ");
    fold(&FEAT.replace_all(&no_year, ""))
}

/// Words that name another recording of a title: an instrumental, a remix...
const VERSION_WORDS: &[&str] = &[
    "instrumental",
    "inst",
    "acapella",
    "acappella",
    "cappella",
    "dub",
    "remix",
    "rmx",
    "mix",
    "edit",
    "version",
    "vip",
    "rework",
    "bootleg",
    "reprise",
    "live",
    "demo",
    "karaoke",
];

/// Whether `theirs` names a version (an instrumental, a remix...) that `ours`
/// does not: "Try Again (Instrumental)" for "Try Again" is another recording.
pub fn adds_version(ours: &str, theirs: &str) -> bool {
    let ours = norm_title(ours);
    let ours: HashSet<&str> = ours.split_whitespace().collect();
    norm_title(theirs)
        .split_whitespace()
        .any(|w| VERSION_WORDS.contains(&w) && !ours.contains(w))
}

/// The title as typed, minus "(Original Mix)" and the like, which tracklists never
/// carry: what to search for.
pub fn search_title(title: &str) -> String {
    words(&GENERIC_MIX.replace_all(title, " "))
}

/// An artist without the database's number and alias star, nor a leading "The".
pub fn norm_artist(artist: &str) -> String {
    let starless = artist.replace('*', "");
    let unnumbered = DB_NUMBER.replace_all(starless.trim(), "");
    let folded = fold(&FEAT.replace_all(&unnumbered, ""));
    folded
        .strip_prefix("the ")
        .map_or_else(|| folded.clone(), str::to_owned)
}

/// 0-1: the better of character similarity and shared-word overlap. Word
/// overlap forgives order ("Mills Jeff" / "Jeff Mills"), characters forgive spelling.
pub fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let chars = seq::ratio(a, b);
    let wa: HashSet<&str> = a.split_whitespace().collect();
    let wb: HashSet<&str> = b.split_whitespace().collect();
    let shared = wa.intersection(&wb).count() as f64;
    let words = shared / wa.union(&wb).count() as f64;
    chars.max(words)
}

/// 0-1 for two track titles as typed. One containing the other word for word is a
/// strong match (0.9). A title of punctuation alone is compared as typed.
pub fn title_similarity(ours: &str, theirs: &str) -> f64 {
    let (a, b) = (norm_title(ours), norm_title(theirs));
    if a.is_empty() || b.is_empty() {
        let raw_a: String = ours.split_whitespace().collect();
        let raw_b: String = theirs.split_whitespace().collect();
        let same = !raw_a.is_empty() && casefold(&raw_a) == casefold(&raw_b);
        return if same { 1.0 } else { 0.0 };
    }
    if a == b {
        return 1.0;
    }
    let (short, long) = if b.chars().count() < a.chars().count() {
        (&b, &a)
    } else {
        (&a, &b)
    };
    let strong = short.split_whitespace().count() >= 2 || short.chars().count() >= 6;
    if strong && format!(" {long} ").contains(&format!(" {short} ")) {
        return 0.9;
    }
    similarity(&a, &b)
}

/// The whole artist field and each name in it: "A/B" is "a b", "a" and "b".
fn names(artist: &str) -> Vec<String> {
    let whole = std::iter::once(norm_artist(artist));
    let parts = ARTIST_SPLIT
        .split(artist)
        .filter(|p| !p.trim().is_empty())
        .map(norm_artist);
    unique(whole.chain(parts))
}

/// 0-1: several artists on either side match on any one of them.
pub fn artist_score(ours: &str, theirs: &str) -> f64 {
    let (ours, theirs) = (names(ours), names(theirs));
    ours.iter()
        .flat_map(|a| theirs.iter().map(move |b| similarity(a, b)))
        .fold(0.0, f64::max)
}

/// "Artist - Release" as the release search titles its results: the artist, or ""
/// without a separator.
pub(crate) fn listed_artist(listed: &str) -> &str {
    partition(listed, " - ").map_or("", |(artist, _)| artist)
}

/// The release part of "Artist - Release", or the whole text without a separator.
pub(crate) fn listed_title(listed: &str) -> &str {
    partition(listed, " - ").map_or(listed, |(_, title)| title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_mix_tags_and_featured_artists_are_ignored() {
        assert_eq!(norm_title("Come Again (Original Mix)"), "come again");
        assert_eq!(norm_title("Dust [Extended Mix]"), "dust");
        assert_eq!(norm_title("Song feat. Someone"), "song");
        assert_eq!(search_title("Come Again (Original Mix)"), "Come Again");
    }

    #[test]
    fn a_remix_keeps_its_name() {
        assert_eq!(
            norm_title("Diode (Oscar Mulero Remix)"),
            "diode oscar mulero remix"
        );
    }

    #[test]
    fn database_numbers_and_stars_are_ignored() {
        assert_eq!(norm_artist("Swayzak (2)"), "swayzak");
        assert_eq!(norm_artist("Nørbak*"), "norbak");
        assert_eq!(norm_artist("The Black Dog"), "black dog");
    }

    #[test]
    fn letters_without_a_decomposition_are_folded_too() {
        assert_eq!(norm_artist("Øyvind Æsir"), "oyvind aesir");
        assert_eq!(norm_title("Straße"), "strasse");
        assert_eq!(norm_artist("ANNĒ"), "anne");
    }

    #[test]
    fn a_bracketed_year_is_ignored() {
        assert_eq!(norm_title("Die Autos (2014)"), norm_title("Die Autos"));
        assert_eq!(norm_title("Song 2014"), "song 2014");
    }

    #[test]
    fn one_title_inside_the_other_is_a_strong_match() {
        let long = "Songs from Liquid Days: No. 1, Changing Opinion";
        assert_eq!(title_similarity(long, "Changing Opinion"), 0.9);
        assert!(title_similarity("Days", "Changing Days") < 0.9);
        assert_eq!(title_similarity("Opinion", "Changing Opinion"), 0.9);
    }

    #[test]
    fn a_title_of_punctuation_is_compared_as_typed() {
        assert_eq!(title_similarity("////\\\\\\\\", "////\\\\\\\\"), 1.0);
        assert_eq!(title_similarity("////", "\\\\\\\\"), 0.0);
    }

    #[test]
    fn one_of_several_artists_is_enough() {
        assert_eq!(artist_score("Oscar Mulero", "Kastil, Oscar Mulero"), 1.0);
        assert_eq!(artist_score("Datassette/Datashat", "Datashat"), 1.0);
        assert_eq!(artist_score("Mills Jeff", "Jeff Mills"), 1.0);
    }
}
