//! Everything the library holds about a track, as one value that can be
//! written beside a deleted file and turned back into the same track: its
//! row, its cues, grid, marks and measures, its places in the playlists, its
//! plays and the sample cells it filled.
//!
//! The rows are read and written by their columns' names, so a value kept by
//! one version is read by another: a column that is gone is left out, a new
//! one gets its default.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::{Library, Result, nml_io, paths, sync_access};

#[cfg(test)]
mod tests;

/// The tables whose rows belong to one track and to nothing else.
const OWN_TABLES: [&str; 12] = [
    "cues",
    "sound_vectors",
    "grid_versions",
    "automatic_cues",
    "automatic_cue_grids",
    "section_cue_slots",
    "received_files",
    "received_tracks",
    "track_measures",
    "retag_lookups",
    "retag_catalogue",
    "uid_aliases",
];

/// What a track is in without owning it: the table of the entries, the
/// column that says which holder an entry is in, the holders' table and the
/// column that tells a holder from another one given the same id later.
struct Held {
    entries: &'static str,
    holder: &'static str,
    holders: &'static str,
    known_by: &'static str,
}

const PLAYLISTS: Held = Held {
    entries: "playlist_entries",
    holder: "node_id",
    holders: "nodes",
    known_by: "COALESCE(h.uuid, h.name)",
};

const HISTORIES: Held = Held {
    entries: "history_entries",
    holder: "session_id",
    holders: "history_sessions",
    known_by: "h.name",
};

const SAMPLE_SETS: Held = Held {
    entries: "sample_cells",
    holder: "set_id",
    holders: "sample_sets",
    known_by: "h.title",
};

/// How a stand-in's path starts: a track another device told about, whose
/// file is not here.
const STAND_IN: &str = "fades-sync:";

type Row = BTreeMap<String, Json>;

/// An entry of a playlist, a history or a set of samples.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Place {
    /// What the holder is known by.
    of: String,
    row: Row,
}

/// A track as the library had it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptTrack {
    track: Row,
    /// The rows of [`OWN_TABLES`], by table.
    own: BTreeMap<String, Vec<Row>>,
    playlists: Vec<Place>,
    plays: Vec<Place>,
    cells: Vec<Place>,
}

impl KeptTrack {
    fn text(&self, column: &str) -> &str {
        self.track
            .get(column)
            .and_then(Json::as_str)
            .unwrap_or_default()
    }

    pub fn title(&self) -> &str {
        self.text("title")
    }

    pub fn artist(&self) -> &str {
        self.text("artist")
    }

    /// The identity the track had; empty when none was worked out.
    pub fn uid(&self) -> &str {
        self.text("uid")
    }

    /// Where its file was.
    pub fn path(&self) -> &str {
        self.text("path")
    }

    /// The same track without its places in playlists, histories and sample
    /// sets: for a duplicate, whose places went to the copy that was kept.
    #[must_use]
    pub fn without_places(self) -> Self {
        Self {
            track: self.track,
            own: self.own,
            ..Self::default()
        }
    }
}

impl Library {
    /// Everything the library holds about track `id`; none when it has no
    /// such track.
    pub fn keep_track(&self, id: i64) -> Result<Option<KeptTrack>> {
        let conn = &self.conn;
        let Some(track) = rows(conn, "SELECT * FROM tracks WHERE id = ?1", id)?.pop() else {
            return Ok(None);
        };
        let mut own = BTreeMap::new();
        for table in OWN_TABLES {
            let found = rows(
                conn,
                &format!("SELECT * FROM {table} WHERE track_id = ?1 ORDER BY rowid"),
                id,
            )?;
            if !found.is_empty() {
                own.insert(table.to_owned(), found);
            }
        }
        Ok(Some(KeptTrack {
            track,
            own,
            playlists: places(conn, &PLAYLISTS, id)?,
            plays: places(conn, &HISTORIES, id)?,
            cells: places(conn, &SAMPLE_SETS, id)?,
        }))
    }

    /// Puts a kept track back, with its file at `path`, and gives its id.
    ///
    /// A row that is still there for it (the one at `path`, or the stand-in
    /// another device's records left) is the track: it gets the file and
    /// only the places it lacks. A playlist, a history or a sample set that
    /// is gone meanwhile stays gone.
    pub fn bring_back(&mut self, kept: &KeptTrack, path: &Path) -> Result<i64> {
        let path = paths::canonical(&path.to_string_lossy(), &paths::startup_volume());
        let tx = self.conn.transaction()?;
        let id = match standing(&tx, kept, &path)? {
            Some(id) => id,
            None => insert_track(&tx, kept, &path)?,
        };
        put_in_places(&tx, kept, id, &BTreeSet::new())?;
        tx.commit()?;
        Ok(id)
    }

