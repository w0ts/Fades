//! Look one track up in the release database: search, confirm on a tracklist,
//! decide.
//!
//! One request when the search by artist and title is conclusive (every strong
//! result is the same record). Otherwise the best-ranked release is fetched to find
//! the track on it, and the runner-up when that one is not convincing. Asked for
//! exact dates, the release is always fetched.

use std::collections::HashSet;

use serde_json::Value;

use super::discogs::{Candidate, Found, Search, candidate, from_release, from_search};
use super::json;
use super::regions::{Region, release_preference};
use super::release::{
    PLAUSIBLE_ARTIST, Query, ReleaseMatch, rank_candidates, result_artist_score, score_release,
    score_track_at,
};
use super::text::{norm_artist, norm_title, search_title, similarity};

/// Releases fetched per track at most; the second only when the first fails.
pub const MAX_RELEASES: usize = 2;
/// Candidates kept for the review list.
pub const KEEP_CANDIDATES: usize = 6;
/// A search result's artist must score this for the search alone to decide.
pub const QUICK_ARTIST: f64 = 0.9;

/// Why a request gave no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogError {
    /// The user stopped the run while a request waited its turn.
    #[error("stopped")]
    Stopped,
    /// Refused or failed; `status` is the HTTP status, 0 for a network failure.
    #[error("{message}")]
    Failed { status: u16, message: String },
}

impl CatalogError {
    /// A 4xx other than a refused token or the rate limit: asking again next run
    /// would fail the same way.
    pub fn permanent(&self) -> bool {
        matches!(self, Self::Failed { status, .. }
            if (400..500).contains(status) && *status != 401 && *status != 429)
    }
}

/// The release database, behind its requests.
pub trait Catalog {
    /// The first page of a release search.
    fn search(&mut self, search: &Search) -> Result<Vec<Value>, CatalogError>;
    /// One release, with its tracklist.
    fn release(&mut self, id: i64) -> Result<Value, CatalogError>;
}

/// What a lookup decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Matched,
    /// Doubtful: the user picks among the candidates.
    Review,
    /// Not in the database (or a request it will never accept).
    NotFound,
    /// The network or the service failed: worth trying again.
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    pub status: Status,
    pub confidence: Option<f64>,
    pub found: Option<Found>,
    pub candidates: Vec<Candidate>,
    pub error: String,
}

impl Lookup {
    fn bare(status: Status, error: String) -> Self {
        Self {
            status,
            confidence: None,
            found: None,
            candidates: Vec::new(),
            error,
        }
    }
}

/// The user stopped the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("stopped")]
pub struct Stopped;

/// Some result is by this artist (judged on the artist alone).
fn has_strong(query: &Query, results: &[Value]) -> bool {
    results
        .iter()
        .any(|r| result_artist_score(query, r) >= QUICK_ARTIST)
}

#[derive(PartialEq, Eq, Hash)]
enum RecordKey {
    Master(String),
    Release(String),
}

/// The search result to keep without fetching its release, or `None`.
///
/// The search was for this artist and this title, so the database already matched
/// the track. When every strong result is the same record (one master, however many
/// pressings), the release-level values are the same whichever pressing it is;
/// fetching would add only the exact date and the track's position. Of its pressings
/// the preferred one is kept.
pub fn conclusive<'a>(
    query: &Query,
    ranked: &[(f64, &'a Value)],
    region: Region,
) -> Option<&'a Value> {
    let strong: Vec<&Value> = ranked
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| result_artist_score(query, r) >= QUICK_ARTIST)
        .collect();
    let records: HashSet<RecordKey> = strong
        .iter()
        .map(|r| match r.get("master_id") {
            Some(m) if json::given(Some(m)) => RecordKey::Master(json::as_text(m)),
            _ => RecordKey::Release(json::text(r, "id")),
        })
        .collect();
    if records.len() != 1 {
        return None;
    }
    strong
        .into_iter()
        .min_by_key(|r| release_preference(r, region))
}

/// A stored candidate's plausibility from what was kept of it: its artist, or (a
/// compilation) its title being the track's album.
pub fn plausible(query: &Query, c: &Candidate) -> bool {
    if result_artist_score(query, &serde_json::json!({ "title": c.title })) >= PLAUSIBLE_ARTIST {
        return true;
    }
    let (artist, release_title) = c.title.split_once(" - ").unwrap_or((&c.title, ""));
    if norm_artist(artist) != "various" {
        return false; // a single named like the track is not the record
    }
    let album = norm_title(&query.album);
    !album.is_empty() && similarity(&album, &norm_title(release_title)) >= 0.8
}

fn top(ranked: &[(f64, &Value)]) -> Vec<Candidate> {
    ranked
        .iter()
        .take(KEEP_CANDIDATES)
        .map(|(s, r)| candidate(*s, r))
        .collect()
}

