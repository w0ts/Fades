//! One record per track from every source, each value from the first source that
//! has it: the release database, then the add-on's catalogue
//! ([`super::catalogue`]); except genre and style, whose sources and order the
//! user picks. The catalogue's label is less sure than the database's, so it only
//! fills in when the database has none.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

use super::catalogue::TrackDetails;
use super::fields::{Attr, Provider, Record};
use super::labels::clean_label;

/// What the catalogue said about one track, for filling the library.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CatalogueInfo {
    pub album: String,
    /// "YYYY-MM-DD", "YYYY-MM" or "YYYY".
    pub release_date: String,
    /// Less sure than the database's label.
    pub label: String,
    /// The artists' genres: empty in practice.
    pub genres: Vec<String>,
}

impl CatalogueInfo {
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
    DiscogsThenCatalogue,
    CatalogueThenDiscogs,
    DiscogsOnly,
    CatalogueOnly,
}

impl GenreOrder {
    pub const ALL: [Self; 4] = [
        Self::DiscogsThenCatalogue,
        Self::CatalogueThenDiscogs,
        Self::DiscogsOnly,
        Self::CatalogueOnly,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::DiscogsThenCatalogue => "discogs,catalogue",
            Self::CatalogueThenDiscogs => "catalogue,discogs",
            Self::DiscogsOnly => "discogs",
            Self::CatalogueOnly => "catalogue",
        }
    }

    /// The names settings of earlier versions kept, read as today's.
    fn earlier(key: &str) -> Option<Self> {
        Some(match key {
            "discogs,spotify" => Self::DiscogsThenCatalogue,
            "spotify,discogs" => Self::CatalogueThenDiscogs,
            "spotify" => Self::CatalogueOnly,
            _ => return None,
        })
    }

    /// A stored name back; an unknown one is the default.
    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|o| o.key() == key)
            .or_else(|| Self::earlier(key))
            .unwrap_or_default()
    }

    pub fn providers(self) -> &'static [Provider] {
        match self {
            Self::DiscogsThenCatalogue => &[Provider::Discogs, Provider::Catalogue],
            Self::CatalogueThenDiscogs => &[Provider::Catalogue, Provider::Discogs],
            Self::DiscogsOnly => &[Provider::Discogs],
            Self::CatalogueOnly => &[Provider::Catalogue],
        }
    }
}

/// One track's values, each from the first source that has it; `None` when neither
/// source knows the track.
pub fn merge(
    discogs: Option<&Record>,
    catalogue: Option<&CatalogueInfo>,
    order: GenreOrder,
) -> Option<Record> {
    if discogs.is_none() && catalogue.is_none() {
        return None;
    }
    let base = discogs.cloned().unwrap_or_default();
    let mut origin = Vec::new();
    let (mut genres, mut styles) = (Vec::new(), Vec::new());
    for provider in order.providers() {
        match (provider, discogs, catalogue) {
            (Provider::Discogs, Some(d), _) if !d.genres.is_empty() || !d.styles.is_empty() => {
                (genres, styles) = (d.genres.clone(), d.styles.clone());
                break;
            }
            (Provider::Catalogue, _, Some(s)) if !s.genres.is_empty() => {
                genres.clone_from(&s.genres);
                origin.push((Attr::Genres, Provider::Catalogue));
                origin.push((Attr::Styles, Provider::Catalogue));
                break;
            }
            _ => {}
        }
    }
    let mut label = base.label.clone();
    if let Some(s) = catalogue.filter(|s| label.is_empty() && !s.label.is_empty()) {
        label.clone_from(&s.label);
        origin.push((Attr::Label, Provider::Catalogue));
    }
    let (mut released, mut year, mut original_year) =
        (base.released.clone(), base.year, base.original_year);
    let dated = !released.is_empty()
        || year.is_some_and(|y| y != 0)
        || original_year.is_some_and(|y| y != 0);
    if let Some(s) = catalogue.filter(|s| !dated && !s.release_date.is_empty()) {
        (released, year, original_year) = (s.release_date.clone(), s.year(), None);
        origin.push((Attr::Year, Provider::Catalogue));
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
    catalogue: &HashMap<K, CatalogueInfo, S2>,
    order: GenreOrder,
) -> HashMap<K, Record> {
    discogs
        .keys()
        .chain(catalogue.keys())
        .filter_map(|k| merge(discogs.get(k), catalogue.get(k), order).map(|r| (k.clone(), r)))
        .collect()
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
