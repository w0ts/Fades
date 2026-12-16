//! Lookups kept in the library, so a run that stops loses nothing and the next one
//! carries on where it ended.
//!
//! One row per looked-up track in `retag_lookups`:
//!
//! - `matched`: a release was accepted, automatically or picked by the user;
//! - `review`: candidates were found, none sure enough: the user decides;
//! - `none`: the database has nothing for the artist and title;
//! - `skipped`: the user said none of the candidates is the track;
//! - `catalogue`: doubtful in the database, but the add-on's catalogue is sure of
//!   the track;
//! - `error`: the lookup failed (network, refused token): retried next run.
//!
//! And what the catalogue said ([`super::catalogue`]), in `retag_catalogue`: the last search's
//! track (sure or a guess) and how the search went (`ok`, `no_match`, `no_label`,
//! `unsure`, `rejected`). Values are JSON read field by field: a row an older or
//! newer version wrote still reads.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{OptionalExtension, params};

use super::catalogue::TrackDetails;
use super::discogs::{Candidate, Found};
use super::fields::Record;
use super::lookup::{Lookup, Status};
use super::release::Query;
use super::sources::CatalogueInfo;
use crate::{Library, Result, TrackRow};

pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS retag_lookups (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    confidence REAL,
    release_id INTEGER,
    record TEXT,
    candidates TEXT,
    error TEXT,
    looked_up_at REAL
);
CREATE INDEX IF NOT EXISTS retag_lookups_status ON retag_lookups(status);
CREATE TABLE IF NOT EXISTS retag_catalogue (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    details TEXT,
    tried_at REAL
);
";

/// The table and the answer's name earlier versions kept for the catalogue's
/// side: the table is renamed once ([`rename_earlier_table`]), the name read as
/// [`Answer::Catalogue`].
const EARLIER_TABLE: &str = "retag_spotify";
const EARLIER_CATALOGUE: &str = "spotify";

/// Gives the catalogue's table of an earlier version today's name, before
/// [`SCHEMA`] runs.
pub(crate) fn rename_earlier_table(conn: &rusqlite::Connection) -> Result<()> {
    let exists = |name: &str| -> rusqlite::Result<bool> {
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
    };
    if exists(EARLIER_TABLE)? && !exists("retag_catalogue")? {
        conn.execute_batch(&format!(
            "ALTER TABLE {EARLIER_TABLE} RENAME TO retag_catalogue"
        ))?;
    }
    Ok(())
}

/// Seconds since 1970, for the rows' times.
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// A track's answer from the release database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Answer {
    Matched,
    Review,
    NotFound,
    Skipped,
    /// The add-on's catalogue settled a doubtful track.
    Catalogue,
    Error,
}

impl Answer {
    pub const ALL: [Self; 6] = [
        Self::Matched,
        Self::Review,
        Self::NotFound,
        Self::Skipped,
        Self::Catalogue,
        Self::Error,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::Review => "review",
            Self::NotFound => "none",
            Self::Skipped => "skipped",
            Self::Catalogue => "catalogue",
            Self::Error => "error",
        }
    }

    /// An unknown name reads as an error: retried, never lost. The name
    /// earlier versions kept for [`Self::Catalogue`] reads as it.
    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|a| a.key() == key)
            .or_else(|| (key == EARLIER_CATALOGUE).then_some(Self::Catalogue))
            .unwrap_or(Self::Error)
    }

    /// A run leaves the track alone: there is already an answer. Errors are
    /// retried; a review is not (the user decides).
    pub fn settled(self) -> bool {
        self != Self::Error
    }

    fn of(status: Status) -> Self {
        match status {
            Status::Matched => Self::Matched,
            Status::Review => Self::Review,
            Status::NotFound => Self::NotFound,
            Status::Error => Self::Error,
        }
    }
}

/// One stored lookup.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub track_id: i64,
    pub answer: Answer,
    pub confidence: Option<f64>,
    pub found: Option<Found>,
    pub candidates: Vec<Candidate>,
    pub error: String,
    pub looked_up_at: f64,
}

impl Stored {
    pub fn from_lookup(track_id: i64, lookup: &Lookup, at: f64) -> Self {
        Self {
            track_id,
            answer: Answer::of(lookup.status),
            confidence: lookup.confidence,
            found: lookup.found.clone(),
            candidates: lookup.candidates.clone(),
            error: lookup.error.clone(),
            looked_up_at: at,
        }
    }

