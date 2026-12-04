//! The streaming catalogue's track search: the right track among its versions, and
//! what the catalogue knows about it (album, release date, label, ISRC).
//!
//! A file's credit is often wrong (a mix's compiler instead of the artist), so the
//! likely artists are tried one by one with the bare song title, then free text;
//! the first sure match ends the search.

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::credits::{SAME_TITLE, key, remix_of, share, song_title, split_credit};
use super::labels::{clean_label, label_of};
use super::{json, partition, pattern, seq, unique};

/// How far a match's length may be from the file's.
pub const LENGTH_TOLERANCE_S: f64 = 4.0;
/// Requests one search may make before settling for what it found.
pub const MAX_QUERIES: usize = 8;
/// A wait asked for beyond this is a used-up quota, not a blip: stop asking.
pub const QUOTA_STOP_S: f64 = 300.0;

/// Why a request gave no answer.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SpotifyError {
    #[error("stopped")]
    Stopped,
    /// `status` 0 for a network failure; `retry_after_s` from a 429's header.
    #[error("{message}")]
    Failed {
        status: u16,
        message: String,
        retry_after_s: f64,
    },
}

impl SpotifyError {
    /// The quota is used up (a 429 asking for a long wait): stop asking this run.
    pub fn quota_used_up(&self) -> bool {
        matches!(self, Self::Failed { status: 429, retry_after_s, .. } if *retry_after_s > QUOTA_STOP_S)
    }
}

/// The catalogue, behind its requests (each answer as the service sends it).
pub trait SpotifyCatalog {
    /// A track search (`q` in the catalogue's query syntax), up to 5 results.
    fn search(&mut self, q: &str) -> Result<Value, SpotifyError>;
    fn track(&mut self, id: &str) -> Result<Value, SpotifyError>;
    fn album(&mut self, id: &str) -> Result<Value, SpotifyError>;
}

