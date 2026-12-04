//! Who a track is by, and what song it is, read the same way whatever wrote it:
//! for matching and searching only.
//!
//! A credit is a set of names, each reduced to a key (case, accents, punctuation,
//! the database's "(4)" and "*", a leading "The", "DJ" or "MC"). Unambiguous
//! separators always split ("/", ";", ",", " x ", " feat. ", " vs ", " with ").
//! "&" and " and " are ambiguous ("A & B" may be one act) and split only when both
//! halves are artists of their own elsewhere (`known`). "(feat. X)" in a title adds X.

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::{partition, pattern, seq, unique};

static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)\s*(?:/|;|\x00|,|\bfeat\.?\s|\bft\.?\s|\bfeaturing\s|\s+x\s+|\bvs\.?\s|\bwith\s)\s*",
    )
});
static AMBIGUOUS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\s+(?:&|and)\s+"));
static FEAT_IN_TITLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)[(\[]\s*(?:feat\.?|ft\.?|featuring)\s+([^)\]]+)[)\]]"));
static NAME_TAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*\([^()]*\)\s*$|\*$"));
static NAME_HEAD: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:the|dj|mc)\s+"));
static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^a-z0-9]+"));

/// Names this close are one name with a typo.
pub const SAME_NAME: f64 = 0.9;
/// Song titles this close are one song with a typo.
pub const SAME_TITLE: f64 = 0.85;

/// ASCII words only: accents off, other letters dropped, lower case, single spaces.
pub fn normalise(text: &str) -> String {
    let ascii: String = text.nfkd().filter(char::is_ascii).collect();
    NOT_WORD
        .replace_all(&ascii.to_ascii_lowercase(), " ")
        .trim()
        .to_owned()
}

/// One artist name as compared.
pub fn key(name: &str) -> String {
    let name = NAME_TAIL.replace_all(name.trim(), "");
    NAME_HEAD.replace(&normalise(&name), "").into_owned()
}

/// The artist keys in `credit` (and featured in `title`), in order. `loose` (for
/// matching): an "&" name kept whole is also tried in halves.
pub fn names<S: BuildHasher>(
    credit: &str,
    title: &str,
    known: &HashSet<String, S>,
    loose: bool,
) -> Vec<String> {
    let mut out = Vec::new();
    for part in SPLIT.split(credit) {
        let keys: Vec<String> = AMBIGUOUS.split(part).map(key).collect();
        if keys.len() > 1 && keys.iter().all(|k| known.contains(k)) {
            out.extend(keys);
        } else {
            out.push(key(part));
            if loose && keys.len() > 1 {
                out.extend(keys);
            }
        }
    }
    for featured in FEAT_IN_TITLE.captures_iter(title) {
        out.extend(SPLIT.split(&featured[1]).map(key));
    }
    unique(out)
}

/// A credit's names as written, split on the unambiguous separators only (for
/// search queries; [`names`] is for comparing).
pub fn split_credit(credit: &str) -> Vec<String> {
    SPLIT
        .split(credit)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Names known to stand alone: the key of every single-artist credit in the
/// library (a part with an ambiguous "&" or "and" is not one).
pub fn known_artists<'a>(credits: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    let mut found = HashSet::new();
    for credit in credits {
        for part in SPLIT.split(credit) {
            if !part.is_empty() && !AMBIGUOUS.is_match(part) {
                found.insert(key(part));
            }
        }
    }
    found.remove("");
    found
}

/// Two keys for one artist: equal, or a typo apart in a long name.
pub fn same_name(a: &str, b: &str) -> bool {
    a == b || (a.chars().count().min(b.chars().count()) >= 6 && seq::ratio(a, b) >= SAME_NAME)
}

/// At least one artist in common between two credits.
pub fn share<S: BuildHasher>(credit_a: &str, credit_b: &str, known: &HashSet<String, S>) -> bool {
    let a = names(credit_a, "", known, true);
    let b = names(credit_b, "", known, true);
    a.iter().any(|x| b.iter().any(|y| same_name(x, y)))
}