    /// The user picked this release from the review list.
    pub fn picked(&self) -> bool {
        self.answer == Answer::Matched && self.found.as_ref().is_some_and(|f| f.details.picked)
    }

    #[must_use]
    pub fn with_answer(self, answer: Answer) -> Self {
        Self { answer, ..self }
    }
}

/// How the catalogue's search went for a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tried {
    /// Sure, with a label.
    Ok,
    NoMatch,
    /// Sure, without a label.
    NoLabel,
    /// Found, but not sure it is the same recording: a guess for the review.
    Unsure,
    /// The user said the guess is wrong.
    Rejected,
}

impl Tried {
    const ALL: [Self; 5] = [
        Self::Ok,
        Self::NoMatch,
        Self::NoLabel,
        Self::Unsure,
        Self::Rejected,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::NoMatch => "no_match",
            Self::NoLabel => "no_label",
            Self::Unsure => "unsure",
            Self::Rejected => "rejected",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|t| t.key() == key)
            .unwrap_or(Self::NoMatch)
    }

    /// What a search that found `details` means.
    pub fn of(details: &TrackDetails) -> Self {
        match (details.sure, details.label.is_empty()) {
            (true, false) => Self::Ok,
            (true, true) => Self::NoLabel,
            (false, _) => Self::Unsure,
        }
    }
}

/// What the catalogue said about one track.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogueRow {
    pub track_id: i64,
    pub tried: Tried,
    /// The last search's track, sure or a guess.
    pub details: Option<TrackDetails>,
    pub tried_at: f64,
}

impl CatalogueRow {
    /// What may fill the library: a sure match only.
    pub fn info(&self) -> Option<CatalogueInfo> {
        self.details.as_ref().and_then(CatalogueInfo::from_details)
    }

    /// A guess waiting for the user's word.
    pub fn guess(&self) -> Option<&TrackDetails> {
        (self.tried == Tried::Unsure)
            .then_some(self.details.as_ref())
            .flatten()
            .filter(|d| !d.sure)
    }
}

/// Whether the search should look for a track: not when its row already holds the
/// album, the release date and the label (nothing left to find), and not when the
/// search already tried it, unless `again`, which retries the misses but never asks
/// about a track that is complete.
pub fn should_ask_catalogue(row: Option<&CatalogueRow>, again: bool) -> bool {
    if let Some(d) = row.and_then(|r| r.details.as_ref())
        && !d.album.is_empty()
        && !d.release_date.is_empty()
        && !d.label.is_empty()
    {
        return false;
    }
    again || row.is_none()
}

/// The catalogue gave the track something to fill the library with, from a sure
/// match: a label or a release date. What lets a doubtful track skip the review.
pub fn catalogue_settles(row: Option<&CatalogueRow>) -> bool {
    row.and_then(CatalogueRow::info)
        .is_some_and(|info| info.settles())
}

/// A track's search terms: its artist, title, album and length. An empty artist or
/// title is taken from the file name ("Artist - Title"); `None` when one is still
/// missing. Only the search uses those names: nothing writes them to the file.
pub fn query_of(row: &TrackRow) -> Option<Query> {
    let (artist, title) = search_names(row);
    (!artist.trim().is_empty() && !title.trim().is_empty()).then(|| {
        let folder = crate::paths::local_file(&row.path)
            .and_then(|file| file.parent().map(|dir| dir.to_string_lossy().into_owned()))
            .unwrap_or_default();
        Query::new(&artist, &title)
            .with_album(&row.album)
            .with_seconds(row.duration_s)
            .with_folder(&folder)
    })
}

/// The row's artist and title, an empty one filled from the file name.
fn search_names(row: &TrackRow) -> (String, String) {
    let blank = |s: &str| s.trim().is_empty();
    if !blank(&row.artist) && !blank(&row.title) {
        return (row.artist.clone(), row.title.clone());
    }
    let (file_artist, file_title) = crate::paths::local_file(&row.path)
        .map_or_else(Default::default, |file| {
            crate::paths::names_from_file_name(&file)
        });
    let pick = |own: &str, file: String| if blank(own) { file } else { own.to_owned() };
    (pick(&row.artist, file_artist), pick(&row.title, file_title))
}

