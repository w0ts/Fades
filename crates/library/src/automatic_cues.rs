//! Automatic cues: the places the analysis marks on each track (drops,
//! breaks…), kept apart from the user's cues and hotcues and with no limit
//! on how many. The user decides later which ones become hotcues.
//!
//! Each track also keeps the beat grid its cues were found on, so a cue
//! list found on an older grid can be told apart, and a track that was
//! looked at and has none from one never looked at.

use rusqlite::{OptionalExtension, params};

use fades_formats::tempo::TempoMap;

use crate::{CuePoint, Library, Result};

pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS automatic_cues (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    start_s REAL NOT NULL,
    kind TEXT NOT NULL,
    name TEXT,
    strength REAL NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS automatic_cues_track ON automatic_cues(track_id);
CREATE TABLE IF NOT EXISTS automatic_cue_grids (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    bpm REAL,
    anchor_s REAL,
    grid_map TEXT
);
CREATE TABLE IF NOT EXISTS section_cue_slots (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    slot INTEGER NOT NULL,
    start_s REAL,
    taken_back INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (track_id, slot)
);
";

/// Gives the grids table of an earlier version the columns it has now.
pub(crate) fn migrate(conn: &rusqlite::Connection) -> Result<()> {
    let has_map: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('automatic_cue_grids') WHERE name = 'grid_map')",
        [],
        |r| r.get(0),
    )?;
    if !has_map {
        conn.execute_batch("ALTER TABLE automatic_cue_grids ADD COLUMN grid_map TEXT")?;
    }
    Ok(())
}

/// Where a drop starts: the bass comes in.
pub const DROP: &str = "drop";
/// Where a break starts: the bass goes out.
pub const BREAK: &str = "break";
/// Where a part of the track's section map starts; the name holds the
/// part's kind (`fades_analysis::section_map::PartKind::key`).
pub const SECTION: &str = "section";

/// Every section cue's name (a hotcue the app set at a drop or a break)
/// starts with this, so a later run can tell them from the user's own.
pub const SECTION_PREFIX: &str = "auto: ";

/// The word after [`SECTION_PREFIX`] of a drop's and a break's section cue,
/// and the cue type each has.
pub const SECTION_WORDS: [(&str, i32); 2] = [("Drop", CuePoint::DROP), ("Break", CuePoint::BREAK)];

/// The `meta` key that records [`type_section_cues`] ran on open.
const TYPED_KEY: &str = "section_cues_typed";

/// Gives the section cues of earlier versions (stored as plain cues) the
/// type of the section they mark. Only cues whose whole name is the one the
/// app gave them change; their names stay. Run on files of earlier
/// versions, and once on a library (recorded in `meta`) unless `always`.
pub(crate) fn type_section_cues(conn: &rusqlite::Connection, always: bool) -> Result<()> {
    let done: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [TYPED_KEY], |r| {
            r.get(0)
        })
        .optional()?;
    if done.is_some() && !always {
        return Ok(());
    }
    for (word, kind) in SECTION_WORDS {
        conn.execute(
            "UPDATE cues SET kind = ?2 WHERE kind = ?3 AND name = ?1",
            params![format!("{SECTION_PREFIX}{word}"), kind, CuePoint::CUE],
        )?;
    }
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')",
        [TYPED_KEY],
    )?;
    Ok(())
}

/// One automatic cue. `kind` is kept as text, so kinds a later version adds
/// are read back as they are.
#[derive(Debug, Clone, PartialEq)]
pub struct AutomaticCue {
    pub start_s: f64,
    pub kind: String,
    pub name: Option<String>,
    /// How clear the change is; the larger, the clearer.
    pub strength: f32,
}

/// A track's automatic cues and the grid (BPM, anchor) they were found on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AutomaticCues {
    pub grid: Option<(f64, f64)>,
    /// The tempo map they were found on, when its tempo changes.
    pub map: Option<TempoMap>,
    pub cues: Vec<AutomaticCue>,
}

/// One hotcue slot as the library remembers it for the app's own filling
/// of empty slots with section cues.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilledSlot {
    pub slot: u8,
    /// Where the section cue the slot holds (or held) starts; `None` for a
    /// slot a cue of the user's own held.
    pub start_s: Option<f64>,
    /// The user took the slot back (cleared it, or set a cue of their own
    /// in it): it is never filled on its own again.
    pub taken_back: bool,
}

