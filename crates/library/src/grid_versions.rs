//! The two grids of a track the beat grid analysis gave a grid: the one it
//! had before (`previous`) and the analysed one, so the user can go back
//! and forth between them on the same track. The track's own grid stays
//! in `tracks.grid_map`; this table only remembers the pair, and whether
//! the analysed grid's bar lines were settled (`bars_settled`): the analyses
//! of earlier versions took them from the beat model alone.

use fades_formats::tempo::TempoMap;
use rusqlite::{OptionalExtension, params};

use crate::grid::{read_stored, track_map};
use crate::{Library, Result};

pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS grid_versions (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    previous TEXT,
    analysed TEXT,
    bars_settled INTEGER NOT NULL DEFAULT 0
);
";

/// Adds what the table of earlier versions lacks.
pub(crate) fn migrate(conn: &rusqlite::Connection) -> Result<()> {
    let there: bool = conn.query_row(
        "SELECT count(*) > 0 FROM pragma_table_info('grid_versions') WHERE name = 'bars_settled'",
        [],
        |r| r.get(0),
    )?;
    if !there {
        conn.execute_batch(
            "ALTER TABLE grid_versions ADD COLUMN bars_settled INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    Ok(())
}

/// A track's grid before the analysis gave it one, and the analysed grid.
#[derive(Debug, Clone, PartialEq)]
pub struct GridVersions {
    pub previous: TempoMap,
    pub analysed: TempoMap,
}

/// Which of the two grids a track has now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InUse {
    Previous,
    Analysed,
    /// Neither: the grid was edited since.
    Other,
}

impl GridVersions {
    /// Which of the two `current` is.
    pub fn in_use(&self, current: &TempoMap) -> InUse {
        if *current == self.analysed {
            InUse::Analysed
        } else if *current == self.previous {
            InUse::Previous
        } else {
            InUse::Other
        }
    }
}

impl Library {
    /// Stores `analysed` as track `id`'s grid and remembers the grid it had
    /// before. A track analysed again keeps the grid it had before the
    /// first analysis. Returns whether it was written (never on a locked
    /// track, nor on one without a grid before).
    pub fn save_analysed_grid(&mut self, id: i64, analysed: &TempoMap) -> Result<bool> {
        let Some(track) = self.track(id)? else {
            return Ok(false);
        };
        let earlier = self.grid_versions(id)?.map(|v| v.previous);
        let Some(previous) =
            earlier.or_else(|| track_map(&track, &self.cues(id).unwrap_or_default()))
        else {
            return Ok(false);
        };
        if !self.save_grid_map(id, analysed)? {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO grid_versions (track_id, previous, analysed, bars_settled)
             VALUES (?1, ?2, ?3, 1)",
            params![id, previous.to_json(), analysed.to_json()],
        )?;
        Ok(true)
    }

    /// The grid track `id` had before its analysed one, when it still has that
    /// one and its bar lines were never settled.
    pub fn grid_before_unsettled(&self, id: i64) -> Result<Option<TempoMap>> {
        let unsettled: bool = self.conn.query_row(
            "SELECT count(*) > 0 FROM grid_versions WHERE track_id = ?1 AND bars_settled = 0",
            [id],
            |r| r.get(0),
        )?;
        if !unsettled {
            return Ok(None);
        }
        let (versions, current) = (self.grid_versions(id)?, self.tempo_map(id)?);
        Ok(versions
            .zip(current)
            .filter(|(v, now)| v.in_use(now) == InUse::Analysed)
            .map(|(v, _)| v.previous))
    }

    /// Makes the analysed grids look as an earlier version left them, for the
    /// tests of what becomes of those.
    #[doc(hidden)]
    pub fn unsettle_grids(&mut self) -> Result<()> {
        self.conn
            .execute("UPDATE grid_versions SET bars_settled = 0", [])?;
        Ok(())
    }

    /// Track `id`'s grid before the analysis and the analysed one, when the
    /// analysis gave it a grid (and both can be read).
    pub fn grid_versions(&self, id: i64) -> Result<Option<GridVersions>> {
        let texts: Option<(Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT previous, analysed FROM grid_versions WHERE track_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((previous, analysed)) = texts else {
            return Ok(None);
        };
        Ok(read_stored(id, previous.as_deref())
            .zip(read_stored(id, analysed.as_deref()))
            .map(|(previous, analysed)| GridVersions { previous, analysed }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library_with_track() -> (Library, i64) {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.add_file(std::path::Path::new("/m/A.mp3")).unwrap();
        (lib, id)
    }

    #[test]
    fn the_grid_before_the_first_analysis_is_kept_with_the_analysed_one() {
        let (mut lib, id) = library_with_track();
        let before = TempoMap::constant(120.0, 0.1).unwrap();
        lib.save_grid_map(id, &before).unwrap();
        assert_eq!(lib.grid_versions(id).unwrap(), None);
        let first = TempoMap::constant(121.0, 0.2).unwrap();
        assert!(lib.save_analysed_grid(id, &first).unwrap());
        let versions = lib.grid_versions(id).unwrap().unwrap();
        assert_eq!(versions.previous, before);
        assert_eq!(versions.analysed, first);
        assert_eq!(lib.tempo_map(id).unwrap().unwrap(), first);
        assert_eq!(versions.in_use(&first), InUse::Analysed);
        assert_eq!(versions.in_use(&before), InUse::Previous);
        // Analysed again: the grid before the first analysis stays.
        let again = TempoMap::constant(122.0, 0.3).unwrap();
        assert!(lib.save_analysed_grid(id, &again).unwrap());
        let versions = lib.grid_versions(id).unwrap().unwrap();
        assert_eq!((versions.previous, versions.analysed), (before, again));
    }

    #[test]
    fn an_earlier_versions_analysed_grid_is_unsettled_until_it_is_stored_again() {
        let (mut lib, id) = library_with_track();
        let before = TempoMap::constant(120.0, 0.1).unwrap();
        let analysed = TempoMap::constant(120.0, 0.6).unwrap();
        lib.save_grid_map(id, &before).unwrap();
        assert_eq!(lib.grid_before_unsettled(id).unwrap(), None, "no pair");
        lib.save_analysed_grid(id, &analysed).unwrap();
        assert_eq!(lib.grid_before_unsettled(id).unwrap(), None, "settled");
        // As an earlier version left it: the table without the column.
        lib.conn
            .execute_batch("ALTER TABLE grid_versions DROP COLUMN bars_settled")
            .unwrap();
        migrate(&lib.conn).unwrap();
        migrate(&lib.conn).unwrap();
        let unsettled = lib.grid_before_unsettled(id).unwrap();
        assert_eq!(unsettled, Some(before.clone()));
        // Edited since, or gone back to the grid before: the user's choice.
        let edited = TempoMap::constant(121.0, 0.3).unwrap();
        lib.save_grid_map(id, &edited).unwrap();
        assert_eq!(lib.grid_before_unsettled(id).unwrap(), None);
        lib.save_grid_map(id, &before).unwrap();
        assert_eq!(lib.grid_before_unsettled(id).unwrap(), None);
    }

    #[test]
    fn a_locked_track_keeps_its_grid_and_no_pair() {
        let (mut lib, id) = library_with_track();
        let before = TempoMap::constant(120.0, 0.1).unwrap();
        lib.save_grid_map(id, &before).unwrap();
        lib.set_locked(&[id], true).unwrap();
        let analysed = TempoMap::constant(121.0, 0.2).unwrap();
        assert!(!lib.save_analysed_grid(id, &analysed).unwrap());
        assert_eq!(lib.grid_versions(id).unwrap(), None);
        assert_eq!(lib.tempo_map(id).unwrap().unwrap(), before);
    }
}
