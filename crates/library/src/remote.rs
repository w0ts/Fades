//! The library's side of Wi-Fi sync (stage 1a): what a desktop library
//! gives out, and the read-only tables where another device's data lands.
//!
//! Export (the desktop): rows in batches of a few hundred, by a cursor per
//! table, so the whole library is never in memory. Only tracks that already
//! have an identity (`Library::track_uid`) are given out; the others are
//! listed by `tracks_missing_uid` so a caller can hash them in the background.
//! A row never carries a path, a cover, an overview or a per-device field.
//!
//! Import (the tablet): the rows go to `remote_*` tables keyed by the other
//! device's id. Nothing in the local tables is touched.

use std::collections::BTreeMap;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::received::Roots;
use crate::remote_share::in_list;
pub use crate::remote_share::{ROLE_COMPUTER, ROLE_GIVER, Scope, Sharable, SharedTotals};
use crate::{Library, Result};

pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS remote_devices (
    device TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT '',
    complete INTEGER NOT NULL DEFAULT 0,
    role TEXT NOT NULL DEFAULT 'computer'
);
CREATE TABLE IF NOT EXISTS received_tracks (
    track_id INTEGER PRIMARY KEY,
    device TEXT NOT NULL DEFAULT '',
    giver TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS remote_cursors (
    device TEXT NOT NULL,
    tbl TEXT NOT NULL,
    cursor INTEGER NOT NULL,
    PRIMARY KEY (device, tbl)
);
CREATE TABLE IF NOT EXISTS remote_tracks (
    device TEXT NOT NULL,
    uid TEXT NOT NULL,
    PRIMARY KEY (device, uid)
);
CREATE TABLE IF NOT EXISTS remote_cues (
    device TEXT NOT NULL,
    track_uid TEXT NOT NULL,
    position INTEGER NOT NULL,
    kind INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL DEFAULT '',
    start_s REAL NOT NULL DEFAULT 0,
    len_s REAL NOT NULL DEFAULT 0,
    hotcue INTEGER NOT NULL DEFAULT -1,
    display_order INTEGER NOT NULL DEFAULT 0,
    repeats INTEGER NOT NULL DEFAULT -1,
    color TEXT
);
CREATE INDEX IF NOT EXISTS remote_cues_track ON remote_cues(device, track_uid);
CREATE TABLE IF NOT EXISTS remote_playlists (
    device TEXT NOT NULL,
    key TEXT NOT NULL,
    parent_key TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    kind TEXT NOT NULL DEFAULT 'playlist',
    name TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (device, key)
);
CREATE TABLE IF NOT EXISTS remote_entries (
    device TEXT NOT NULL,
    node_key TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    track_uid TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS remote_entries_node ON remote_entries(device, node_key, position);
CREATE TABLE IF NOT EXISTS remote_keep (
    device TEXT NOT NULL,
    node_key TEXT NOT NULL,
    PRIMARY KEY (device, node_key)
);
";

/// The columns of `remote_tracks` after `device` and `uid`, in the order of
/// `RemoteTrack::values`. A column a later version adds goes here with its
/// declaration; `migrate` adds the missing ones to an older file.
const TRACK_COLUMNS: [(&str, &str); 24] = [
    ("title", "TEXT NOT NULL DEFAULT ''"),
    ("artist", "TEXT NOT NULL DEFAULT ''"),
    ("album", "TEXT NOT NULL DEFAULT ''"),
    ("genre", "TEXT NOT NULL DEFAULT ''"),
    ("label", "TEXT NOT NULL DEFAULT ''"),
    ("comment", "TEXT NOT NULL DEFAULT ''"),
    ("comment2", "TEXT NOT NULL DEFAULT ''"),
    ("remixer", "TEXT NOT NULL DEFAULT ''"),
    ("producer", "TEXT NOT NULL DEFAULT ''"),
    ("mix", "TEXT NOT NULL DEFAULT ''"),
    ("catalog_no", "TEXT NOT NULL DEFAULT ''"),
    ("release_date", "TEXT NOT NULL DEFAULT ''"),
    ("key_text", "TEXT NOT NULL DEFAULT ''"),
    ("musical_key", "INTEGER"),
    ("bpm", "REAL"),
    ("grid_anchor_s", "REAL"),
    ("grid_map", "TEXT"),
    ("duration_s", "REAL"),
    ("rating", "INTEGER NOT NULL DEFAULT 0"),
    ("color", "INTEGER NOT NULL DEFAULT 0"),
    ("lufs", "REAL"),
    ("analyzed", "INTEGER NOT NULL DEFAULT 0"),
    // Stage 2: what the audio file weighs, for the size shown before it is
    // brought over. The same name as in the `tracks` table, which the export reads.
    ("filesize_kib", "INTEGER"),
    // Where the file sits inside the sender's music folder, so a receiver
    // can file it the same way (see `received`). Read from `path` in the
    // `tracks` table, which has no such column (see `PATH_AS_PLACE`).
    ("place", "TEXT NOT NULL DEFAULT ''"),
];

/// The column of `tracks` the export reads `place` from.
const PATH_AS_PLACE: &str = "path";

pub(crate) fn migrate(conn: &Connection) -> Result<()> {
    let existing: Vec<String> = {
        let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('remote_tracks')")?;
        stmt.query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for (name, decl) in TRACK_COLUMNS {
        if !existing.iter().any(|c| c == name) {
            conn.execute_batch(&format!(
                "ALTER TABLE remote_tracks ADD COLUMN {name} {decl}"
            ))?;
        }
    }
    // Stage 3: who a device is to this one (a computer, or a giver of playlists).
    let has_role: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('remote_devices') WHERE name = 'role'",
        [],
        |r| r.get(0),
    )?;
    if !has_role {
        conn.execute_batch(
            "ALTER TABLE remote_devices ADD COLUMN role TEXT NOT NULL DEFAULT 'computer'",
        )?;
    }
    Ok(())
}

fn track_column_names() -> String {
    TRACK_COLUMNS
        .iter()
        .map(|(n, _)| *n)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The same columns as `tracks` has them: the path where the place goes.
fn local_track_column_names() -> String {
    TRACK_COLUMNS
        .iter()
        .map(|(n, _)| if *n == "place" { PATH_AS_PLACE } else { *n })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The tables that travel, in the order they are sent: tracks first, so the
/// rows that name a track's uid arrive after the track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Table {
    Tracks,
    Cues,
    Playlists,
    Entries,
    /// The members of each smart list, worked out on the desktop: rows of
    /// the same shape as `Entries`; the cursor is `list * SMART_STRIDE +
    /// offset` (see `sync_smart`).
    Smart,
}

/// Room for the entries of one smart list in a `Table::Smart` cursor.
const SMART_STRIDE: i64 = 1_000_000;

impl Table {
    pub const ALL: [Self; 5] = [
        Self::Tracks,
        Self::Cues,
        Self::Playlists,
        Self::Entries,
        Self::Smart,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tracks => "tracks",
            Self::Cues => "cues",
            Self::Playlists => "playlists",
            Self::Entries => "entries",
            Self::Smart => "smart_entries",
        }
    }

    /// `None` for a table of a later version: a reader skips it.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

/// A track as it travels: its identity and the shared data. No path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteTrack {
    pub uid: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub comment: String,
    pub comment2: String,
    pub remixer: String,
    pub producer: String,
    pub mix: String,
    pub catalog_no: String,
    pub release_date: String,
    pub key_text: String,
    pub musical_key: Option<i64>,
    pub bpm: Option<f64>,
    pub grid_anchor_s: Option<f64>,
    pub grid_map: Option<String>,
    pub duration_s: Option<f64>,
    pub rating: i64,
    pub color: i64,
    pub lufs: Option<f64>,
    pub analyzed: i64,
    /// The audio file's size in KiB, when the computer knows it.
    pub filesize_kib: Option<i64>,
    /// Where the file sits inside the sender's outermost music folder
    /// (`Techno/2024/track.mp3`), else its name; empty from an earlier
    /// version. The receiver cleans it (`received::safe_place`).
    pub place: String,
}

impl RemoteTrack {
    fn values(&self) -> Vec<Sql> {
        let text = |s: &str| Sql::Text(s.to_string());
        let int = |v: Option<i64>| v.map_or(Sql::Null, Sql::Integer);
        let real = |v: Option<f64>| v.map_or(Sql::Null, Sql::Real);
        vec![
            text(&self.title),
            text(&self.artist),
            text(&self.album),
            text(&self.genre),
            text(&self.label),
            text(&self.comment),
            text(&self.comment2),
            text(&self.remixer),
            text(&self.producer),
            text(&self.mix),
            text(&self.catalog_no),
            text(&self.release_date),
            text(&self.key_text),
            int(self.musical_key),
            real(self.bpm),
            real(self.grid_anchor_s),
            self.grid_map.as_deref().map_or(Sql::Null, text),
            real(self.duration_s),
            Sql::Integer(self.rating),
            Sql::Integer(self.color),
            real(self.lufs),
            Sql::Integer(self.analyzed),
            int(self.filesize_kib),
            text(&self.place),
        ]
    }

    /// Reads `uid` then the shared columns, from `offset`.
    fn from_row(r: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Self> {
        let at = |i: usize| offset + i;
        Ok(Self {
            uid: r.get(at(0))?,
            title: r.get(at(1))?,
            artist: r.get(at(2))?,
            album: r.get(at(3))?,
            genre: r.get(at(4))?,
            label: r.get(at(5))?,
            comment: r.get(at(6))?,
            comment2: r.get(at(7))?,
            remixer: r.get(at(8))?,
            producer: r.get(at(9))?,
            mix: r.get(at(10))?,
            catalog_no: r.get(at(11))?,
            release_date: r.get(at(12))?,
            key_text: r.get(at(13))?,
            musical_key: r.get(at(14))?,
            bpm: r.get(at(15))?,
            grid_anchor_s: r.get(at(16))?,
            grid_map: r.get(at(17))?,
            duration_s: r.get(at(18))?,
            rating: r.get(at(19))?,
            color: r.get(at(20))?,
            lufs: r.get(at(21))?,
            analyzed: r.get(at(22))?,
            filesize_kib: r.get(at(23))?,
            place: r.get(at(24))?,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteCue {
    pub track_uid: String,
    pub position: i64,
    pub kind: i64,
    pub name: String,
    pub start_s: f64,
    pub len_s: f64,
    pub hotcue: i64,
    pub display_order: i64,
    pub repeats: i64,
    pub color: Option<String>,
}

/// A folder or a playlist. `key` is the list's uuid, or `n<id>` for a folder
/// (folders have no uuid); `parent_key` names its folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteNode {
    pub key: String,
    pub parent_key: Option<String>,
    pub position: i64,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteEntry {
    pub node_key: String,
    pub position: i64,
    pub track_uid: String,
}

/// One batch of rows and the cursor to continue from. An empty `rows` with
/// the same cursor means the table is finished.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportBatch {
    pub rows: Vec<Value>,
    pub next: i64,
}

/// A remote track and the local one with the same uid, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteListing {
    pub row: i64,
    pub track: RemoteTrack,
    pub local_id: Option<i64>,
}

/// How many rows of a table arrived, and how many a reader skipped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Imported {
    pub stored: usize,
    pub skipped: usize,
}

fn to_values<T: Serialize>(rows: Vec<T>) -> Vec<Value> {
    rows.into_iter()
        .filter_map(|r| serde_json::to_value(r).ok())
        .collect()
}

impl Library {
    /// Up to `limit` rows of `table` after `after` (the cursor of the last
    /// batch; 0 to start).
    pub fn export_batch(&self, table: Table, after: i64, limit: usize) -> Result<ExportBatch> {
        self.export_in(table, after, limit, None, &Roots::default())
    }

    /// The same, for a guest: only what `scope` holds (see `shared_scope`).
    /// The folders are left out and the playlists are listed flat, a smart
    /// list's members never go, and nothing outside the scope is read.
    pub fn export_shared(
        &self,
        table: Table,
        after: i64,
        limit: usize,
        scope: &Scope,
    ) -> Result<ExportBatch> {
        self.export_in(table, after, limit, Some(scope), &Roots::default())
    }

    /// Either of the above, each track with its place inside `roots` (a
    /// track outside them gives its file name); without roots no track
    /// gives one.
    pub fn export_in(
        &self,
        table: Table,
        after: i64,
        limit: usize,
        scope: Option<&Scope>,
        roots: &Roots,
    ) -> Result<ExportBatch> {
        let limit = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
        let (cursors, rows) = match table {
            Table::Tracks => self.sync_tracks(after, limit, scope, roots)?,
            Table::Cues => self.sync_cues(after, limit, scope)?,
            Table::Playlists => self.sync_nodes(after, limit, scope)?,
            Table::Entries => self.sync_entries(after, limit, scope)?,
            Table::Smart if scope.is_some() => (Vec::new(), Vec::new()),
            Table::Smart => self.sync_smart(after, limit)?,
        };
        Ok(ExportBatch {
            next: cursors.last().copied().unwrap_or(after),
            rows,
        })
    }

    fn sync_tracks(
        &self,
        after: i64,
        limit: i64,
        scope: Option<&Scope>,
        roots: &Roots,
    ) -> Result<(Vec<i64>, Vec<Value>)> {
        let sql = format!(
            "SELECT id, uid, {} FROM tracks WHERE id > ?1 AND uid IS NOT NULL{} ORDER BY id LIMIT ?2",
            local_track_column_names(),
            scope.map_or_else(String::new, |s| format!(
                " AND id IN {}",
                in_list(&s.tracks)
            ))
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![after, limit], |r| {
            let mut track = RemoteTrack::from_row(r, 1)?;
            // Read from the path: the path itself never travels.
            track.place = if roots.is_empty() {
                String::new()
            } else {
                crate::received::place_of(&track.place, &roots.music, roots.received.as_deref())
            };
            Ok((r.get::<_, i64>(0)?, track))
        })?;
        let (ids, tracks): (Vec<_>, Vec<_>) = rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .unzip();
        Ok((ids, to_values(tracks)))
    }

    fn sync_cues(
        &self,
        after: i64,
        limit: i64,
        scope: Option<&Scope>,
    ) -> Result<(Vec<i64>, Vec<Value>)> {
        // The beat grid cue (a grid marker without a hot cue number) is
        // rebuilt from the track's bpm and anchor, so it does not travel.
        let mut stmt = self.conn.prepare(&format!(
            "SELECT c.rowid, t.uid, c.position, c.kind, c.name, c.start_s, c.len_s, c.hotcue, \
             c.display_order, c.repeats, c.color FROM cues c JOIN tracks t ON t.id = c.track_id \
             WHERE c.rowid > ?1 AND t.uid IS NOT NULL AND NOT (c.kind = 4 AND c.hotcue < 0){} \
             ORDER BY c.rowid LIMIT ?2",
            scope.map_or_else(String::new, |s| format!(
                " AND c.track_id IN {}",
                in_list(&s.tracks)
            ))
        ))?;
        let rows = stmt.query_map(params![after, limit], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                RemoteCue {
                    track_uid: r.get(1)?,
                    position: r.get(2)?,
                    kind: r.get(3)?,
                    name: r.get(4)?,
                    start_s: r.get(5)?,
                    len_s: r.get(6)?,
                    hotcue: r.get(7)?,
                    display_order: r.get(8)?,
                    repeats: r.get(9)?,
                    color: r.get(10)?,
                },
            ))
        })?;
        let (ids, cues): (Vec<_>, Vec<_>) = rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .unzip();
        Ok((ids, to_values(cues)))
    }

    fn sync_nodes(
        &self,
        after: i64,
        limit: i64,
        scope: Option<&Scope>,
    ) -> Result<(Vec<i64>, Vec<Value>)> {
        // A smart list's query is about this library and stays home, but the
        // list itself goes (kind `smartlist`) with its members as they are
        // now (`sync_smart`), so the tablet shows it as a list of tracks.
        // A guest gets its playlists without the folders around them.
        let (parent, only) = scope.map_or_else(
            || ("COALESCE(p.uuid, 'n' || p.id)", String::new()),
            |s| ("NULL", format!(" AND n.id IN {}", in_list(&s.nodes))),
        );
        let mut stmt = self.conn.prepare(&format!(
            "SELECT n.id, COALESCE(n.uuid, 'n' || n.id), {parent}, \
             n.position, n.kind, n.name FROM nodes n LEFT JOIN nodes p ON p.id = n.parent \
             WHERE n.id > ?1{only} ORDER BY n.id LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![after, limit], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                RemoteNode {
                    key: r.get(1)?,
                    parent_key: r.get(2)?,
                    position: r.get(3)?,
                    kind: r.get(4)?,
                    name: r.get(5)?,
                },
            ))
        })?;
        let (ids, nodes): (Vec<_>, Vec<_>) = rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .unzip();
        Ok((ids, to_values(nodes)))
    }

    fn sync_entries(
        &self,
        after: i64,
        limit: i64,
        scope: Option<&Scope>,
    ) -> Result<(Vec<i64>, Vec<Value>)> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT e.rowid, COALESCE(n.uuid, 'n' || n.id), e.position, t.uid \
             FROM playlist_entries e JOIN nodes n ON n.id = e.node_id \
             JOIN tracks t ON t.id = e.track_id \
             WHERE e.rowid > ?1 AND t.uid IS NOT NULL AND n.kind != 'smartlist'{} \
             ORDER BY e.rowid LIMIT ?2",
            scope.map_or_else(String::new, |s| format!(
                " AND e.node_id IN {}",
                in_list(&s.nodes)
            ))
        ))?;
        let rows = stmt.query_map(params![after, limit], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                RemoteEntry {
                    node_key: r.get(1)?,
                    position: r.get(2)?,
                    track_uid: r.get(3)?,
                },
            ))
        })?;
        let (ids, entries): (Vec<_>, Vec<_>) = rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .unzip();
        Ok((ids, to_values(entries)))
    }

    /// The members of the smart lists, one list after the other, as they
    /// are now (a rule about "played in this session" or the master deck is
    /// worked out without them). The cursor is `list id * SMART_STRIDE +
    /// the members given so far`, so a list of any size goes in several
    /// batches and a cut connection resumes inside it. A list with no member
    /// that has an identity gives no rows. Only tracks with a uid go.
    fn sync_smart(&self, after: i64, limit: i64) -> Result<(Vec<i64>, Vec<Value>)> {
        let from_list = after.max(0) / SMART_STRIDE;
        let offset = usize::try_from(after.max(0) % SMART_STRIDE).unwrap_or(0);
        let lists: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, COALESCE(uuid, 'n' || id) FROM nodes \
                 WHERE kind = 'smartlist' AND id >= ?1 ORDER BY id",
            )?;
            stmt.query_map([from_list], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let cx = crate::smart::Context::default();
        let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
        for (id, key) in lists {
            let start = if id == from_list { offset } else { 0 };
            let members = self.node_tracks_in(id, &cx).unwrap_or_default();
            let mut uid_of = self.conn.prepare("SELECT uid FROM tracks WHERE id = ?1")?;
            let uids: Vec<String> = members
                .into_iter()
                .filter_map(|t| {
                    uid_of
                        .query_row([t], |r| r.get::<_, Option<String>>(0))
                        .ok()
                        .flatten()
                })
                .collect();
            if start >= uids.len() {
                continue;
            }
            let end = (start + wanted).min(uids.len());
            let rows: Vec<RemoteEntry> = uids[start..end]
                .iter()
                .enumerate()
                .map(|(i, uid)| RemoteEntry {
                    node_key: key.clone(),
                    position: i64::try_from(start + i).unwrap_or(i64::MAX),
                    track_uid: uid.clone(),
                })
                .collect();
            let next = if end >= uids.len() {
                (id + 1) * SMART_STRIDE
            } else {
                id * SMART_STRIDE + i64::try_from(end).unwrap_or(0)
            };
            return Ok((vec![next], to_values(rows)));
        }
        Ok((Vec::new(), Vec::new()))
    }

    /// The ids of up to `limit` tracks that have no identity yet, after
    /// `after`. Hashing a file is slow: a caller works these off in the
    /// background with `track_uid(id)` (which stores the result), then the
    /// next pull carries them.
    pub fn tracks_missing_uid(&self, after: i64, limit: usize) -> Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM tracks WHERE id > ?1 AND uid IS NULL ORDER BY id LIMIT ?2")?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let ids = stmt.query_map(params![after, limit], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// How many tracks have an identity, and how many there are.
    pub fn uid_coverage(&self) -> Result<(usize, usize)> {
        let (with, total): (i64, i64) =
            self.conn
                .query_row("SELECT COUNT(uid), COUNT(*) FROM tracks", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
        Ok((
            usize::try_from(with).unwrap_or(0),
            usize::try_from(total).unwrap_or(0),
        ))
    }

    /// Starts (or restarts) taking in `device`'s data. `fresh` drops what an
    /// earlier pull stored, for a pull from the beginning; a resumed pull
    /// passes `false` and goes on from `remote_cursors`.
    pub fn remote_begin(&mut self, device: &str, name: &str, fresh: bool) -> Result<()> {
        let tx = self.conn.transaction()?;
        if fresh {
            delete_device(&tx, device)?;
        }
        tx.execute(
            "INSERT INTO remote_devices (device, name, complete) VALUES (?1, ?2, 0) \
             ON CONFLICT(device) DO UPDATE SET name = ?2, complete = 0",
            params![device, name],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The cursor of each table taken in so far (a table not listed starts at 0).
    pub fn remote_cursors(&self, device: &str) -> Result<BTreeMap<String, i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT tbl, cursor FROM remote_cursors WHERE device = ?1")?;
        let rows = stmt.query_map([device], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Stores one batch and its cursor in a single transaction, so a cut
    /// connection never leaves rows without their cursor (or the reverse).
    /// A row that cannot be read (a missing identity, a wrong type) is
    /// skipped and counted; fields it does not know are ignored.
    pub fn remote_import_batch(
        &mut self,
        device: &str,
        table: Table,
        rows: &[Value],
        next: i64,
    ) -> Result<Imported> {
        let tx = self.conn.transaction()?;
        let mut done = Imported::default();
        for row in rows {
            if store_row(&tx, device, table, row)? {
                done.stored += 1;
            } else {
                done.skipped += 1;
            }
        }
        tx.execute(
            "INSERT INTO remote_cursors (device, tbl, cursor) VALUES (?1, ?2, ?3) \
             ON CONFLICT(device, tbl) DO UPDATE SET cursor = ?3",
            params![device, table.as_str(), next],
        )?;
        tx.commit()?;
        Ok(done)
    }

    /// Marks `device`'s pull as complete.
    pub fn remote_finish(&mut self, device: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE remote_devices SET complete = 1 WHERE device = ?1",
            [device],
        )?;
        Ok(())
    }

    /// Drops everything taken from `device` ("forget this device").
    pub fn remote_forget(&mut self, device: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        delete_device(&tx, device)?;
        tx.execute("DELETE FROM remote_devices WHERE device = ?1", [device])?;
        // The playlists kept on this device go with the computer (a new pull
        // keeps them: `delete_device` does not touch this table).
        tx.execute("DELETE FROM remote_keep WHERE device = ?1", [device])?;
        tx.commit()?;
        Ok(())
    }

    /// The devices taken in from: id, name, and whether the last pull finished.
    pub fn remote_devices(&self) -> Result<Vec<(String, String, bool)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT device, name, complete FROM remote_devices ORDER BY name, device")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Up to `limit` of `device`'s tracks after the row number `after`,
    /// each with the local track of the same uid when there is one.
    pub fn remote_tracks(
        &self,
        device: &str,
        after: i64,
        limit: usize,
    ) -> Result<Vec<RemoteListing>> {
        let sql = format!(
            "SELECT r.rowid, r.uid, {}, (SELECT id FROM tracks t WHERE t.uid = r.uid ORDER BY id LIMIT 1) \
             FROM remote_tracks r WHERE r.device = ?1 AND r.rowid > ?2 ORDER BY r.rowid LIMIT ?3",
            track_column_names()
                .split(", ")
                .map(|c| format!("r.{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![device, after, limit], |r| {
            Ok(RemoteListing {
                row: r.get(0)?,
                track: RemoteTrack::from_row(r, 1)?,
                local_id: r.get(1 + 1 + TRACK_COLUMNS.len())?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The listings of the tracks of `device` with these uids, in the order
    /// asked (a uid the device does not have is left out; a uid asked twice
    /// is listed twice, as a playlist can hold a track twice).
    pub fn remote_tracks_of(&self, device: &str, uids: &[String]) -> Result<Vec<RemoteListing>> {
        let columns = track_column_names()
            .split(", ")
            .map(|c| format!("r.{c}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut found: std::collections::HashMap<String, RemoteListing> =
            std::collections::HashMap::new();
        for chunk in uids.chunks(400) {
            let marks = (0..chunk.len())
                .map(|i| format!("?{}", i + 2))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT r.rowid, r.uid, {columns}, \
                 (SELECT id FROM tracks t WHERE t.uid = r.uid ORDER BY id LIMIT 1) \
                 FROM remote_tracks r WHERE r.device = ?1 AND r.uid IN ({marks})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let args = std::iter::once(Sql::Text(device.to_string()))
                .chain(chunk.iter().map(|u| Sql::Text(u.clone())));
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok(RemoteListing {
                    row: r.get(0)?,
                    track: RemoteTrack::from_row(r, 1)?,
                    local_id: r.get(1 + 1 + TRACK_COLUMNS.len())?,
                })
            })?;
            for listing in rows {
                let listing = listing?;
                found.insert(listing.track.uid.clone(), listing);
            }
        }
        Ok(uids.iter().filter_map(|u| found.get(u).cloned()).collect())
    }

    /// `device`'s cues of the track with this uid, in order.
    pub fn remote_cues(&self, device: &str, track_uid: &str) -> Result<Vec<RemoteCue>> {
        let mut stmt = self.conn.prepare(
            "SELECT position, kind, name, start_s, len_s, hotcue, display_order, repeats, color \
             FROM remote_cues WHERE device = ?1 AND track_uid = ?2 ORDER BY position, rowid",
        )?;
        let rows = stmt.query_map(params![device, track_uid], |r| {
            Ok(RemoteCue {
                track_uid: track_uid.to_string(),
                position: r.get(0)?,
                kind: r.get(1)?,
                name: r.get(2)?,
                start_s: r.get(3)?,
                len_s: r.get(4)?,
                hotcue: r.get(5)?,
                display_order: r.get(6)?,
                repeats: r.get(7)?,
                color: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `device`'s folders and playlists, folders first by position.
    pub fn remote_playlists(&self, device: &str) -> Result<Vec<RemoteNode>> {
        let mut stmt = self.conn.prepare(
            "SELECT key, parent_key, position, kind, name FROM remote_playlists \
             WHERE device = ?1 ORDER BY parent_key IS NOT NULL, parent_key, position",
        )?;
        let rows = stmt.query_map([device], |r| {
            Ok(RemoteNode {
                key: r.get(0)?,
                parent_key: r.get(1)?,
                position: r.get(2)?,
                kind: r.get(3)?,
                name: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The track uids of one remote playlist, in order.
    pub fn remote_playlist_uids(&self, device: &str, node_key: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT track_uid FROM remote_entries WHERE device = ?1 AND node_key = ?2 \
             ORDER BY position, rowid",
        )?;
        let rows = stmt.query_map(params![device, node_key], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many tracks of `device` have a local track with the same uid, and
    /// how many it has in all.
    pub fn remote_match_counts(&self, device: &str) -> Result<(usize, usize)> {
        let (matched, total): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(DISTINCT CASE WHEN EXISTS (SELECT 1 FROM tracks t WHERE t.uid = r.uid) \
             THEN r.uid END), COUNT(*) FROM remote_tracks r WHERE r.device = ?1",
            [device],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((
            usize::try_from(matched).unwrap_or(0),
            usize::try_from(total).unwrap_or(0),
        ))
    }

    /// Whether `device`'s last pull finished; `None` for an unknown device.
    pub fn remote_complete(&self, device: &str) -> Result<Option<bool>> {
        Ok(self
            .conn
            .query_row(
                "SELECT complete FROM remote_devices WHERE device = ?1",
                [device],
                |r| Ok(r.get::<_, i64>(0)? != 0),
            )
            .optional()?)
    }
}

fn delete_device(conn: &Connection, device: &str) -> Result<()> {
    for table in [
        "remote_tracks",
        "remote_cues",
        "remote_playlists",
        "remote_entries",
        "remote_cursors",
    ] {
        conn.execute(&format!("DELETE FROM {table} WHERE device = ?1"), [device])?;
    }
    Ok(())
}

/// Stores one row; `false` when it cannot be read.
fn store_row(conn: &Connection, device: &str, table: Table, row: &Value) -> Result<bool> {
    match table {
        Table::Tracks => {
            let Ok(t) = serde_json::from_value::<RemoteTrack>(row.clone()) else {
                return Ok(false);
            };
            if t.uid.is_empty() {
                return Ok(false);
            }
            let names = track_column_names();
            let marks = (3..3 + TRACK_COLUMNS.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut values = vec![Sql::Text(device.to_string()), Sql::Text(t.uid.clone())];
            values.extend(t.values());
            conn.execute(
                &format!("INSERT OR REPLACE INTO remote_tracks (device, uid, {names}) VALUES (?1, ?2, {marks})"),
                params_from_iter(values),
            )?;
        }
        Table::Cues => {
            let Ok(c) = serde_json::from_value::<RemoteCue>(row.clone()) else {
                return Ok(false);
            };
            if c.track_uid.is_empty() {
                return Ok(false);
            }
            conn.execute(
                "INSERT INTO remote_cues (device, track_uid, position, kind, name, start_s, len_s, \
                 hotcue, display_order, repeats, color) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    device,
                    c.track_uid,
                    c.position,
                    c.kind,
                    c.name,
                    c.start_s,
                    c.len_s,
                    c.hotcue,
                    c.display_order,
                    c.repeats,
                    c.color
                ],
            )?;
        }
        Table::Playlists => {
            let Ok(n) = serde_json::from_value::<RemoteNode>(row.clone()) else {
                return Ok(false);
            };
            if n.key.is_empty() {
                return Ok(false);
            }
            conn.execute(
                "INSERT OR REPLACE INTO remote_playlists (device, key, parent_key, position, kind, name) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![device, n.key, n.parent_key, n.position, n.kind, n.name],
            )?;
        }
        Table::Entries | Table::Smart => {
            let Ok(e) = serde_json::from_value::<RemoteEntry>(row.clone()) else {
                return Ok(false);
            };
            if e.node_key.is_empty() || e.track_uid.is_empty() {
                return Ok(false);
            }
            conn.execute(
                "INSERT INTO remote_entries (device, node_key, position, track_uid) VALUES (?1, ?2, ?3, ?4)",
                params![device, e.node_key, e.position, e.track_uid],
            )?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{CuePoint, FileFacts, NodeKind};

    fn library_with(count: usize) -> (Library, Vec<i64>) {
        let mut lib = Library::open_in_memory().unwrap();
        let files = (0..count)
            .map(|i| {
                (
                    PathBuf::from(format!("/secret/music/Artist {i} - Title {i}.mp3")),
                    FileFacts::default(),
                )
            })
            .collect();
        let ids: Vec<i64> = lib
            .add_read_files(files)
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
        (lib, ids)
    }

    fn give_uids(lib: &mut Library, ids: &[i64]) {
        for &id in ids {
            let n = u32::try_from(id).unwrap();
            assert!(
                lib.set_track_uid(id, &crate::storage::hash_text([n, 1, 2, 3]))
                    .unwrap()
            );
            assert!(lib.track_uid(id).unwrap().is_some());
        }
    }

    #[test]
    fn only_tracks_with_a_uid_are_exported_and_never_a_path() {
        let (mut lib, ids) = library_with(5);
        give_uids(&mut lib, &ids[..3]);
        assert_eq!(lib.uid_coverage().unwrap(), (3, 5));
        assert_eq!(lib.tracks_missing_uid(0, 10).unwrap(), vec![ids[3], ids[4]]);
        let batch = lib.export_batch(Table::Tracks, 0, 100).unwrap();
        assert_eq!(batch.rows.len(), 3);
        assert_eq!(batch.next, ids[2]);
        let text = serde_json::to_string(&batch.rows).unwrap();
        assert!(!text.contains("secret") && !text.contains(".mp3") && !text.contains("path"));
    }

    #[test]
    fn a_track_travels_with_its_place_inside_the_roots_and_lands_with_it() {
        let (mut lib, ids) = library_with(2);
        give_uids(&mut lib, &ids);
        let first = lib.track(ids[0]).unwrap().unwrap().path;
        let folder = std::path::Path::new(&first).parent().unwrap().to_path_buf();
        let roots = Roots {
            music: vec![folder.parent().unwrap().to_path_buf()],
            received: None,
        };
        let batch = lib.export_in(Table::Tracks, 0, 100, None, &roots).unwrap();
        let track: RemoteTrack = serde_json::from_value(batch.rows[0].clone()).unwrap();
        let inside = std::path::Path::new(&first)
            .strip_prefix(folder.parent().unwrap())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        assert_eq!(track.place, inside);
        let mut pad = Library::open_in_memory().unwrap();
        pad.remote_begin("mac", "Mac", true).unwrap();
        let stored = pad
            .remote_import_batch("mac", Table::Tracks, &batch.rows, batch.next)
            .unwrap();
        assert_eq!(stored.stored, 2);
        let listed = pad
            .remote_tracks_of("mac", std::slice::from_ref(&track.uid))
            .unwrap();
        assert_eq!(listed[0].track.place, inside);
        // An earlier sender's row has no place.
        let mut old = batch.rows[1].clone();
        old.as_object_mut().unwrap().remove("place");
        let earlier: RemoteTrack = serde_json::from_value(old).unwrap();
        assert_eq!(earlier.place, "");
    }

    #[test]
    fn batches_continue_from_the_cursor() {
        let (mut lib, ids) = library_with(7);
        give_uids(&mut lib, &ids);
        let mut seen = 0;
        let mut cursor = 0;
        loop {
            let b = lib.export_batch(Table::Tracks, cursor, 3).unwrap();
            if b.rows.is_empty() {
                break;
            }
            seen += b.rows.len();
            cursor = b.next;
        }
        assert_eq!(seen, 7);
    }

    #[test]
    fn a_round_trip_lands_in_the_remote_tables_and_matches_by_uid() {
        let (mut mac, ids) = library_with(4);
        give_uids(&mut mac, &ids);
        mac.set_rating(ids[0], 4).unwrap();
        let hot = CuePoint {
            kind: CuePoint::LOAD,
            name: "Drop".into(),
            start_s: 12.5,
            len_s: 0.0,
            hotcue: Some(1),
            display_order: 0,
            repeats: -1,
            color: None,
        };
        mac.save_cues(ids[0], &[hot]).unwrap();
        let folder = mac
            .create_node(None, NodeKind::Folder, "Sets", None)
            .unwrap();
        let list = mac
            .create_node(Some(folder), NodeKind::Playlist, "Warm up", None)
            .unwrap();
        mac.add_to_playlist(list, &[ids[1], ids[0]]).unwrap();

        // The tablet owns one of the same files (same uid) and four others.
        let (mut pad, pad_ids) = library_with(1);
        let shared = crate::storage::hash_text([u32::try_from(ids[0]).unwrap(), 1, 2, 3]);
        assert!(pad.set_track_uid(pad_ids[0], &shared).unwrap());

        pad.remote_begin("mac", "Studio Mac", true).unwrap();
        for table in Table::ALL {
            let mut cursor = 0;
            loop {
                let b = mac.export_batch(table, cursor, 2).unwrap();
                if b.rows.is_empty() {
                    break;
                }
                pad.remote_import_batch("mac", table, &b.rows, b.next)
                    .unwrap();
                cursor = b.next;
            }
        }
        pad.remote_finish("mac").unwrap();

        assert_eq!(pad.remote_complete("mac").unwrap(), Some(true));
        assert_eq!(pad.remote_match_counts("mac").unwrap(), (1, 4));
        let listing = pad.remote_tracks("mac", 0, 100).unwrap();
        assert_eq!(listing.len(), 4);
        let (first_uid, last_uid) = (listing[0].track.uid.clone(), listing[3].track.uid.clone());
        let asked = [
            last_uid.clone(),
            "unknown".to_string(),
            first_uid.clone(),
            last_uid.clone(),
        ];
        let ordered = pad.remote_tracks_of("mac", &asked).unwrap();
        let got: Vec<_> = ordered.iter().map(|l| l.track.uid.clone()).collect();
        assert_eq!(
            got,
            vec![last_uid.clone(), first_uid, last_uid],
            "in the order asked, a repeat listed twice"
        );
        assert_eq!(listing.iter().filter(|l| l.local_id.is_some()).count(), 1);
        let first = listing.iter().find(|l| l.local_id.is_some()).unwrap();
        assert_eq!(first.track.rating, 4);
        assert_eq!(
            pad.remote_cues("mac", &first.track.uid).unwrap()[0].name,
            "Drop"
        );
        let nodes = pad.remote_playlists("mac").unwrap();
        assert_eq!(nodes.len(), 2);
        let playlist = nodes.iter().find(|n| n.kind == "playlist").unwrap();
        assert_eq!(
            pad.remote_playlist_uids("mac", &playlist.key)
                .unwrap()
                .len(),
            2
        );
        // Nothing local changed: the tablet still has its one track, no cues.
        assert_eq!(pad.tracks().unwrap().len(), 1);
        assert_eq!(pad.cues(pad_ids[0]).unwrap(), Vec::new());

        pad.remote_forget("mac").unwrap();
        assert_eq!(pad.remote_match_counts("mac").unwrap(), (0, 0));
        assert_eq!(pad.remote_devices().unwrap(), Vec::new());
    }

    /// Pulls everything of `mac` into `pad` under the id "mac", with batches
    /// of `rows`.
    fn pull_all(mac: &Library, pad: &mut Library, rows: usize) {
        pad.remote_begin("mac", "Studio Mac", true).unwrap();
        for table in Table::ALL {
            let mut cursor = 0;
            loop {
                let b = mac.export_batch(table, cursor, rows).unwrap();
                if b.rows.is_empty() {
                    break;
                }
                pad.remote_import_batch("mac", table, &b.rows, b.next)
                    .unwrap();
                cursor = b.next;
            }
        }
        pad.remote_finish("mac").unwrap();
    }

    #[test]
    fn a_smart_list_goes_as_its_members_and_resumes_inside_a_long_list() {
        let (mut mac, ids) = library_with(7);
        give_uids(&mut mac, &ids);
        for (i, &id) in ids.iter().enumerate() {
            mac.set_rating(id, if i < 5 { 204 } else { 51 }).unwrap();
        }
        let good = mac
            .create_node(None, NodeKind::Smartlist, "Good", Some("$RATING >= 4"))
            .unwrap();
        let none = mac
            .create_node(None, NodeKind::Smartlist, "Nothing", Some("$RATING >= 6"))
            .unwrap();
        let all = mac
            .create_node(None, NodeKind::Smartlist, "All", Some("$RATING >= 0"))
            .unwrap();
        assert!(good < none && none < all);

        // Batches of two: "Good" (5 members) takes three, "Nothing" none,
        // "All" (7 members) four.
        let (mut pad, _) = library_with(0);
        pull_all(&mac, &mut pad, 2);
        let nodes = pad.remote_playlists("mac").unwrap();
        let kinds: Vec<_> = nodes
            .iter()
            .map(|n| (n.name.as_str(), n.kind.as_str()))
            .collect();
        assert!(kinds.contains(&("Good", "smartlist")), "{kinds:?}");
        let members = |name: &str| {
            let key = &nodes.iter().find(|n| n.name == name).unwrap().key;
            pad.remote_playlist_uids("mac", key).unwrap()
        };
        assert_eq!(members("Good").len(), 5);
        assert_eq!(members("Nothing").len(), 0);
        let all_members = members("All");
        assert_eq!(all_members.len(), 7);
        let distinct: std::collections::HashSet<_> = all_members.iter().collect();
        assert_eq!(distinct.len(), 7, "each member once");

        // A cut after the first batch of a list resumes from its cursor.
        let first = mac.export_batch(Table::Smart, 0, 2).unwrap();
        assert_eq!(first.rows.len(), 2);
        let rest = mac.export_batch(Table::Smart, first.next, 2).unwrap();
        assert_eq!(rest.rows.len(), 2);
        assert_ne!(first.rows, rest.rows);
    }

    #[test]
    fn unreadable_rows_are_skipped_and_unknown_fields_ignored() {
        let (mut pad, _) = library_with(0);
        pad.remote_begin("d", "D", true).unwrap();
        let rows = vec![
            serde_json::json!({"uid": "a", "title": "T", "future_field": 7}),
            serde_json::json!({"title": "no uid"}),
            serde_json::json!({"uid": "b", "rating": "not a number"}),
        ];
        let done = pad
            .remote_import_batch("d", Table::Tracks, &rows, 3)
            .unwrap();
        assert_eq!(
            done,
            Imported {
                stored: 1,
                skipped: 2
            }
        );
        assert_eq!(pad.remote_cursors("d").unwrap()["tracks"], 3);
    }

    #[test]
    fn a_fresh_begin_drops_the_earlier_pull_and_a_resume_keeps_it() {
        let (mut pad, _) = library_with(0);
        pad.remote_begin("d", "D", true).unwrap();
        let rows = vec![serde_json::json!({"uid": "a"})];
        pad.remote_import_batch("d", Table::Tracks, &rows, 1)
            .unwrap();
        pad.remote_begin("d", "D", false).unwrap();
        assert_eq!(pad.remote_match_counts("d").unwrap().1, 1);
        pad.remote_begin("d", "D", true).unwrap();
        assert_eq!(pad.remote_match_counts("d").unwrap().1, 0);
        assert!(pad.remote_cursors("d").unwrap().is_empty());
    }

    #[test]
    fn the_tables_migrate_an_older_file() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('remote_tracks')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2 + 24);
    }
}
