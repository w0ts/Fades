//! Whether the collection already has a guest's song: a guest's track that
//! the collection holds too shows once in the Collection list, the
//! collection's copy.

use std::collections::HashMap;

use fades_library::retag::credits::normalise;

/// Two lengths this close (seconds) are one recording.
pub const SAME_LENGTH_S: f64 = 2.0;

/// A song as compared: its artist and title, normalised; `None` when both
/// are empty (nothing to compare).
fn song_key(artist: &str, title: &str) -> Option<(String, String)> {
    let key = (normalise(artist), normalise(title));
    (!key.0.is_empty() || !key.1.is_empty()).then_some(key)
}

/// Whether two lengths are one recording's: within [`SAME_LENGTH_S`], or
/// either unknown.
pub fn same_length(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= SAME_LENGTH_S,
        _ => true,
    }
}

/// The songs a list holds, to ask whether it has another one.
#[derive(Debug, Default)]
pub struct Songs {
    lengths: HashMap<(String, String), Vec<Option<f64>>>,
}

impl Songs {
    /// The songs of `tracks`: artist, title and length.
    pub fn new<'a>(tracks: impl IntoIterator<Item = (&'a str, &'a str, Option<f64>)>) -> Self {
        let mut lengths: HashMap<(String, String), Vec<Option<f64>>> = HashMap::new();
        for (artist, title, length) in tracks {
            if let Some(key) = song_key(artist, title) {
                lengths.entry(key).or_default().push(length);
            }
        }
        Self { lengths }
    }

    /// Whether the list has the song `artist` – `title` of `length`: the
    /// same artist and title once normalised (case, accents and signs
    /// aside), and a length within [`SAME_LENGTH_S`] when both are known.
    pub fn has(&self, artist: &str, title: &str, length: Option<f64>) -> bool {
        song_key(artist, title)
            .and_then(|key| self.lengths.get(&key))
            .is_some_and(|known| known.iter().any(|&l| same_length(l, length)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Songs, same_length};

    fn library() -> Songs {
        Songs::new([
            ("Daft Punk", "One More Time", Some(320.0)),
            ("Björk", "Army of Me", None),
            ("", "", Some(100.0)),
        ])
    }

    #[test]
    fn the_same_artist_and_title_match_whatever_their_case_and_accents() {
        let songs = library();
        assert!(songs.has("daft punk", "ONE MORE TIME", Some(321.5)));
        assert!(songs.has("Bjork", "Army Of Me!", Some(200.0)));
        assert!(!songs.has("Daft Punk", "Around the World", Some(320.0)));
        assert!(!songs.has("Other", "One More Time", Some(320.0)));
    }

    #[test]
    fn lengths_further_apart_than_two_seconds_are_other_recordings() {
        let songs = library();
        assert!(songs.has("Daft Punk", "One More Time", Some(318.0)));
        assert!(!songs.has("Daft Punk", "One More Time", Some(317.5)));
        assert!(!songs.has("Daft Punk", "One More Time", Some(600.0)));
        assert!(songs.has("Daft Punk", "One More Time", None), "unknown");
    }

    #[test]
    fn a_track_without_artist_or_title_matches_nothing() {
        assert!(!library().has("", "", Some(100.0)));
    }

    #[test]
    fn an_unknown_length_matches_any() {
        assert!(same_length(None, Some(1.0)));
        assert!(same_length(Some(1.0), None));
        assert!(same_length(Some(1.0), Some(3.0)));
        assert!(!same_length(Some(1.0), Some(3.1)));
    }
}