/// The tracks a run over the whole library asks about, in artist and title order,
/// the ones that failed before last.
///
/// By default only tracks without an answer (never looked up, or failed). With
/// `again`, every track except a release the user picked by hand. With `catalogue`
/// (one is ready), a track the database could not settle is taken too while the
/// catalogue still owes it an answer, so a run cut short by the catalogue's per-run
/// limit is finished by the next one.
pub fn pending<S1: BuildHasher, S2: BuildHasher>(
    tracks: &[TrackRow],
    lookups: &HashMap<i64, Stored, S1>,
    catalogue: Option<&HashMap<i64, CatalogueRow, S2>>,
    again: bool,
) -> Vec<(i64, Query)> {
    let owed = |id: i64, stored: &Stored| {
        catalogue.is_some_and(|rows| {
            matches!(stored.answer, Answer::NotFound | Answer::Review)
                && should_ask_catalogue(rows.get(&id), false)
        })
    };
    let skip = |id: i64| {
        lookups.get(&id).is_some_and(|s| {
            if again {
                s.picked()
            } else {
                s.answer.settled() && !owed(id, s)
            }
        })
    };
    let mut todo: Vec<(&TrackRow, Query)> = tracks
        .iter()
        .filter(|t| !skip(t.id))
        .filter_map(|t| query_of(t).map(|q| (t, q)))
        .collect();
    let failed = |t: &TrackRow| {
        lookups
            .get(&t.id)
            .is_some_and(|s| s.answer == Answer::Error)
    };
    todo.sort_by_cached_key(|(t, _)| (failed(t), t.artist.to_lowercase(), t.title.to_lowercase()));
    todo.into_iter().map(|(t, q)| (t.id, q)).collect()
}

/// The accepted releases, by track.
pub fn matched_records<S: BuildHasher>(lookups: &HashMap<i64, Stored, S>) -> HashMap<i64, Record> {
    lookups
        .iter()
        .filter(|(_, s)| s.answer == Answer::Matched)
        .filter_map(|(id, s)| s.found.as_ref().map(|f| (*id, f.record.clone())))
        .collect()
}

/// The sure catalogue values, by track.
pub fn catalogue_infos<S: BuildHasher>(
    rows: &HashMap<i64, CatalogueRow, S>,
) -> HashMap<i64, CatalogueInfo> {
    rows.iter()
        .filter_map(|(id, r)| r.info().map(|i| (*id, i)))
        .collect()
}

/// The tracks the review shows: the database's doubtful matches, and the tracks
/// the catalogue found but was not sure of (unless the database matched them).
pub fn review_ids<S1: BuildHasher, S2: BuildHasher>(
    lookups: &HashMap<i64, Stored, S1>,
    catalogue: &HashMap<i64, CatalogueRow, S2>,
) -> HashSet<i64> {
    let doubtful = lookups
        .iter()
        .filter(|(_, s)| s.answer == Answer::Review)
        .map(|(id, _)| *id);
    let guesses = catalogue
        .iter()
        .filter(|(id, r)| {
            r.guess().is_some() && lookups.get(id).is_none_or(|s| s.answer != Answer::Matched)
        })
        .map(|(id, _)| *id);
    doubtful.chain(guesses).collect()
}

/// How many tracks have each answer.
pub fn counts<S: BuildHasher>(lookups: &HashMap<i64, Stored, S>) -> HashMap<Answer, usize> {
    let mut out = HashMap::new();
    for s in lookups.values() {
        *out.entry(s.answer).or_insert(0) += 1;
    }
    out
}

fn to_json<T: serde::Serialize>(value: &T) -> Option<String> {
    serde_json::to_string(value).ok()
}

/// A stored JSON value, or `None` when it no longer reads.
fn from_json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

const LOOKUP_COLUMNS: &str =
    "track_id, status, confidence, record, candidates, error, looked_up_at";

fn stored_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Stored> {
    Ok(Stored {
        track_id: r.get(0)?,
        answer: Answer::from_key(&r.get::<_, String>(1)?),
        confidence: r.get(2)?,
        found: from_json(r.get(3)?),
        candidates: from_json(r.get(4)?).unwrap_or_default(),
        error: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
        looked_up_at: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
    })
}