    /// [`Self::bring_back`] for a file that turned up by itself with the
    /// audio of the kept track (`uid`). None, and nothing changes, when the
    /// collection has a track of that file or that audio already: what it
    /// says is newer than what was kept.
    pub fn bring_back_found(
        &mut self,
        kept: &KeptTrack,
        uid: &str,
        path: &Path,
    ) -> Result<Option<i64>> {
        if self.track_by_path(&path.to_string_lossy())?.is_some()
            || lives(&self.conn, [uid, kept.uid()], None)?
        {
            return Ok(None);
        }
        self.bring_back(kept, path).map(Some)
    }

    /// Makes track `id`, just added from its file, the kept track again: the
    /// row keeps its id, its file and the lists it was put in since. False,
    /// and nothing changes, when the track has something of its own already
    /// or the collection has another one of that audio (`uid`).
    pub fn give_back(&mut self, id: i64, kept: &KeptTrack, uid: &str) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let path: Option<String> = tx
            .query_row("SELECT path FROM tracks WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        let Some(path) = path else {
            return Ok(false);
        };
        for table in OWN_TABLES {
            let sql = format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE track_id = ?1)");
            if tx.query_row(&sql, [id], |r| r.get(0))? {
                return Ok(false);
            }
        }
        if lives(&tx, [uid, kept.uid()], Some(id))? {
            return Ok(false);
        }
        let mut row = row_at(kept, &path);
        // What was not known of it is taken from the file.
        row.retain(|_, value| !value.is_null());
        row.remove("path");
        update_track(&tx, id, &row)?;
        insert_own(&tx, kept, id)?;
        let since: BTreeSet<i64> = {
            let mut stmt =
                tx.prepare("SELECT node_id FROM playlist_entries WHERE track_id = ?1")?;
            let nodes = stmt.query_map([id], |r| r.get(0))?;
            nodes.collect::<rusqlite::Result<_>>()?
        };
        put_in_places(&tx, kept, id, &since)?;
        tx.commit()?;
        Ok(true)
    }
}

/// Whether a track with its file, other than `but`, goes by one of `uids`.
fn lives(conn: &Connection, uids: [&str; 2], but: Option<i64>) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM tracks t WHERE t.id IS NOT ?3 AND substr(t.path, 1, ?4) <> ?5 \
         AND ((t.uid <> '' AND t.uid IN (?1, ?2)) OR t.id IN \
         (SELECT track_id FROM uid_aliases WHERE old_uid <> '' AND old_uid IN (?1, ?2))))",
        params![uids[0], uids[1], but, STAND_IN.len() as i64, STAND_IN],
        |r| r.get(0),
    )?)
}

/// The playlists, histories and sample sets it was in, but for the
/// playlists `without`.
fn put_in_places(
    tx: &Transaction<'_>,
    kept: &KeptTrack,
    id: i64,
    without: &BTreeSet<i64>,
) -> Result<()> {
    let key = nml_io::primary_key_of(tx, id)?;
    for place in &kept.playlists {
        let node = holder(tx, &PLAYLISTS, place)?;
        if !node.is_some_and(|node| without.contains(&node)) {
            put_in_playlist(tx, place, id, &key)?;
        }
    }
    for play in &kept.plays {
        put_in_history(tx, play, id)?;
    }
    for cell in &kept.cells {
        fill_cell(tx, cell, id, &key)?;
    }
    Ok(())
}

