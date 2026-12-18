//! The change journal and the register store, kept in the library's own
//! database file.
//!
//! Tables: `sync_state` (every register), `sync_dirty` (what changed since
//! the last capture, filled by triggers so every code path that edits the
//! library is seen), `sync_meta`, `sync_node_keys` (identity of nodes that
//! have no uuid), `sync_files` (how far each record file was read),
//! `sync_pending` (lists with entries whose track is not here yet),
//! `sync_removed` (lists removed here at another device's request, see
//! `scope_file`), `sync_collections` (collection definitions other devices
//! sent), `sync_places` (where the files sit on the other devices, see
//! `place_db`) and `sync_mute` (set while a merge writes, so it does not count as
//! an edit). The lists shared by someone else have tables of their own (see
//! `share_lock`).

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::Value;

use crate::clock::Clock;
use crate::error::Result;
use crate::record::{Cell, Kind, Regs};

/// The columns of `sync_state`. A table with row ids: its rows are large,
/// and without them the file wastes much of its pages (`compact` converts
/// the libraries of earlier versions).
pub(crate) const STATE_COLUMNS: &str = "kind TEXT NOT NULL, key TEXT NOT NULL, grp TEXT NOT NULL, \
    clock TEXT NOT NULL, value TEXT NOT NULL, author TEXT NOT NULL, seq INTEGER NOT NULL, \
    PRIMARY KEY (kind, key, grp)";
pub(crate) const STATE_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS sync_state_author ON sync_state(author, seq);";

