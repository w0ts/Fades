//! A track's rows as field groups (and back).
//!
//! What travels: tags, key, rating, colour, lock, beat grid, analysis
//! results, file facts (bitrate, size, import date), the play count, the
//! user's cues, the automatic cues with their grid and section slots, the
//! measures and the sound vector. What never travels: the path, the scan
//! stamp, the waveform overview and transients (recomputed on each device),
//! the NML copy.

use std::collections::BTreeMap;

use fades_library::sound;
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{Connection, OptionalExtension as _, Transaction, params, params_from_iter};
use serde_json::{Map, Value, json};

use crate::error::Result;

/// The prefix of the path of a track that has no file on this device.
pub const PLACEHOLDER_PREFIX: &str = "fades-sync:";

/// Whether `path` is the stand-in of a track that has no file here.
pub fn is_placeholder(path: &str) -> bool {
    path.starts_with(PLACEHOLDER_PREFIX)
}

/// Scalar field groups: (group, columns of `tracks`).
pub const SCALAR: &[(&str, &[&str])] = &[
    (
        "tags",
        &[
            "title",
            "artist",
            "album",
            "genre",
            "label",
            "comment",
            "comment2",
            "remixer",
            "producer",
            "mix",
            "catalog_no",
            "release_date",
            "track_number",
        ],
    ),
    ("key", &["key_text", "musical_key"]),
    ("rating", &["rating"]),
    ("color", &["color"]),
    ("locked", &["locked"]),
    ("grid", &["bpm", "grid_anchor_s", "grid_map"]),
    (
        "analysis",
        &["duration_s", "lufs", "analyzed", "analysis_version"],
    ),
    ("file", &["bitrate", "filesize_kib", "import_date"]),
    ("plays", &["playcount", "last_played"]),
];

/// Every group a track record has.
pub const GROUPS: &[&str] = &[
    "tags", "key", "rating", "color", "locked", "grid", "analysis", "file", "plays", "cues",
    "acues", "measures", SOUND,
];

/// The sound vector's group, named for the model that made it
/// (`sound::MODEL`): the vector of another model is another group, which
/// this version keeps, passes on and never writes over its own. Its value is
/// the text of `sound::pack`. A track without a vector does not have the
/// group: lacking one says nothing about the other devices' tracks.
pub const SOUND: &str = "sound:clap-htsat-fused";

pub type Groups = BTreeMap<String, Value>;

pub fn to_json(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null | ValueRef::Blob(_) => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
    }
}

