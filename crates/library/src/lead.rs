//! Where a collection file's positions sit on our timeline.
//!
//! A collection file measures positions on an MP3 decoded whole: the header
//! frame and the encoder delay come before the music, and our decoder trims
//! both. So every position it gives is later than ours by that lead.
//!
//! A file can take the place of another one with the music at the same
//! times (a better copy of the same recording). The collection's positions
//! were measured on the earlier file and count its lead, not the new one's.
//! Such a file records the earlier lead in its tags ([`LEAD_FIELD`]), and
//! that lead is the one taken off.

use std::path::Path;

use fades_formats::mpeg::{self, LEAD_FIELD};
use fades_formats::nml::Entry;
use lofty::file::AudioFile as _;
use lofty::id3::v2::Frame;
use lofty::mpeg::MpegFile;
use rusqlite::{OptionalExtension as _, params};

use crate::{Library, Result};

/// Two positions this close are the same one.
const SAME_S: f64 = 1e-6;

fn is_mp3(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
}

/// Seconds by which a collection file's positions for the file at `path` are
/// later than ours: the lead the file records for the file it replaced, else
/// its own. Files other than MP3 and unreadable ones line up as they are.
pub fn collection_lead_s(path: &Path) -> f64 {
    if !is_mp3(path) {
        return 0.0;
    }
    let Some(own) = mpeg::file_stream_start(path) else {
        return 0.0;
    };
    recorded_lead_s(path).unwrap_or_else(|| own.untrimmed_lead_s())
}

/// The lead recorded in the file's [`LEAD_FIELD`], in seconds; `None` when it
/// has none (or it cannot be read).
pub fn recorded_lead_s(path: &Path) -> Option<f64> {
    recorded_lead_text(path).and_then(|t| mpeg::parse_lead_s(&t))
}

/// The value of the MP3's [`LEAD_FIELD`] as written.
pub fn recorded_lead_text(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let options = crate::tags::parse_options().read_properties(false);
    let audio = MpegFile::read_from(&mut file, options).ok()?;
    audio.id3v2()?.into_iter().find_map(|frame| match frame {
        Frame::UserText(f) if f.description == LEAD_FIELD => Some(f.content.trim().to_owned()),
        _ => None,
    })
}

/// What [`Library::shift_imported_positions`] found for one track.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeadShift {
    /// Positions the collection entry gave with the old lead: moved (or to
    /// be moved).
    pub moved: usize,
    /// Positions already where the new lead puts them.
    pub right: usize,
    /// Positions that are not the entry's (set or changed here, or made by
    /// the analysis): left as they are.
    pub kept: usize,
}

impl LeadShift {
    fn count(&mut self, place: Place) {
        match place {
            Place::Move(_) => self.moved += 1,
            Place::Right => self.right += 1,
            Place::Kept => self.kept += 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Move(f64),
    Right,
    Kept,
}

/// Where `value` goes: it is one of the entry's positions (`starts_ms`) taken
/// with the lead `from_s` (it moves to the lead `to_s`), with `to_s` already
/// (it stays), or none of them (it stays).
fn place(value: f64, starts_ms: &[f64], from_s: f64, to_s: f64) -> Place {
    let with = |lead: f64| {
        starts_ms
            .iter()
            .map(|ms| ms / 1000.0 - lead)
            .find(|at| (at - value).abs() < SAME_S)
    };
    if with(to_s).is_some() {
        Place::Right
    } else if let Some(at) = with(from_s) {
        Place::Move(at + from_s - to_s)
    } else {
        Place::Kept
    }
}

/// The positions a collection entry gives, in its own milliseconds: every
/// cue's start and the grid's first beat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntryStarts {
    pub cues_ms: Vec<f64>,
    pub grid_ms: Option<f64>,
}

impl EntryStarts {
    pub fn of(entry: &Entry) -> Self {
        Self {
            cues_ms: entry.cues.iter().map(|c| c.start_ms).collect(),
            grid_ms: entry.grid_cue().map(|c| c.start_ms),
        }
    }
}

impl Library {
    /// Moves the positions of track `id` that its collection entry
    /// (`entry`) gave it with the lead `from_s` to where the lead `to_s`
    /// puts them: its grid's first beat and its cues. Positions set here, or by the analysis, are
    /// left alone, and so a second run moves nothing. Writes only when
    /// `apply`; the counts are the same either way.
    pub fn shift_imported_positions(
        &mut self,
        id: i64,
        entry: &EntryStarts,
        from_s: f64,
        to_s: f64,
        apply: bool,
    ) -> Result<LeadShift> {
        let row: Option<Option<f64>> = self
            .conn
            .query_row(
                "SELECT grid_anchor_s FROM tracks WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(anchor) = row else {
            return Ok(LeadShift::default());
        };
        let (starts, grid) = (&entry.cues_ms, entry.grid_ms);
        let cues: Vec<(i64, f64)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT rowid, start_s FROM cues WHERE track_id = ?1")?;
            stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut found = LeadShift::default();
        let anchor_place = anchor.map(|a| place(a, grid.as_slice(), from_s, to_s));
        if let Some(p) = anchor_place {
            found.count(p);
        }
        let cue_places: Vec<(i64, Place)> = cues
            .iter()
            .map(|&(rowid, at)| (rowid, place(at, starts, from_s, to_s)))
            .collect();
        for &(_, p) in &cue_places {
            found.count(p);
        }
        if !apply || found.moved == 0 {
            return Ok(found);
        }
        let tx = self.conn.transaction()?;
        if let Some(Place::Move(at)) = anchor_place {
            tx.execute(
                "UPDATE tracks SET grid_anchor_s = ?2 WHERE id = ?1",
                params![id, at],
            )?;
        }
        for (rowid, p) in cue_places {
            if let Place::Move(at) = p {
                tx.execute(
                    "UPDATE cues SET start_s = ?2 WHERE rowid = ?1",
                    params![rowid, at],
                )?;
            }
        }
        tx.execute("UPDATE tracks SET dirty = 1 WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(found)
    }
}

#[cfg(test)]
#[path = "lead_tests.rs"]
mod tests;