impl Library {
    /// What is remembered of the filled slots of track `id`, in slot order:
    /// none when it was never filled. A row that cannot be read is left out.
    pub fn filled_slots(&self, id: i64) -> Result<Vec<FilledSlot>> {
        let mut stmt = self.conn.prepare(
            "SELECT slot, start_s, taken_back FROM section_cue_slots
             WHERE track_id = ?1 ORDER BY slot",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<f64>>(1).ok().flatten(),
                r.get::<_, i64>(2).unwrap_or(0) != 0,
            ))
        })?;
        Ok(rows
            .filter_map(std::result::Result::ok)
            .filter_map(|(slot, start_s, taken_back)| {
                Some(FilledSlot {
                    slot: u8::try_from(slot).ok()?,
                    start_s: start_s.filter(|s| s.is_finite()),
                    taken_back,
                })
            })
            .collect())
    }

    /// Replaces what is remembered of the filled slots of track `id`.
    pub fn save_filled_slots(&mut self, id: i64, slots: &[FilledSlot]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM section_cue_slots WHERE track_id = ?1", [id])?;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO section_cue_slots (track_id, slot, start_s, taken_back)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for s in slots {
                insert.execute(params![id, s.slot, s.start_s, s.taken_back])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Replaces the automatic cues of track `id`.
    pub fn save_automatic_cues(&mut self, id: i64, found: &AutomaticCues) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM automatic_cues WHERE track_id = ?1", [id])?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO automatic_cues (track_id, start_s, kind, name, strength)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for cue in found.cues.iter().filter(|c| c.start_s.is_finite()) {
                let strength = if cue.strength.is_finite() {
                    cue.strength
                } else {
                    0.0
                };
                insert.execute(params![id, cue.start_s, cue.kind, cue.name, strength])?;
            }
        }
        let (bpm, anchor_s) = found.grid.unzip();
        tx.execute(
            "INSERT OR REPLACE INTO automatic_cue_grids (track_id, bpm, anchor_s, grid_map)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, bpm, anchor_s, found.map.as_ref().map(TempoMap::to_json)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The automatic cues of track `id` in time order; `None` when the track
    /// was never looked at. A row that cannot be read is left out.
    pub fn automatic_cues(&self, id: i64) -> Result<Option<AutomaticCues>> {
        type Row = (Option<f64>, Option<f64>, Option<String>);
        let grid: Option<Row> = self
            .conn
            .query_row(
                "SELECT bpm, anchor_s, grid_map FROM automatic_cue_grids WHERE track_id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get(0).ok().flatten(),
                        r.get(1).ok().flatten(),
                        r.get(2).ok().flatten(),
                    ))
                },
            )
            .optional()?;
        let Some((bpm, anchor_s, map)) = grid else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare(
            "SELECT start_s, kind, name, strength FROM automatic_cues
             WHERE track_id = ?1 ORDER BY start_s",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok(AutomaticCue {
                start_s: r.get(0)?,
                kind: r.get(1)?,
                name: r.get::<_, Option<String>>(2).ok().flatten(),
                strength: r.get::<_, f64>(3).map_or(0.0, |s| s as f32),
            })
        })?;
        let cues = rows
            .filter_map(std::result::Result::ok)
            .filter(|c| c.start_s.is_finite())
            .collect();
        Ok(Some(AutomaticCues {
            grid: bpm.zip(anchor_s),
            map: crate::grid::read_stored(id, map.as_deref()),
            cues,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library_with_track() -> (Library, i64) {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![("/music/a.mp3".into(), crate::FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        (lib, id)
    }

    #[test]
    fn section_cues_of_an_earlier_version_take_their_type_once_on_open() {
        let path = std::env::temp_dir().join(format!("fades-typed-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let plain = |name: &str, start_s| CuePoint {
            kind: CuePoint::CUE,
            name: name.into(),
            start_s,
            len_s: 0.0,
            hotcue: Some(0),
            display_order: 0,
            repeats: -1,
            color: None,
        };
        let old = [
            plain("auto: Drop", 1.0),
            plain("auto: Break", 2.0),
            plain("My drop", 3.0),
            plain("auto: Drop again", 4.0),
        ];
        let id = {
            let mut lib = Library::open(&path).unwrap();
            let id = lib.add_file(std::path::Path::new("/m/a.mp3")).unwrap();
            lib.save_cues(id, &old).unwrap();
            // As a library of an earlier version left it.
            lib.conn
                .execute("DELETE FROM meta WHERE key = ?1", [TYPED_KEY])
                .unwrap();
            id
        };
        let lib = Library::open(&path).unwrap();
        let kinds: Vec<(String, i32)> = lib
            .cues(id)
            .unwrap()
            .into_iter()
            .map(|c| (c.name, c.kind))
            .collect();
        let named = |n: &str, k| (n.to_owned(), k);
        assert_eq!(
            kinds,
            [
                named("auto: Drop", CuePoint::DROP),
                named("auto: Break", CuePoint::BREAK),
                named("My drop", CuePoint::CUE),
                named("auto: Drop again", CuePoint::CUE),
            ]
        );
        drop(lib);
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{end}", path.display()));
        }
    }

    fn cue(start_s: f64, kind: &str) -> AutomaticCue {
        AutomaticCue {
            start_s,
            kind: kind.into(),
            name: None,
            strength: 0.5,
        }
    }

    #[test]
    fn a_track_never_looked_at_has_no_list() {
        let (lib, id) = library_with_track();
        assert_eq!(lib.automatic_cues(id).unwrap(), None);
    }

    #[test]
    fn more_than_eight_cues_come_back_in_time_order_and_replace_the_last() {
        let (mut lib, id) = library_with_track();
        let many: Vec<AutomaticCue> = (0..12)
            .rev()
            .map(|i| cue(f64::from(i) * 16.0, if i % 2 == 0 { BREAK } else { DROP }))
            .collect();
        let found = AutomaticCues {
            grid: Some((124.0, 0.1)),
            map: None,
            cues: many,
        };
        lib.save_automatic_cues(id, &found).unwrap();
        let back = lib.automatic_cues(id).unwrap().unwrap();
        assert_eq!(back.grid, Some((124.0, 0.1)));
        assert_eq!(back.cues.len(), 12);
        assert!(back.cues.windows(2).all(|w| w[0].start_s <= w[1].start_s));
        let named = AutomaticCue {
            name: Some("Big drop".into()),
            ..cue(64.0, "riser")
        };
        let again = AutomaticCues {
            grid: None,
            map: TempoMap::from_legacy(124.0, 0.1, &[60.3]),
            cues: vec![named.clone()],
        };
        lib.save_automatic_cues(id, &again).unwrap();
        assert_eq!(lib.automatic_cues(id).unwrap(), Some(again));
        assert!(
            lib.cues(id).unwrap().is_empty(),
            "the cue list is untouched"
        );
    }

    #[test]
    fn filled_slots_come_back_in_slot_order_and_replace_the_last() {
        let (mut lib, id) = library_with_track();
        assert_eq!(lib.filled_slots(id).unwrap(), []);
        let slot = |slot, start_s, taken_back| FilledSlot {
            slot,
            start_s,
            taken_back,
        };
        let slots = [slot(3, Some(96.0), false), slot(1, None, true)];
        lib.save_filled_slots(id, &slots).unwrap();
        assert_eq!(lib.filled_slots(id).unwrap(), [slots[1], slots[0]]);
        lib.save_filled_slots(id, &slots[..1]).unwrap();
        assert_eq!(lib.filled_slots(id).unwrap(), slots[..1]);
        lib.conn
            .execute(
                "INSERT INTO section_cue_slots (track_id, slot, start_s, taken_back)
                 VALUES (?1, 999, 1.0, 0), (?1, 'x', 1.0, 0), (?1, 5, 'y', 1)",
                [id],
            )
            .unwrap();
        assert_eq!(
            lib.filled_slots(id).unwrap(),
            [slots[0], slot(5, None, true)],
            "rows that cannot be read are left out, a start that cannot be read is none"
        );
    }

    #[test]
    fn a_grids_table_of_an_earlier_version_gains_the_map_column() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE automatic_cue_grids (track_id INTEGER PRIMARY KEY, bpm REAL, anchor_s REAL);
             INSERT INTO automatic_cue_grids VALUES (1, 124.0, 0.1);",
        )
        .unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();
        let (bpm, map): (f64, Option<String>) = conn
            .query_row(
                "SELECT bpm, grid_map FROM automatic_cue_grids WHERE track_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((bpm, map), (124.0, None));
    }

    #[test]
    fn a_track_looked_at_with_nothing_found_keeps_an_empty_list() {
        let (mut lib, id) = library_with_track();
        let none = AutomaticCues {
            grid: Some((120.0, 0.0)),
            map: None,
            cues: vec![cue(f64::NAN, DROP)],
        };
        lib.save_automatic_cues(id, &none).unwrap();
        let back = lib.automatic_cues(id).unwrap().unwrap();
        assert_eq!(back.cues, Vec::new());
    }
}
