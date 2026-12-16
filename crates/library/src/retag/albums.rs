//! The files of an album folder looked up as one release.
//!
//! A folder is an album when at least [`MIN_FILES`] of the run's files are in
//! it and at least two thirds of them carry the same album tag. Its release is
//! searched once (album title and artist), the best [`ALBUM_RELEASES`] are
//! fetched, and each file is matched to its own row of each tracklist (one file
//! per row). A release that holds at least two thirds of the folder's files
//! settles them; the files it does not hold are looked up one by one, with that
//! release offered first in the review.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::discogs::{Candidate, Search, candidate, from_release};
use super::lookup::{Catalog, CatalogError, KEEP_CANDIDATES, Lookup, Status};
use super::regions::Region;
use super::release::{Query, ReleaseMatch, close_tracks, rank_candidates};
use super::text::{fold, norm_artist};

/// Files of the run in one folder for it to count as an album.
pub const MIN_FILES: usize = 3;
/// Releases fetched per album folder at most.
pub const ALBUM_RELEASES: usize = 3;

/// An album folder: its files, the album they share and its artist ("" when
/// the files have no one artist in common, as a compilation).
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumFolder {
    pub album: String,
    pub artist: String,
    pub tracks: Vec<(i64, Query)>,
}

/// At least two thirds of `all`.
fn most(count: usize, all: usize) -> bool {
    count * 3 >= all * 2
}

/// The value most of `values` share (case and accents aside), as first
/// written; none when fewer than `enough(count)` share it.
fn shared<'a>(
    values: impl Iterator<Item = &'a str>,
    enough: impl Fn(usize) -> bool,
) -> Option<String> {
    let mut counts: HashMap<String, (usize, &str)> = HashMap::new();
    for value in values.filter(|v| !v.trim().is_empty()) {
        counts.entry(fold(value)).or_insert((0, value)).0 += 1;
    }
    counts
        .into_values()
        .max_by_key(|(n, _)| *n)
        .filter(|(n, _)| enough(*n))
        .map(|(_, first)| first.trim().to_owned())
}

/// The run's files split into album folders and the files looked up alone,
/// both in the order given.
pub fn album_folders(todo: Vec<(i64, Query)>) -> (Vec<AlbumFolder>, Vec<(i64, Query)>) {
    let mut by_folder: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (_, q)) in todo.iter().enumerate() {
        if !q.folder.is_empty() {
            by_folder.entry(q.folder.clone()).or_default().push(i);
        }
    }
    let mut album_of: HashMap<usize, (usize, String, String)> = HashMap::new();
    for files in by_folder.values() {
        if files.len() < MIN_FILES {
            continue;
        }
        let queries = || files.iter().map(|&i| &todo[i].1);
        let Some(album) = shared(queries().map(|q| q.album.as_str()), |n| {
            most(n, files.len())
        }) else {
            continue;
        };
        let artist = shared(queries().map(|q| q.artist.as_str()), |n| {
            2 * n >= files.len()
        })
        .filter(|a| !various(a))
        .unwrap_or_default();
        album_of.insert(files[0], (files[0], album, artist));
        for &i in &files[1..] {
            album_of.insert(i, (files[0], String::new(), String::new()));
        }
    }
    let mut albums: Vec<AlbumFolder> = Vec::new();
    let mut place: HashMap<usize, usize> = HashMap::new();
    let mut alone = Vec::new();
    for (i, item) in todo.into_iter().enumerate() {
        match album_of.remove(&i) {
            None => alone.push(item),
            Some((first, album, artist)) if first == i => {
                place.insert(first, albums.len());
                albums.push(AlbumFolder {
                    album,
                    artist,
                    tracks: vec![item],
                });
            }
            Some((first, ..)) => albums[place[&first]].tracks.push(item),
        }
    }
    (albums, alone)
}