pub fn to_sql(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .map(Sql::Integer)
            .or_else(|| n.as_f64().map(Sql::Real))
            .unwrap_or(Sql::Null),
        Value::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// Rows of `sql` as JSON objects with `names` as keys.
fn objects(conn: &Connection, sql: &str, id: i64, names: &[&str]) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([id], |r| {
        let mut obj = Map::new();
        for (i, name) in names.iter().enumerate() {
            obj.insert((*name).to_owned(), to_json(r.get_ref(i)?));
        }
        Ok(Value::Object(obj))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

const CUE_NAMES: [&str; 8] = [
    "kind",
    "name",
    "start_s",
    "len_s",
    "hotcue",
    "display_order",
    "repeats",
    "color",
];

/// The track's field groups as they are in the library now.
pub fn read(conn: &Connection, id: i64) -> Result<Groups> {
    let mut out = Groups::new();
    for (group, cols) in SCALAR {
        let sql = format!("SELECT {} FROM tracks WHERE id = ?1", cols.join(", "));
        let obj = objects(conn, &sql, id, cols)?
            .into_iter()
            .next()
            .unwrap_or(Value::Null);
        out.insert((*group).to_owned(), obj);
    }
    let cues = objects(
        conn,
        "SELECT kind, name, start_s, len_s, hotcue, display_order, repeats, color \
         FROM cues WHERE track_id = ?1 ORDER BY position, rowid",
        id,
        &CUE_NAMES,
    )?;
    out.insert("cues".into(), Value::Array(cues));
    let auto = objects(
        conn,
        "SELECT start_s, kind, name, strength FROM automatic_cues WHERE track_id = ?1 \
         ORDER BY start_s, kind, name, strength",
        id,
        &["start_s", "kind", "name", "strength"],
    )?;
    let grid = objects(
        conn,
        "SELECT bpm, anchor_s, grid_map FROM automatic_cue_grids WHERE track_id = ?1",
        id,
        &["bpm", "anchor_s", "grid_map"],
    )?;
    let slots = objects(
        conn,
        "SELECT slot, start_s, taken_back FROM section_cue_slots WHERE track_id = ?1 ORDER BY slot",
        id,
        &["slot", "start_s", "taken_back"],
    )?;
    out.insert(
        "acues".into(),
        json!({ "cues": auto, "grid": grid.into_iter().next(), "slots": slots }),
    );
    let measures = objects(
        conn,
        "SELECT family, name, value FROM track_measures WHERE track_id = ?1 ORDER BY name",
        id,
        &["family", "name", "value"],
    )?;
    out.insert("measures".into(), Value::Array(measures));
    if let Some(vector) = read_sound(conn, id)? {
        out.insert(SOUND.into(), vector);
    }
    Ok(out)
}

/// The value of [`SOUND`] for a track, when it has a vector.
pub(crate) fn read_sound(conn: &Connection, id: i64) -> Result<Option<Value>> {
    let vector = sound::stored(conn, id, sound::MODEL)?;
    Ok(vector.and_then(|v| sound::pack(&v)).map(Value::String))
}

fn field<'a>(obj: &'a Value, name: &str) -> &'a Value {
    obj.get(name).unwrap_or(&Value::Null)
}

fn insert_rows(
    tx: &Transaction<'_>,
    sql: &str,
    id: i64,
    rows: &[Value],
    names: &[&str],
) -> Result<()> {
    let mut stmt = tx.prepare_cached(sql)?;
    for row in rows {
        let args =
            std::iter::once(Sql::Integer(id)).chain(names.iter().map(|n| to_sql(field(row, n))));
        stmt.execute(params_from_iter(args))?;
    }
    Ok(())
}

/// Writes one group of a track.
pub fn write_group(tx: &Transaction<'_>, id: i64, group: &str, value: &Value) -> Result<()> {
    if let Some((_, cols)) = SCALAR.iter().find(|(g, _)| *g == group) {
        let sets: Vec<String> = cols
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", i + 2))
            .collect();
        let sql = format!("UPDATE tracks SET {} WHERE id = ?1", sets.join(", "));
        let args =
            std::iter::once(Sql::Integer(id)).chain(cols.iter().map(|c| to_sql(field(value, c))));
        tx.prepare_cached(&sql)?.execute(params_from_iter(args))?;
        return Ok(());
    }
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    match group {
        "cues" => {
            tx.execute("DELETE FROM cues WHERE track_id = ?1", [id])?;
            let rows = list(value);
            let mut stmt = tx.prepare_cached(
                "INSERT INTO cues (track_id, position, kind, name, start_s, len_s, hotcue, display_order, \
                 repeats, color) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for (i, row) in rows.iter().enumerate() {
                let args = [Sql::Integer(id), Sql::Integer(i as i64)]
                    .into_iter()
                    .chain(CUE_NAMES.iter().map(|n| to_sql(field(row, n))));
                stmt.execute(params_from_iter(args))?;
            }
        }
        "acues" => {
            for table in ["automatic_cues", "automatic_cue_grids", "section_cue_slots"] {
                tx.execute(&format!("DELETE FROM {table} WHERE track_id = ?1"), [id])?;
            }
            insert_rows(
                tx,
                "INSERT INTO automatic_cues (track_id, start_s, kind, name, strength) VALUES (?1, ?2, ?3, ?4, ?5)",
                id,
                &list(field(value, "cues")),
                &["start_s", "kind", "name", "strength"],
            )?;
            if let Some(grid) = value.get("grid").filter(|g| g.is_object()) {
                insert_rows(
                    tx,
                    "INSERT INTO automatic_cue_grids (track_id, bpm, anchor_s, grid_map) VALUES (?1, ?2, ?3, ?4)",
                    id,
                    std::slice::from_ref(grid),
                    &["bpm", "anchor_s", "grid_map"],
                )?;
            }
            insert_rows(
                tx,
                "INSERT INTO section_cue_slots (track_id, slot, start_s, taken_back) VALUES (?1, ?2, ?3, ?4)",
                id,
                &list(field(value, "slots")),
                &["slot", "start_s", "taken_back"],
            )?;
        }
        "measures" => {
            tx.execute("DELETE FROM track_measures WHERE track_id = ?1", [id])?;
            insert_rows(
                tx,
                "INSERT OR REPLACE INTO track_measures (track_id, family, name, value) VALUES (?1, ?2, ?3, ?4)",
                id,
                &list(value),
                &["family", "name", "value"],
            )?;
        }
        SOUND => {
            if let Some(vector) = value.as_str().and_then(sound::unpack) {
                sound::store(tx, id, sound::MODEL, &vector)?;
            }
        }
        // A group of a later version: kept in the registers only.
        _ => {}
    }
    Ok(())
}

/// The local row of a track identity: a real file's row before a stand-in,
/// then the row that goes by it before one that only answers for it (an
/// identity it went by before, or of a file merged into it).
pub fn find(conn: &Connection, uid: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM (SELECT id, path, 0 AS answers FROM tracks WHERE uid = ?1 \
             UNION ALL SELECT t.id, t.path, 1 FROM uid_aliases a JOIN tracks t ON t.id = a.track_id \
             WHERE a.old_uid = ?1) ORDER BY path LIKE 'fades-sync:%', answers, id LIMIT 1",
            [uid],
            |r| r.get(0),
        )
        .optional()?)
}