static REMIXER: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)[(\[\-]\s*([^()\[\]\-]+?)\s+(?:remix|rework|edit|dub|mix)\b"));
const NOT_A_REMIXER: [&str; 4] = ["original", "extended", "radio", "club"];

/// Names to search under, as written, likeliest first: the credit's artists, an
/// artist named in front of the title, the remixer, the file name's artists.
pub fn who(artist: &str, title: &str, path: &str) -> Vec<String> {
    let mut names = split_credit(artist);
    if let Some((head, _)) = partition(title, " - ") {
        names.push(head.trim().to_owned());
    }
    if let Some(found) = REMIXER.captures(title) {
        let remixer = found[1].trim();
        if !NOT_A_REMIXER.contains(&remixer.to_lowercase().as_str()) {
            names.push(remixer.to_owned());
        }
    }
    if !path.is_empty() {
        let stem = Path::new(path)
            .file_stem()
            .map_or_default(|s| s.to_string_lossy().into_owned());
        let head = stem.split(" - ").next().unwrap_or_default();
        names.extend(split_credit(head));
    }
    let mut seen = HashSet::new();
    names
        .into_iter()
        .filter(|n| {
            let k = key(n);
            !k.is_empty() && seen.insert(k)
        })
        .collect()
}

/// The bare song title, both ways "A - B" can be read: "Artist - Song" or
/// "Song - Version".
pub fn cores<S: BuildHasher>(title: &str, artist: &str, known: &HashSet<String, S>) -> Vec<String> {
    let mut found = vec![song_title(title, artist, known)];
    if let Some((head, rest)) = partition(title, " - ") {
        found.push(song_title(rest, head, known));
    }
    unique(found)
}

/// The searches to try, in order, at most [`MAX_QUERIES`].
pub fn queries<S: BuildHasher>(
    artist: &str,
    title: &str,
    path: &str,
    known: &HashSet<String, S>,
) -> Vec<String> {
    let who = who(artist, title, path);
    let cores = cores(title, artist, known);
    let mut out: Vec<String> = who
        .iter()
        .flat_map(|w| {
            cores
                .iter()
                .map(move |c| format!("track:\"{c}\" artist:\"{w}\""))
        })
        .collect();
    for w in who.iter().take(2) {
        out.extend(cores.iter().take(1).map(|c| format!("{w} {c}")));
    }
    if out.is_empty() {
        out.push(format!("track:\"{title}\""));
    }
    let mut out = unique(out);
    out.truncate(MAX_QUERIES);
    out
}

/// A track found by the search.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub uri: String,
    /// All its artists, "A, B".
    pub artist: String,
    pub title: String,
    pub duration_s: f64,
    /// Length, song, remix and an artist agree.
    pub sure: bool,
}

/// One search result judged: the match, and whether it is close enough to mention
/// (the same song by them, another length or remix).
fn judge<S: BuildHasher>(
    item: &Value,
    who: &[String],
    cores: &[String],
    title: &str,
    seconds: f64,
    known: &HashSet<String, S>,
) -> (Match, bool) {
    let names = json::list(item, "artists")
        .iter()
        .map(|a| json::text(a, "name"))
        .collect::<Vec<_>>()
        .join(", ");
    let name = json::text(item, "name");
    let length = json::float(item, "duration_ms").unwrap_or(0.0) / 1000.0;
    let theirs = song_title(&name, &names, known);
    let same_song = cores
        .iter()
        .any(|c| *c == theirs || seq::ratio(c, &theirs) >= SAME_TITLE);
    let by_them = who.is_empty() || who.iter().any(|w| share(w, &names, known));
    let sure = (length - seconds).abs() <= LENGTH_TOLERANCE_S
        && same_song
        && remix_of(&name) == remix_of(title)
        && by_them;
    let found = Match {
        uri: json::text(item, "uri"),
        artist: names,
        title: name,
        duration_s: length,
        sure,
    };
    (found, same_song && by_them)
}

/// The best track for a file, `sure` when its length, song, remix and an artist
/// fit; `None` when nothing is even the same song.
pub fn search_track<S: BuildHasher>(
    catalog: &mut impl SpotifyCatalog,
    artist: &str,
    title: &str,
    seconds: f64,
    path: &str,
    known: &HashSet<String, S>,
) -> Result<Option<Match>, SpotifyError> {
    let who = who(artist, title, path);
    let cores = cores(title, artist, known);
    let mut best = None;
    for query in queries(artist, title, path, known) {
        let found = catalog.search(&query)?;
        let items = json::list(json::object(&found, "tracks"), "items");
        for item in items {
            let (found, close) = judge(item, &who, &cores, title, seconds, known);
            if found.sure {
                return Ok(Some(found));
            }
            if close && best.is_none() {
                best = Some(found);
            }
        }
    }
    Ok(best)
}

/// What the catalogue says about one track.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TrackDetails {
    pub spotify_id: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    /// "2026-09-25", "2026-09" or "2026".
    pub release_date: String,
    pub track_number: Option<i64>,
    pub duration_s: f64,
    /// The album's label.
    pub label: String,
    pub isrc: String,
    /// The artists' genres (often empty).
    pub genres: Vec<String>,
    pub sure: bool,
    /// The album's largest image.
    pub cover_url: String,
}

/// Find a track and say what the catalogue knows about it; `None` when nothing is
/// found. 1-8 searches, then the track and its album.
pub fn lookup_track<S: BuildHasher>(
    catalog: &mut impl SpotifyCatalog,
    artist: &str,
    title: &str,
    seconds: f64,
    known: &HashSet<String, S>,
) -> Result<Option<TrackDetails>, SpotifyError> {
    let Some(found) = search_track(catalog, artist, title, seconds, "", known)? else {
        return Ok(None);
    };
    let id = found.uri.rsplit(':').next().unwrap_or_default().to_owned();
    let track = catalog.track(&id)?;
    let album = json::object(&track, "album");
    let album_id = json::text(album, "id");
    let full = if album_id.is_empty() {
        Value::Null
    } else {
        catalog.album(&album_id)?
    };
    let label = match clean_label(&json::text(&full, "label")) {
        l if l.is_empty() => label_of(json::list(&full, "copyrights")),
        l => l,
    };
    let images = match json::list(&full, "images") {
        [] => json::list(album, "images"),
        some => some,
    };
    Ok(Some(TrackDetails {
        spotify_id: id,
        artist: found.artist,
        title: found.title,
        album: json::text(album, "name"),
        release_date: json::text(album, "release_date"),
        track_number: json::int(&track, "track_number"),
        duration_s: found.duration_s,
        label,
        isrc: json::text(json::object(&track, "external_ids"), "isrc"),
        genres: json::strings(&full, "genres"),
        sure: found.sure,
        cover_url: images
            .first()
            .map_or_else(String::new, |i| json::text(i, "url")),
    }))
}

#[cfg(test)]
#[path = "spotify_tests.rs"]
mod tests;