/// Each file of `tracks` on its own row of `release`, the surest pairs first:
/// a row names no version the file does not before one that does, then the
/// higher confidence. Only accepted matches count.
pub fn assign(release: &Value, tracks: &[(i64, Query)]) -> Vec<(i64, ReleaseMatch)> {
    let mut pairs: Vec<(bool, ReleaseMatch, i64)> = tracks
        .iter()
        .flat_map(|(id, q)| {
            close_tracks(q, release)
                .into_iter()
                .filter(|(_, m)| m.accepted())
                .map(move |(plain, m)| (plain, m, *id))
        })
        .collect();
    pairs.sort_by(|(pa, ma, _), (pb, mb, _)| {
        pb.cmp(pa).then(mb.confidence.total_cmp(&ma.confidence))
    });
    let (mut rows, mut files) = (HashSet::new(), HashSet::new());
    let mut kept = Vec::new();
    for (_, m, id) in pairs {
        if !files.contains(&id) && rows.insert(m.position.clone()) {
            files.insert(id);
            kept.push((id, m));
        }
    }
    kept
}

/// What an album folder's lookup decided: the files its release settled, the
/// files left to look up alone, and the release to offer them first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AlbumLookup {
    pub matched: Vec<(i64, Lookup)>,
    pub left: Vec<(i64, Query)>,
    pub release: Option<Candidate>,
}

/// A release fetched for an album folder: the files it holds, the release
/// and how it is offered.
type Held = (Vec<(i64, ReleaseMatch)>, Value, Candidate);

/// Look `folder` up as one release; see the module.
pub fn look_up_album(
    catalog: &mut impl Catalog,
    folder: AlbumFolder,
    region: Region,
) -> Result<AlbumLookup, CatalogError> {
    let mut results = catalog.search(&Search::album(&folder.artist, &folder.album))?;
    if results.is_empty() && !folder.artist.is_empty() {
        // A compilation is not filed under the album's main artist.
        results = catalog.search(&Search::album("", &folder.album))?;
    }
    let by = Query::new(&folder.artist, "").with_album(&folder.album);
    let ranked = rank_candidates(&by, &results, region);
    let mut best: Option<Held> = None;
    for (score, result) in ranked.iter().take(ALBUM_RELEASES) {
        let Some(id) = super::json::int(result, "id").filter(|id| *id != 0) else {
            continue;
        };
        let release = catalog.release(id)?;
        let held = assign(&release, &folder.tracks);
        if best.as_ref().is_none_or(|(b, ..)| held.len() > b.len()) {
            best = Some((held, release, candidate(*score, result)));
        }
    }
    let Some((held, release, chosen)) =
        best.filter(|(held, ..)| !held.is_empty() && most(held.len(), folder.tracks.len()))
    else {
        return Ok(AlbumLookup {
            left: folder.tracks,
            ..AlbumLookup::default()
        });
    };
    let settled: HashSet<i64> = held.iter().map(|(id, _)| *id).collect();
    let matched = held
        .into_iter()
        .map(|(id, m)| {
            let mut found = from_release(&release, &results, Some(&m));
            found.details.verified = true;
            let lookup = Lookup {
                status: Status::Matched,
                confidence: Some(m.confidence),
                found: Some(found),
                candidates: vec![chosen.clone()],
                error: String::new(),
            };
            (id, lookup)
        })
        .collect();
    let left = folder
        .tracks
        .into_iter()
        .filter(|(id, _)| !settled.contains(id))
        .collect();
    Ok(AlbumLookup {
        matched,
        left,
        release: Some(chosen),
    })
}

/// A file of an album folder its release did not hold, looked up alone: the
/// album's release comes first among what the review offers.
pub fn with_album_first(lookup: Lookup, album: &Candidate) -> Lookup {
    match lookup.status {
        Status::Review | Status::NotFound => {
            let rest = lookup
                .candidates
                .into_iter()
                .filter(|c| c.release_id != album.release_id);
            let candidates = std::iter::once(album.clone())
                .chain(rest)
                .take(KEEP_CANDIDATES)
                .collect();
            Lookup {
                status: Status::Review,
                candidates,
                ..lookup
            }
        }
        Status::Matched | Status::Error => lookup,
    }
}

/// Whether `artist` names a compilation's "Various".
fn various(artist: &str) -> bool {
    norm_artist(artist) == "various"
}

#[cfg(test)]
#[path = "albums_tests.rs"]
mod tests;