/// A version in brackets (closed by either kind), a " - ..." suffix, a bare
/// " featuring ...".
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?i)\s*[(\[][^)\]]*[)\]]?|\s+-\s.*$|\s+(?:feat\.?|ft\.?|featuring)\s.*$")
});
/// A version named after the title without brackets ("The Dance Extended Mix").
static BARE_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\s+(extended|original|radio|club|dub|instrumental|vip)(\s+(mix|edit|version))?$")
});
/// A version that is another recording: "(Name Remix)", "- Name Rework".
static REMIX: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?i)([^()\[\]\-]*?)\b(remix|rework|refix|re-edit|edit|dub|vip|bootleg|flip|cover)\b")
});
/// Extended, original and radio versions are the same recording.
const SAME_RECORDING: [&str; 5] = ["radio", "extended", "original", "club", "album"];

/// The title without its version and without the artist the file put in front of
/// it: "Artist - Song (feat. X) [Y Remix]" is "song".
pub fn song_title<S: BuildHasher>(title: &str, artist: &str, known: &HashSet<String, S>) -> String {
    let title = match partition(title, " - ") {
        Some((head, rest)) if names(artist, "", known, false).contains(&key(head)) => rest,
        _ => title,
    };
    let bare = normalise(&VERSION.replace_all(title, ""));
    BARE_VERSION.replace(&bare, "").into_owned()
}

/// Who remixed it, and how ("name remix"); "" for the original, an extended or
/// radio edit included.
pub fn remix_of(title: &str) -> String {
    let title = title.replace('_', " ");
    for found in REMIX.captures_iter(&title) {
        let who = normalise(&found[1]);
        if who
            .split_whitespace()
            .last()
            .is_some_and(|w| SAME_RECORDING.contains(&w))
        {
            continue;
        }
        return format!("{who} {}", found[2].to_lowercase())
            .trim()
            .to_owned();
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn separators_and_decorations() {
        assert_eq!(
            names("Modis/Populous", "", &none(), false),
            ["modis", "populous"]
        );
        assert_eq!(
            names("Modis, Populous", "", &none(), false),
            ["modis", "populous"]
        );
        assert_eq!(key("Mala (4)"), "mala");
        assert_eq!(key("Âme*"), "ame");
        assert_eq!(key("DJ Rolando"), "rolando");
        assert_eq!(key("Carvalho(BR)"), "carvalho");
    }

    #[test]
    fn known_artists_are_the_single_credits() {
        let known = known_artists(["Aphex Twin, The Orb", "Simon & Garfunkel", ""]);
        let mut keys: Vec<&str> = known.iter().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["aphex twin", "orb"]);
    }

    #[test]
    fn an_ampersand_splits_only_between_known_artists() {
        let known: HashSet<String> = ["jks".into(), "lacchesi".into()].into();
        assert_eq!(
            names("JKS & Lacchesi", "", &known, false),
            ["jks", "lacchesi"]
        );
        assert_eq!(
            names("JKS & Lacchesi", "", &none(), false),
            ["jks lacchesi"]
        );
        assert!(share(
            "Ragie Ban & Carvalho",
            "Ragie Ban, Carvalho(BR)",
            &none()
        ));
        assert!(share("Lacchesi", "Lacchessi", &none()));
        assert!(!share("Mira", "Mila", &none()));
    }

    #[test]
    fn a_song_without_its_version() {
        let title = "Matroda - True G (feat. BRUX) [Basstrick Remix)";
        assert_eq!(song_title(title, "Matroda", &none()), "true g");
        assert_eq!(
            song_title("The Dance Extended Mix", "", &none()),
            "the dance"
        );
        assert_eq!(remix_of("Track (Extended Mix)"), "");
        assert_eq!(remix_of("Song_Name (Toobris Remix)"), "toobris remix");
        assert_eq!(remix_of("Track - JKS Rework"), "jks rework");
    }
}
