//! One record per track from every source, each value from the first source that
//! has it: the release database, then the streaming catalogue; except genre and
//! style, whose sources and order the user picks. The catalogue's label is read
//! from the album's copyright line, so it only fills in when the database has none.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

use super::fields::{Attr, Provider, Record};
use super::labels::clean_label;
use super::spotify::TrackDetails;

/// What the streaming catalogue said about one track, for filling the library.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpotifyInfo {
    pub album: String,
    /// "YYYY-MM-DD", "YYYY-MM" or "YYYY".
    pub release_date: String,
    /// From the album's copyright line: less sure than the database's label.
    pub label: String,
    /// The artists' genres: empty in practice.
    pub genres: Vec<String>,
}

impl SpotifyInfo {
    /// What a search found, kept only when the match is sure.
    pub fn from_details(details: &TrackDetails) -> Option<Self> {
        details.sure.then(|| Self {
            album: details.album.clone(),
            release_date: details.release_date.clone(),
            label: clean_label(&details.label),
            genres: details.genres.clone(),
        })
    }

    /// It gives something to fill the library with (a label or a date), so a track
    /// the database only half-matched can skip the review.
    pub fn settles(&self) -> bool {
        !self.label.is_empty() || !self.release_date.is_empty()
    }

    fn year(&self) -> Option<i64> {
        let head: String = self.release_date.chars().take(4).collect();
        head.trim().parse().ok()
    }
}

/// The sources tried for genre and style, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GenreOrder {
    #[default]
    DiscogsThenSpotify,
    SpotifyThenDiscogs,
    DiscogsOnly,
    SpotifyOnly,
}

impl GenreOrder {
    pub const ALL: [Self; 4] = [
        Self::DiscogsThenSpotify,
        Self::SpotifyThenDiscogs,
        Self::DiscogsOnly,
        Self::SpotifyOnly,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::DiscogsThenSpotify => "discogs,spotify",
            Self::SpotifyThenDiscogs => "spotify,discogs",
            Self::DiscogsOnly => "discogs",
            Self::SpotifyOnly => "spotify",
        }
    }

    /// A stored name back; an unknown one is the default.
    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|o| o.key() == key)
            .unwrap_or_default()
    }

    pub fn providers(self) -> &'static [Provider] {
        match self {
            Self::DiscogsThenSpotify => &[Provider::Discogs, Provider::Spotify],
            Self::SpotifyThenDiscogs => &[Provider::Spotify, Provider::Discogs],
            Self::DiscogsOnly => &[Provider::Discogs],
            Self::SpotifyOnly => &[Provider::Spotify],
        }
    }
}

/// One track's values, each from the first source that has it; `None` when neither
/// source knows the track.
pub fn merge(
    discogs: Option<&Record>,
    spotify: Option<&SpotifyInfo>,
    order: GenreOrder,
) -> Option<Record> {
    if discogs.is_none() && spotify.is_none() {
        return None;
    }
    let base = discogs.cloned().unwrap_or_default();
    let mut origin = Vec::new();
    let (mut genres, mut styles) = (Vec::new(), Vec::new());
    for provider in order.providers() {
        match (provider, discogs, spotify) {
            (Provider::Discogs, Some(d), _) if !d.genres.is_empty() || !d.styles.is_empty() => {
                (genres, styles) = (d.genres.clone(), d.styles.clone());
                break;
            }
            (Provider::Spotify, _, Some(s)) if !s.genres.is_empty() => {
                genres.clone_from(&s.genres);
                origin.push((Attr::Genres, Provider::Spotify));
                origin.push((Attr::Styles, Provider::Spotify));
                break;
            }
            _ => {}
        }
    }
    let mut label = base.label.clone();
    if let Some(s) = spotify.filter(|s| label.is_empty() && !s.label.is_empty()) {
        label.clone_from(&s.label);
        origin.push((Attr::Label, Provider::Spotify));
    }
    let (mut released, mut year, mut original_year) =
        (base.released.clone(), base.year, base.original_year);
    let dated = !released.is_empty()
        || year.is_some_and(|y| y != 0)
        || original_year.is_some_and(|y| y != 0);
    if let Some(s) = spotify.filter(|s| !dated && !s.release_date.is_empty()) {
        (released, year, original_year) = (s.release_date.clone(), s.year(), None);
        origin.push((Attr::Year, Provider::Spotify));
    }
    Some(Record {
        genres,
        styles,
        label,
        released,
        year,
        original_year,
        origin,
        ..base
    })
}

/// [`merge`] for every track either source knows.
pub fn merged<K: Eq + Hash + Clone, S1: BuildHasher, S2: BuildHasher>(
    discogs: &HashMap<K, Record, S1>,
    spotify: &HashMap<K, SpotifyInfo, S2>,
    order: GenreOrder,
) -> HashMap<K, Record> {
    discogs
        .keys()
        .chain(spotify.keys())
        .filter_map(|k| merge(discogs.get(k), spotify.get(k), order).map(|r| (k.clone(), r)))
        .collect()
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