fn catalogue_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CatalogueRow> {
    Ok(CatalogueRow {
        track_id: r.get(0)?,
        tried: Tried::from_key(&r.get::<_, String>(1)?),
        details: from_json(r.get(2)?),
        tried_at: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
    })
}

impl Library {
    pub fn save_lookup(&mut self, s: &Stored) -> Result<()> {
        self.conn.execute(
            "INSERT INTO retag_lookups \
             (track_id, status, confidence, release_id, record, candidates, error, looked_up_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(track_id) DO UPDATE SET status = excluded.status, \
             confidence = excluded.confidence, release_id = excluded.release_id, \
             record = excluded.record, candidates = excluded.candidates, \
             error = excluded.error, looked_up_at = excluded.looked_up_at",
            params![
                s.track_id,
                s.answer.key(),
                s.confidence,
                s.found.as_ref().map(|f| f.record.release_id),
                s.found.as_ref().and_then(to_json),
                to_json(&s.candidates),
                Some(&s.error).filter(|e| !e.is_empty()),
                s.looked_up_at,
            ],
        )?;
        Ok(())
    }

    pub fn lookup_of(&self, id: i64) -> Result<Option<Stored>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {LOOKUP_COLUMNS} FROM retag_lookups WHERE track_id = ?1"),
                params![id],
                stored_from_row,
            )
            .optional()?)
    }

    /// Every stored lookup, by track.
    pub fn lookups(&self) -> Result<HashMap<i64, Stored>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {LOOKUP_COLUMNS} FROM retag_lookups"))?;
        let rows = stmt.query_map([], stored_from_row)?;
        let mut out = HashMap::new();
        for row in rows {
            let s = row?;
            out.insert(s.track_id, s);
        }
        Ok(out)
    }

    /// The user said none of the candidates is this track.
    pub fn skip_lookup(&mut self, id: i64) -> Result<()> {
        if let Some(s) = self.lookup_of(id)? {
            self.save_lookup(&Stored {
                found: None,
                ..s.with_answer(Answer::Skipped)
            })?;
        }
        Ok(())
    }

    /// Drop lookups so the next run asks again.
    pub fn forget_lookups(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM retag_lookups WHERE track_id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every catalogue answer, by track.
    pub fn catalogue_rows(&self) -> Result<HashMap<i64, CatalogueRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, status, details, tried_at FROM retag_catalogue")?;
        let rows = stmt.query_map([], catalogue_from_row)?;
        let mut out = HashMap::new();
        for row in rows {
            let r = row?;
            out.insert(r.track_id, r);
        }
        Ok(out)
    }

    /// Remember that the search was asked about a track; what it found before
    /// stays.
    pub fn note_catalogue_tried(&mut self, id: i64, tried: Tried) -> Result<()> {
        self.conn.execute(
            "INSERT INTO retag_catalogue (track_id, status, tried_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(track_id) DO UPDATE SET status = excluded.status, \
             tried_at = excluded.tried_at",
            params![id, tried.key(), now()],
        )?;
        Ok(())
    }

    /// Keep what a search found for a track.
    pub fn save_catalogue_search(&mut self, id: i64, details: &TrackDetails) -> Result<()> {
        self.conn.execute(
            "INSERT INTO retag_catalogue (track_id, status, details, tried_at) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(track_id) DO UPDATE SET status = excluded.status, \
             details = excluded.details, tried_at = excluded.tried_at",
            params![id, Tried::of(details).key(), to_json(details), now()],
        )?;
        Ok(())
    }

    /// The user says the catalogue's guess is the right track: kept as a sure
    /// match. `false` when there is no guess.
    pub fn accept_catalogue_guess(&mut self, id: i64) -> Result<bool> {
        let rows = self.catalogue_rows()?;
        let Some(guess) = rows.get(&id).and_then(CatalogueRow::guess) else {
            return Ok(false);
        };
        let sure = TrackDetails {
            sure: true,
            ..guess.clone()
        };
        self.save_catalogue_search(id, &sure)?;
        Ok(true)
    }

    /// The user says the catalogue's guess is wrong: not asked again.
    pub fn reject_catalogue_guess(&mut self, id: i64) -> Result<()> {
        self.note_catalogue_tried(id, Tried::Rejected)
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