/// Look `query` up and say what was found. Refusals and network failures come back
/// as a [`Status::Error`] or [`Status::NotFound`] lookup; only a stop is an `Err`.
pub fn lookup(
    catalog: &mut impl Catalog,
    query: &Query,
    exact: bool,
    region: Region,
) -> Result<Lookup, Stopped> {
    match search_and_score(catalog, query, exact, region) {
        Ok(lookup) => Ok(lookup),
        Err(CatalogError::Stopped) => Err(Stopped),
        Err(err) if err.permanent() => Ok(Lookup::bare(Status::NotFound, err.to_string())),
        Err(err) => Ok(Lookup::bare(Status::Error, err.to_string())),
    }
}

fn search_and_score(
    catalog: &mut impl Catalog,
    query: &Query,
    exact: bool,
    region: Region,
) -> Result<Lookup, CatalogError> {
    let track = search_title(&query.title);
    let mut results = catalog.search(&Search::by_artist(&query.artist, &track))?;
    if !results.is_empty() && !exact {
        let ranked = rank_candidates(query, &results, region);
        if let Some(quick) = conclusive(query, &ranked, region) {
            return Ok(Lookup {
                status: Status::Matched,
                confidence: Some(result_artist_score(query, quick)),
                found: Some(from_search(quick, &results)),
                candidates: top(&ranked),
                error: String::new(),
            });
        }
    }
    if !query.album.is_empty() && !has_strong(query, &results) {
        // The artist search matches the release's artist, so a track that is only
        // on a compilation is never found by it; the album finds the compilation,
        // and its tracklist names the track's own artist.
        let on_album = catalog.search(&Search::on_album(&query.album, &track))?;
        let album_ids: Vec<Option<&Value>> = on_album.iter().map(|r| r.get("id")).collect();
        let rest = results
            .iter()
            .filter(|r| !album_ids.contains(&r.get("id")))
            .cloned();
        results = on_album.iter().cloned().chain(rest).collect();
    }
    if results.is_empty() {
        results = catalog.search(&Search::free_text(&format!("{} {track}", query.artist)))?;
    }
    if results.is_empty() {
        return Ok(Lookup::bare(Status::NotFound, String::new()));
    }
    let ranked = rank_candidates(query, &results, region);
    let mut best: Option<(ReleaseMatch, Value)> = None;
    let mut has_track: HashSet<i64> = HashSet::new();
    for (_, result) in ranked.iter().take(MAX_RELEASES) {
        let Some(id) = json::int(result, "id").filter(|id| *id != 0) else {
            continue;
        };
        let release = catalog.release(id)?;
        let found = score_release(query, &release);
        if !found.position.is_empty() {
            has_track.insert(id);
        }
        let accepted = found.accepted();
        if best
            .as_ref()
            .is_none_or(|(b, _)| found.confidence > b.confidence)
        {
            best = Some((found, release));
        }
        if accepted {
            break;
        }
    }
    if let Some((found, release)) = best.as_ref().filter(|(m, _)| m.accepted()) {
        let mut record = from_release(release, &results, Some(found));
        record.details.verified = true;
        return Ok(Lookup {
            status: Status::Matched,
            confidence: Some(found.confidence),
            found: Some(record),
            candidates: top(&ranked),
            error: String::new(),
        });
    }
    // Review only what could be the record: by a resembling artist, or found to
    // carry a track of this title. The rest matched a word, not the record.
    let candidates: Vec<Candidate> = ranked
        .iter()
        .filter(|(_, r)| {
            result_artist_score(query, r) >= PLAUSIBLE_ARTIST
                || json::int(r, "id").is_some_and(|id| has_track.contains(&id))
        })
        .take(KEEP_CANDIDATES)
        .map(|(s, r)| candidate(*s, r))
        .filter(|c| plausible(query, c))
        .collect();
    if candidates.is_empty() {
        return Ok(Lookup::bare(Status::NotFound, String::new()));
    }
    Ok(Lookup {
        status: Status::Review,
        confidence: best.map(|(m, _)| m.confidence),
        found: None,
        candidates,
        error: String::new(),
    })
}

/// The user picked `chosen` from the review list: fetch it and keep it. The original
/// year then comes from this release alone; marked as picked, so a later "look up
/// again" leaves the user's choice alone.
/// `position`: the track the user picked on the release; none, the best match.
pub fn accept(
    catalog: &mut impl Catalog,
    query: &Query,
    chosen: &Candidate,
    position: Option<&str>,
) -> Result<Lookup, CatalogError> {
    let release = catalog.release(chosen.release_id)?;
    let found = match position {
        Some(at) => score_track_at(query, &release, at),
        None => score_release(query, &release),
    };
    let mut record = from_release(&release, &[], Some(&found));
    record.details.picked = true;
    Ok(Lookup {
        status: Status::Matched,
        confidence: Some(found.confidence),
        found: Some(record),
        candidates: vec![chosen.clone()],
        error: String::new(),
    })
}

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod tests;
