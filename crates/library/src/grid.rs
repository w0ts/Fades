//! A track's beat grid: its stored tempo map (`tracks.grid_map`), or for a
//! track whose map was never saved the grid of earlier versions (tempo,
//! anchor and grid-marker cues on pads, as the decks read them).
//!
//! The first save of a map takes the grid-marker cues into it: their rows
//! go in the same transaction. `bpm` (the main tempo) and `grid_anchor_s`
//! (the first bar) are still written for sorting, searching and older
//! versions.

use fades_formats::tempo::TempoMap;
use rusqlite::{OptionalExtension, Transaction, params};

use crate::{CuePoint, Library, Result, TrackRow};

/// The grid-marker cues the decks count as tempo markers: those on a pad.
pub fn legacy_markers(cues: &[CuePoint]) -> Vec<f64> {
    cues.iter()
        .filter(|c| c.kind == CuePoint::GRID && c.hotcue.is_some())
        .map(|c| c.start_s)
        .collect()
}

/// The track's tempo map: the stored one, else its tempo and anchor with
/// the grid markers among `cues`. `None` without a tempo and anchor.
pub fn track_map(track: &TrackRow, cues: &[CuePoint]) -> Option<TempoMap> {
    if let Some(map) = &track.grid_map {
        return Some(map.clone());
    }
    let bpm = track.bpm.filter(|b| *b > 0.0)?;
    TempoMap::from_legacy(bpm, track.grid_anchor_s?, &legacy_markers(cues))
}

/// The stored map of track `id` from its column text: `None` when there is
/// none, or when it cannot be read (logged; the old fields stand in).
pub(crate) fn read_stored(id: i64, text: Option<&str>) -> Option<TempoMap> {
    TempoMap::from_json(text?)
        .inspect_err(|e| log::warn!("track {id}: {e}; its tempo and anchor are used"))
        .ok()
}

/// The browser's BPM text: the main tempo, with "~" after it when it changes.
pub fn bpm_text(track: &TrackRow) -> String {
    let Some(bpm) = track.bpm else {
        return String::new();
    };
    let variable = track.grid_map.as_ref().is_some_and(|m| {
        let end = track
            .duration_s
            .unwrap_or(m.anchors()[m.anchors().len() - 1].time_s);
        m.is_variable(end)
    });
    if variable {
        format!("{bpm:.2} ~")
    } else {
        format!("{bpm:.2}")
    }
}

/// Writes `map` as track `id`'s grid, inside `tx`: the main tempo and first
/// bar into the old fields, and the grid-marker cues out (they are pins of
/// the map now).
fn write_map(tx: &Transaction<'_>, id: i64, map: &TempoMap) -> Result<()> {
    let duration: Option<f64> = tx
        .query_row("SELECT duration_s FROM tracks WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()?
        .flatten();
    let last = map.anchors()[map.anchors().len() - 1].time_s;
    tx.execute(
        "UPDATE tracks SET grid_map = ?2, bpm = ?3, grid_anchor_s = ?4, dirty = 1 WHERE id = ?1",
        params![
            id,
            map.to_json(),
            map.main_bpm(duration.unwrap_or(last)),
            map.first_bar_s()
        ],
    )?;
    tx.execute(
        "DELETE FROM cues WHERE track_id = ?1 AND kind = ?2",
        params![id, CuePoint::GRID],
    )?;
    Ok(())
}

/// The stored map of track `id`, read inside `tx`.
fn stored_in(tx: &Transaction<'_>, id: i64) -> Result<Option<TempoMap>> {
    let text: Option<String> = tx
        .query_row("SELECT grid_map FROM tracks WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()?
        .flatten();
    Ok(read_stored(id, text.as_deref()))
}

/// An analysed tempo (and anchor, else the map's first pin) for a track
/// with a stored map: the map takes it, its later pins kept as markers.
/// `false` when the track has no stored map (the old fields take it).
pub(crate) fn retime_stored(
    tx: &Transaction<'_>,
    id: i64,
    bpm: f64,
    anchor_s: Option<f64>,
) -> Result<bool> {
    let Some(map) = stored_in(tx, id)? else {
        return Ok(false);
    };
    let anchor_s = anchor_s.unwrap_or(map.anchors()[0].time_s);
    match map.retimed(bpm, anchor_s) {
        Some(retimed) => write_map(tx, id, &retimed)?,
        None => log::warn!("track {id}: no grid at {bpm} BPM from {anchor_s} s"),
    }
    Ok(true)
}

impl Library {
    /// Stores `map` as track `id`'s grid, unless the track is locked.
    /// Returns whether it was written.
    pub fn save_grid_map(&mut self, id: i64, map: &TempoMap) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let locked: bool = tx.query_row("SELECT locked FROM tracks WHERE id = ?1", [id], |r| {
            r.get(0)
        })?;
        if locked {
            return Ok(false);
        }
        write_map(&tx, id, map)?;
        tx.commit()?;
        Ok(true)
    }

    /// Track `id`'s tempo map (`track_map` with its cues).
    pub fn tempo_map(&self, id: i64) -> Result<Option<TempoMap>> {
        let Some(track) = self.track(id)? else {
            return Ok(None);
        };
        Ok(track_map(&track, &self.cues(id)?))
    }
}

#[cfg(test)]
mod tests;