/// The row that is already this track.
fn standing(tx: &Transaction<'_>, kept: &KeptTrack, path: &str) -> Result<Option<i64>> {
    let here: Option<i64> = tx
        .query_row("SELECT id FROM tracks WHERE path = ?1", [path], |r| {
            r.get(0)
        })
        .optional()?;
    if here.is_some() || kept.text("uid").is_empty() {
        return Ok(here);
    }
    let stand_in: Option<i64> = tx
        .query_row(
            "SELECT id FROM tracks WHERE uid = ?1 AND substr(path, 1, ?2) = ?3 ORDER BY id LIMIT 1",
            params![kept.text("uid"), STAND_IN.len() as i64, STAND_IN],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = stand_in {
        tx.execute(
            "UPDATE tracks SET path = ?2 WHERE id = ?1",
            params![id, path],
        )?;
    }
    Ok(stand_in)
}

/// The kept row for a file at `path`, without its id.
fn row_at(kept: &KeptTrack, path: &str) -> Row {
    let mut row = kept.track.clone();
    row.remove("id");
    if kept.path() != path {
        row.insert("dirty".into(), json!(1));
    }
    row.insert("path".into(), json!(path));
    row
}

fn insert_track(tx: &Transaction<'_>, kept: &KeptTrack, path: &str) -> Result<i64> {
    insert(tx, "tracks", &row_at(kept, path))?;
    let id = tx.query_row("SELECT id FROM tracks WHERE path = ?1", [path], |r| {
        r.get(0)
    })?;
    insert_own(tx, kept, id)?;
    Ok(id)
}

fn insert_own(tx: &Transaction<'_>, kept: &KeptTrack, id: i64) -> Result<()> {
    for (table, rows) in &kept.own {
        // A name out of a file goes into SQL only when it is one of ours.
        let Some(table) = OWN_TABLES.iter().find(|t| **t == table.as_str()) else {
            continue;
        };
        for row in rows {
            insert(tx, table, &with(row, &[("track_id", json!(id))]))?;
        }
    }
    Ok(())
}

/// `row` with `changes` made.
fn with(row: &Row, changes: &[(&str, Json)]) -> Row {
    let mut row = row.clone();
    row.extend(changes.iter().map(|(c, v)| ((*c).to_owned(), v.clone())));
    row
}

/// The holder `place` was in, when it is still the same one.
fn holder(tx: &Transaction<'_>, held: &Held, place: &Place) -> Result<Option<i64>> {
    let Some(was) = place.row.get(held.holder).and_then(Json::as_i64) else {
        return Ok(None);
    };
    let Held {
        holders, known_by, ..
    } = held;
    Ok(tx
        .query_row(
            &format!(
                "SELECT h.id FROM {holders} h WHERE {known_by} = ?1 ORDER BY h.id <> ?2, h.id LIMIT 1"
            ),
            params![place.of, was],
            |r| r.get(0),
        )
        .optional()?)
}

/// At its old position, the entries from there on one further; not when the
/// playlist has the track there already.
fn put_in_playlist(tx: &Transaction<'_>, place: &Place, id: i64, key: &str) -> Result<()> {
    let Some(node) = holder(tx, &PLAYLISTS, place)? else {
        return Ok(());
    };
    let position = place.row.get("position").and_then(Json::as_i64);
    let there: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM playlist_entries WHERE node_id = ?1 AND track_id = ?2 \
         AND position IS ?3)",
        params![node, id, position],
        |r| r.get(0),
    )?;
    if there {
        return Ok(());
    }
    let row = with(
        &place.row,
        &[
            ("node_id", json!(node)),
            ("track_id", json!(id)),
            ("key", json!(key)),
        ],
    );
    let taken: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM playlist_entries WHERE node_id = ?1 AND position = ?2)",
        params![node, position],
        |r| r.get(0),
    )?;
    sync_access::as_shared_list(tx, node, |tx| {
        if taken {
            tx.execute(
                "UPDATE playlist_entries SET position = position + 1 \
                 WHERE node_id = ?1 AND position >= ?2",
                params![node, position],
            )?;
        }
        insert(tx, PLAYLISTS.entries, &row)
    })
}

/// At its old position, or last when a later play took it: a running
/// session knows its plays by their positions, so none is moved.
fn put_in_history(tx: &Transaction<'_>, play: &Place, id: i64) -> Result<()> {
    let Some(session) = holder(tx, &HISTORIES, play)? else {
        return Ok(());
    };
    let position = play.row.get("position").and_then(Json::as_i64);
    let there: Option<Option<i64>> = tx
        .query_row(
            "SELECT track_id FROM history_entries WHERE session_id = ?1 AND position IS ?2",
            params![session, position],
            |r| r.get(0),
        )
        .optional()?;
    let position = match there {
        Some(Some(track)) if track == id => return Ok(()),
        Some(_) => Some(tx.query_row(
            "SELECT MAX(position) + 1 FROM history_entries WHERE session_id = ?1",
            [session],
            |r| r.get(0),
        )?),
        None => position,
    };
    let row = with(
        &play.row,
        &[
            ("session_id", json!(session)),
            ("track_id", json!(id)),
            ("position", json!(position)),
        ],
    );
    insert(tx, HISTORIES.entries, &row)
}