const TABLES: &str = r"
CREATE TABLE IF NOT EXISTS sync_dirty (
    kind TEXT NOT NULL, key TEXT NOT NULL, ms INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sync_node_keys (node_id INTEGER PRIMARY KEY, key TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sync_files (
    device TEXT NOT NULL, file TEXT NOT NULL, epoch TEXT NOT NULL, offset INTEGER NOT NULL,
    PRIMARY KEY (device, file)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_pending (kind TEXT NOT NULL, key TEXT NOT NULL, PRIMARY KEY (kind, key)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_removed (key TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_collections (
    source TEXT NOT NULL, name TEXT NOT NULL, uid TEXT NOT NULL,
    PRIMARY KEY (source, name, uid)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_places (
    source TEXT NOT NULL, uid TEXT NOT NULL, place TEXT NOT NULL,
    PRIMARY KEY (source, uid)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_mute (muted INTEGER NOT NULL);
INSERT INTO sync_mute (muted) SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM sync_mute);
";

/// The tracks columns whose change is a synced edit.
const TRACK_COLUMNS: &str = "title, artist, album, genre, label, comment, comment2, remixer, producer, \
    mix, catalog_no, release_date, track_number, key_text, musical_key, rating, color, locked, bpm, \
    grid_anchor_s, grid_map, duration_s, lufs, analyzed, analysis_version, bitrate, filesize_kib, \
    import_date, playcount, last_played, uid";

const NOW_MS: &str = "CAST(unixepoch('subsec') * 1000 AS INTEGER)";
const OFF: &str = "(SELECT muted FROM sync_mute) = 0";

fn mark(kind: &str, key: &str) -> String {
    format!("INSERT OR REPLACE INTO sync_dirty (kind, key, ms) VALUES ('{kind}', {key}, {NOW_MS});")
}

fn trigger(name: &str, event: &str, table: &str, body: &str) -> String {
    format!(
        "CREATE TRIGGER IF NOT EXISTS {name} AFTER {event} ON {table} WHEN {OFF} BEGIN {body} END;\n"
    )
}

fn triggers() -> String {
    let mut sql = String::new();
    sql += &trigger(
        "sync_t_ins",
        "INSERT",
        "tracks",
        &mark("track", "'#' || NEW.id"),
    );
    sql += &trigger(
        "sync_t_upd",
        &format!("UPDATE OF {TRACK_COLUMNS}"),
        "tracks",
        &format!(
            "{} INSERT OR REPLACE INTO sync_dirty (kind, key, ms) SELECT 'track', '=' || OLD.uid, {NOW_MS} \
             WHERE OLD.uid IS NOT NULL AND OLD.uid IS NOT NEW.uid; \
             INSERT OR REPLACE INTO sync_dirty (kind, key, ms) SELECT 'entries', '#' || node_id, {NOW_MS} \
             FROM playlist_entries WHERE track_id = NEW.id AND OLD.uid IS NOT NEW.uid;",
            mark("track", "'#' || NEW.id")
        ),
    );
    sql += &trigger(
        "sync_t_del",
        "DELETE",
        "tracks",
        &format!(
            "INSERT OR REPLACE INTO sync_dirty (kind, key, ms) SELECT 'track', '=' || OLD.uid, {NOW_MS} \
             WHERE OLD.uid IS NOT NULL;"
        ),
    );
    for table in [
        "cues",
        "automatic_cues",
        "automatic_cue_grids",
        "section_cue_slots",
        "track_measures",
        "sound_vectors",
    ] {
        for (event, row) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
            let name = format!("sync_{table}_{}", event.to_lowercase());
            sql += &trigger(
                &name,
                event,
                table,
                &mark("track", &format!("'#' || {row}.track_id")),
            );
        }
    }
    for (event, row) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
        let e = event.to_lowercase();
        sql += &trigger(
            &format!("sync_nodes_{e}"),
            event,
            "nodes",
            &format!(
                "{} INSERT OR REPLACE INTO sync_dirty (kind, key, ms) SELECT 'node', '=' || key, {NOW_MS} \
                 FROM sync_node_keys WHERE node_id = {row}.id;{}",
                mark("node", &format!("'#' || {row}.id")),
                // A deleted list's id can be given to a new one: forget the key.
                if event == "DELETE" {
                    " DELETE FROM sync_node_keys WHERE node_id = OLD.id;"
                } else {
                    ""
                }
            ),
        );
        sql += &trigger(
            &format!("sync_entries_{e}"),
            event,
            "playlist_entries",
            &mark("entries", &format!("'#' || {row}.node_id")),
        );
        sql += &trigger(
            &format!("sync_hsessions_{e}"),
            event,
            "history_sessions",
            &mark("session", &format!("'#' || {row}.id")),
        );
        sql += &trigger(
            &format!("sync_hentries_{e}"),
            event,
            "history_entries",
            &mark("session", &format!("'#' || {row}.session_id")),
        );
    }
    sql += &trigger(
        "sync_hsessions_gone",
        "DELETE",
        "history_sessions",
        &mark("session", "'=' || OLD.name"),
    );
    sql
}

/// Creates the journal (idempotent) and, the first time, marks everything
/// that already exists as changed so the first export is complete.
pub fn install(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS sync_state ({STATE_COLUMNS}); {STATE_INDEX}"
    ))?;
    tx.execute_batch(TABLES)?;
    tx.execute_batch(&triggers())?;
    tx.execute_batch(crate::share_lock::TABLES)?;
    tx.execute_batch(&crate::share_lock::triggers())?;
    if meta(&tx, "seeded")?.is_none() {
        for (kind, table) in [
            ("track", "tracks"),
            ("node", "nodes"),
            ("entries", "nodes"),
            ("session", "history_sessions"),
        ] {
            tx.execute(
                &format!(
                    "INSERT OR REPLACE INTO sync_dirty (kind, key, ms) \
                     SELECT ?1, '#' || id, {NOW_MS} FROM {table}"
                ),
                [kind],
            )?;
        }
        set_meta(&tx, "seeded", "1")?;
    }
    tx.commit()?;
    Ok(())
}

pub fn meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM sync_meta WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

/// Says that [`mark_still_here`] was done.
const STILL_HERE: &str = "still_here_told";

/// Journals, once per library, the tracks here that this device wrote down
/// as gone: an earlier version did when another file of the same identity
/// was merged into some other track.
pub(crate) fn mark_still_here(conn: &Connection, device: &str) -> Result<()> {
    if meta(conn, STILL_HERE)?.is_some() {
        return Ok(());
    }
    conn.execute(
        &format!(
            "INSERT OR IGNORE INTO sync_dirty (kind, key, ms) \
             SELECT 'track', '#' || t.id, {NOW_MS} FROM tracks t JOIN sync_state s \
             ON s.kind = 'track' AND s.grp = ?1 AND s.key = t.uid \
             WHERE s.author = ?2 AND json_extract(s.value, '$.alive') = 0"
        ),
        params![crate::record::EXISTS, device],
    )?;
    set_meta(conn, STILL_HERE, "1")
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO sync_meta (key, value) VALUES (?1, ?2)",
        params![key, value],
    )?;
    Ok(())
}

/// What still has to go out, as one value that moves with every edit: how
/// many records, when the last was edited, and a sum of the times (a record
/// edited again replaces its row, so the count alone stays). `None`: nothing
/// waits. Counts the journal, and what is written down but not exported: a
/// round writes down again after its export, and so takes an edit made
/// meanwhile off the journal without having sent it.
pub fn unsynced(conn: &Connection) -> Result<Option<(i64, i64, i64)>> {
    // The sum is of the time of day: thousands of rows cannot overflow it.
    let (edited, last, sum): (i64, i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(MAX(ms), 0), COALESCE(SUM(ms % 86400000), 0) FROM sync_dirty",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (written, seq): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(MAX(seq), 0) FROM sync_state \
         WHERE author = (SELECT value FROM sync_meta WHERE key = 'device') \
         AND seq > COALESCE((SELECT CAST(value AS INTEGER) FROM sync_meta \
             WHERE key = 'exported_seq'), 0)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let rows = edited + written;
    Ok((rows > 0).then_some((rows, last, sum + seq)))
}

pub fn set_muted(conn: &Connection, muted: bool) -> Result<()> {
    conn.execute("UPDATE sync_mute SET muted = ?1", [i64::from(muted)])?;
    Ok(())
}

/// The next sequence number for a register write.
pub fn next_seq(conn: &Connection) -> Result<i64> {
    let seq: i64 = meta(conn, "seq")?.and_then(|s| s.parse().ok()).unwrap_or(0) + 1;
    set_meta(conn, "seq", &seq.to_string())?;
    Ok(seq)
}

/// All registers of one record.
pub fn load(conn: &Connection, kind: Kind, key: &str) -> Result<Regs> {
    let mut stmt = conn
        .prepare_cached("SELECT grp, clock, value FROM sync_state WHERE kind = ?1 AND key = ?2")?;
    let rows = stmt.query_map(params![kind.as_str(), key], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut regs = Regs::new();
    for row in rows {
        let (grp, clock, value) = row?;
        if let (Some(clock), Ok(value)) = (Clock::parse(&clock), serde_json::from_str(&value)) {
            regs.insert(grp, (clock, value));
        }
    }
    Ok(regs)
}

/// Every record of `kind` whose key starts with `prefix`, with its registers.
pub fn load_prefix(conn: &Connection, kind: Kind, prefix: &str) -> Result<Vec<(String, Regs)>> {
    let mut upper = prefix.to_owned();
    let last = upper
        .pop()
        .map(|c| char::from_u32(u32::from(c) + 1).unwrap_or(c));
    upper.extend(last);
    if prefix.is_empty() {
        upper = char::MAX.to_string();
    }
    let mut stmt = conn.prepare_cached(
        "SELECT key, grp, clock, value FROM sync_state WHERE kind = ?1 AND key >= ?2 AND key < ?3 \
         ORDER BY key",
    )?;
    let rows = stmt.query_map(params![kind.as_str(), prefix, upper], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out: Vec<(String, Regs)> = Vec::new();
    for row in rows {
        let (key, grp, clock, value) = row?;
        let (Some(clock), Ok(value)) =
            (Clock::parse(&clock), serde_json::from_str::<Value>(&value))
        else {
            continue;
        };
        if out.last().is_none_or(|(k, _)| *k != key) {
            out.push((key.clone(), Regs::new()));
        }
        if let Some((_, regs)) = out.last_mut() {
            regs.insert(grp, (clock, value));
        }
    }
    Ok(out)
}

/// Stores one register (replacing the one there).
pub fn put(
    tx: &Transaction<'_>,
    kind: Kind,
    key: &str,
    grp: &str,
    cell: &Cell,
    seq: i64,
) -> Result<()> {
    let mut stmt = tx.prepare_cached(
        "INSERT OR REPLACE INTO sync_state (kind, key, grp, clock, value, author, seq) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    stmt.execute(params![
        kind.as_str(),
        key,
        grp,
        cell.0.text(),
        cell.1.to_string(),
        cell.0.device,
        seq
    ])?;
    Ok(())
}