/// Gives each stand-in row the file that has arrived for it: when a real row
/// (a scan, an import, the audio folder) has the stand-in's identity, the
/// stand-in takes that row's path and the real row goes, its playlist
/// entries, history plays, sample cells and old identities moved over. The
/// stand-in keeps everything synced to it (cues, tags, grid…), and the fresh
/// row's own first analysis never overwrites it. Runs with the journal muted:
/// paths do not travel, and the identity is unchanged. Returns how many
/// stand-ins got their file.
pub fn relink(tx: &Transaction<'_>) -> Result<usize> {
    let mut stmt = tx.prepare(
        "SELECT p.id, MIN(r.id) FROM tracks p JOIN tracks r ON r.id != p.id \
         AND (r.uid = p.uid OR r.id IN (SELECT track_id FROM uid_aliases WHERE old_uid = p.uid)) \
         WHERE p.path LIKE 'fades-sync:%' AND p.uid IS NOT NULL AND r.path NOT LIKE 'fades-sync:%' \
         GROUP BY p.id",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let pairs: Vec<(i64, i64)> = rows.collect::<rusqlite::Result<_>>()?;
    join(tx, &pairs)
}

/// [`relink`], looking only at the rows about to be captured, the first
/// `most` of the journal: one that came since the last capture, or got its
/// identity since, is in there.
pub(crate) fn relink_changed(tx: &Transaction<'_>, most: i64) -> Result<usize> {
    let changed = "(SELECT CAST(substr(key, 2) AS INTEGER) AS id FROM \
         (SELECT key FROM sync_dirty WHERE kind = 'track' ORDER BY key LIMIT ?1) \
         WHERE substr(key, 1, 1) = '#') d CROSS JOIN tracks r ON r.id = d.id";
    let pair = "p.path LIKE 'fades-sync:%' AND r.path NOT LIKE 'fades-sync:%'";
    let mut stmt = tx.prepare_cached(&format!(
        "SELECT stand_in, MIN(real) FROM ( \
             SELECT p.id AS stand_in, r.id AS real FROM {changed} \
             CROSS JOIN tracks p ON p.uid = r.uid WHERE {pair} \
             UNION ALL SELECT p.id, r.id FROM {changed} \
             CROSS JOIN uid_aliases a ON a.track_id = r.id \
             CROSS JOIN tracks p ON p.uid = a.old_uid WHERE {pair}) \
         GROUP BY stand_in",
    ))?;
    let rows = stmt.query_map([most], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let pairs: Vec<(i64, i64)> = rows.collect::<rusqlite::Result<_>>()?;
    join(tx, &pairs)
}

/// Gives each stand-in (first) the file of the real row (second).
fn join(tx: &Transaction<'_>, pairs: &[(i64, i64)]) -> Result<usize> {
    if pairs.is_empty() {
        return Ok(0);
    }
    let muted: i64 = tx.query_row("SELECT muted FROM sync_mute", [], |r| r.get(0))?;
    crate::db::set_muted(tx, true)?;
    let mut linked = 0;
    for &(stand_in, real) in pairs {
        let path: Option<String> = tx
            .query_row("SELECT path FROM tracks WHERE id = ?1", [real], |r| {
                r.get(0)
            })
            .optional()?;
        // Two stand-ins of one identity: the first takes the file.
        let Some(path) = path else { continue };
        for table in ["playlist_entries", "history_entries", "sample_cells"] {
            tx.execute(
                &format!("UPDATE {table} SET track_id = ?1 WHERE track_id = ?2"),
                params![stand_in, real],
            )?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO uid_aliases (old_uid, track_id) \
             SELECT old_uid, ?1 FROM uid_aliases WHERE track_id = ?2",
            params![stand_in, real],
        )?;
        tx.execute("DELETE FROM uid_aliases WHERE track_id = ?1", [real])?;
        tx.execute("DELETE FROM tracks WHERE id = ?1", [real])?;
        tx.execute(
            "UPDATE tracks SET path = ?2 WHERE id = ?1",
            params![stand_in, path],
        )?;
        linked += 1;
    }
    crate::db::set_muted(tx, muted != 0)?;
    Ok(linked)
}

/// [`relink`] on a library, in a transaction of its own: for the app, after
/// a scan or the audio folder brought files.
pub fn relink_library(lib: &mut fades_library::Library) -> Result<usize> {
    let conn = lib.sync_connection();
    crate::db::install(conn)?;
    let tx = conn.transaction()?;
    let linked = relink(&tx)?;
    tx.commit()?;
    Ok(linked)
}

/// Turns the rows of `paths` back into stand-ins (their files are being
/// removed from this device): the track, its cues and everything else
/// stay. Returns how many rows changed.
pub fn unlink_files(lib: &mut fades_library::Library, paths: &[String]) -> Result<usize> {
    let conn = lib.sync_connection();
    let tx = conn.transaction()?;
    let mut changed = 0;
    for path in paths {
        changed += tx.execute(
            "UPDATE tracks SET path = ?1 || uid WHERE path = ?2 AND uid IS NOT NULL",
            params![PLACEHOLDER_PREFIX, path],
        )?;
    }
    tx.commit()?;
    Ok(changed)
}

/// Deletes every stand-in row (a track whose file is not here) with its
/// cues and list entries. The deletion is not a synced edit: the other
/// devices keep their tracks. Returns how many rows went.
pub fn remove_placeholders(lib: &mut fades_library::Library) -> Result<usize> {
    let conn = lib.sync_connection();
    let tx = conn.transaction()?;
    tx.execute("UPDATE sync_mute SET muted = 1", [])?;
    let gone = tx.execute(
        "DELETE FROM tracks WHERE path LIKE ?1 ESCAPE '\\'",
        params![format!("{PLACEHOLDER_PREFIX}%")],
    )?;
    tx.execute("UPDATE sync_mute SET muted = 0", [])?;
    tx.commit()?;
    Ok(gone)
}

/// The tracks (their identities) whose file is not on this device.
pub fn stand_ins(lib: &mut fades_library::Library) -> Result<Vec<String>> {
    let conn = lib.sync_connection();
    let mut stmt =
        conn.prepare("SELECT uid FROM tracks WHERE path LIKE 'fades-sync:%' AND uid IS NOT NULL")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Gives the stand-in row of track `uid` its file `path` (the file arrived
/// for it). Returns whether there was such a row.
pub fn link_file(lib: &mut fades_library::Library, uid: &str, path: &str) -> Result<bool> {
    let conn = lib.sync_connection();
    let changed = conn.execute(
        "UPDATE tracks SET path = ?1 WHERE path = ?2",
        params![path, format!("{PLACEHOLDER_PREFIX}{uid}")],
    )?;
    Ok(changed > 0)
}

/// Adds the stand-in row of a track whose file is not on this device.
pub fn insert_placeholder(tx: &Transaction<'_>, uid: &str) -> Result<i64> {
    tx.execute(
        "INSERT INTO tracks (path, uid) VALUES (?1, ?2)",
        params![format!("{PLACEHOLDER_PREFIX}{uid}"), uid],
    )?;
    Ok(tx.last_insert_rowid())
}