/// Gives a sample cell its track again, when the cell is as the deletion
/// left it.
fn fill_cell(tx: &Transaction<'_>, cell: &Place, id: i64, key: &str) -> Result<()> {
    let Some(set) = holder(tx, &SAMPLE_SETS, cell)? else {
        return Ok(());
    };
    let number = |column: &str| cell.row.get(column).and_then(Json::as_i64);
    tx.execute(
        "UPDATE sample_cells SET track_id = ?1, key = ?2 \
         WHERE set_id = ?3 AND slot IS ?4 AND idx IS ?5 AND track_id IS NULL AND key = ?6",
        params![
            id,
            key,
            set,
            number("slot"),
            number("idx"),
            cell.row.get("key").and_then(Json::as_str)
        ],
    )?;
    Ok(())
}

fn places(conn: &Connection, held: &Held, id: i64) -> Result<Vec<Place>> {
    let Held {
        entries,
        holder,
        holders,
        known_by,
    } = held;
    let sql = format!(
        "SELECT {known_by} AS kept_of, e.* FROM {entries} e JOIN {holders} h ON h.id = e.{holder} \
         WHERE e.track_id = ?1 ORDER BY e.rowid"
    );
    Ok(rows(conn, &sql, id)?
        .into_iter()
        .map(|mut row| Place {
            of: row
                .remove("kept_of")
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            row,
        })
        .collect())
}

fn rows(conn: &Connection, sql: &str, id: i64) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let names: Vec<String> = stmt.column_names().into_iter().map(str::to_owned).collect();
    let rows = stmt.query_map([id], |r| {
        names
            .iter()
            .enumerate()
            .map(|(at, name)| Ok((name.clone(), to_json(r.get_ref(at)?))))
            .collect::<rusqlite::Result<Row>>()
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The columns `table` has now, of those in `row`, with their values.
fn values<'r>(
    tx: &Transaction<'_>,
    table: &str,
    row: &'r Row,
) -> Result<(Vec<&'r str>, Vec<Value>)> {
    let has: BTreeSet<String> = {
        let mut stmt = tx.prepare_cached("SELECT name FROM pragma_table_info(?1)")?;
        let names = stmt.query_map([table], |r| r.get(0))?;
        names.collect::<rusqlite::Result<_>>()?
    };
    Ok(row
        .iter()
        .filter(|(column, _)| has.contains(*column))
        .filter_map(|(column, value)| Some((column.as_str(), from_json(value)?)))
        .unzip())
}

fn update_track(tx: &Transaction<'_>, id: i64, row: &Row) -> Result<()> {
    let (columns, mut values) = values(tx, "tracks", row)?;
    let set: Vec<String> = columns.iter().map(|c| format!("{c} = ?")).collect();
    values.push(Value::Integer(id));
    tx.execute(
        &format!("UPDATE tracks SET {} WHERE id = ?", set.join(", ")),
        params_from_iter(values),
    )?;
    Ok(())
}

/// Writes `row` by the columns the table has now. A row it cannot take (a
/// value it needs was lost) is left out rather than losing the track.
fn insert(tx: &Transaction<'_>, table: &str, row: &Row) -> Result<()> {
    let (columns, values) = values(tx, table, row)?;
    let marks = vec!["?"; columns.len()].join(", ");
    tx.prepare_cached(&format!(
        "INSERT OR IGNORE INTO {table} ({}) VALUES ({marks})",
        columns.join(", ")
    ))?
    .execute(params_from_iter(values))?;
    Ok(())
}

/// A value of the database in JSON. A real is written as text, so it comes
/// back as the same number to the last bit.
fn to_json(value: ValueRef<'_>) -> Json {
    match value {
        ValueRef::Null => Json::Null,
        ValueRef::Integer(n) => json!(n),
        ValueRef::Real(x) => json!({ "real": x.to_string() }),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        ValueRef::Blob(b) => json!({ "blob": BASE64.encode(b) }),
    }
}

/// [`to_json`] back; none for what this version cannot read.
fn from_json(value: &Json) -> Option<Value> {
    Some(match value {
        Json::Null => Value::Null,
        Json::Number(n) => Value::Integer(n.as_i64()?),
        Json::String(t) => Value::Text(t.clone()),
        Json::Object(o) => match (o.get("real"), o.get("blob")) {
            (Some(x), _) => Value::Real(x.as_str()?.parse().ok()?),
            (_, Some(b)) => Value::Blob(BASE64.decode(b.as_str()?).ok()?),
            _ => return None,
        },
        Json::Bool(_) | Json::Array(_) => return None,
    })
}
