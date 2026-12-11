//! What the person does with lists a host stopped sharing: keep them as
//! their own, or delete them.
//!
//! Kept lists become new lists of this person (a new identity, written by
//! this device from then on), so they travel to their other devices like any
//! other, and a later share of the same list by the host arrives beside them
//! as the host's again. Deleting removes the lists and the stand-ins of
//! tracks that never got their audio here; audio that arrived and the tracks
//! it belongs to stay.

use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use fades_library::Library;
use fades_library::playlists::unique_name;
use rusqlite::{Connection, Transaction, params};

use crate::db;
use crate::error::Result;
use crate::share_lock;
use crate::track_map::PLACEHOLDER_PREFIX;

/// What one host stopped sharing, still to be answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Withdrawn {
    pub host: String,
    pub host_name: String,
    /// The names of the lists the question is about.
    pub names: Vec<String>,
}

/// The questions waiting, one per host (nothing for a library that never
/// synced).
pub fn withdrawn(conn: &Connection) -> Result<Vec<Withdrawn>> {
    if crate::share_in::marks(conn)?.lists.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT s.host, s.host_name, n.name, s.picked FROM sync_share_in s \
         JOIN sync_node_keys k ON k.key = s.key JOIN nodes n ON n.id = k.node_id \
         WHERE s.state = 'withdrawn' ORDER BY s.host, s.picked DESC, n.position, n.name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, bool>(3)?,
        ))
    })?;
    let mut out: Vec<Withdrawn> = Vec::new();
    for row in rows {
        let (host, host_name, name, picked) = row?;
        if out.last().is_none_or(|w| w.host != host) {
            out.push(Withdrawn {
                host,
                host_name,
                names: Vec::new(),
            });
        }
        if let Some(w) = out.last_mut()
            && picked
        {
            w.names.push(name);
        }
    }
    Ok(out)
}

/// What a list that is going leaves in the sync tables.
fn forget_records(tx: &Transaction<'_>, key: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM sync_state WHERE (kind = 'node' AND key = ?1) \
         OR (kind = 'entry' AND key >= ?1 || '/' AND key < ?1 || '0')",
        [key],
    )?;
    tx.execute("DELETE FROM sync_pending WHERE key = ?1", [key])?;
    tx.execute("DELETE FROM sync_share_in WHERE key = ?1", [key])?;
    Ok(())
}

fn node_of(conn: &Connection, key: &str) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached(
        "SELECT k.node_id FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id WHERE k.key = ?1",
    )?;
    let rows = stmt.query_map([key], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Removes one shared list the host removed inside a share, when nothing of
/// the share is left in it. The journal is muted.
pub(crate) fn forget_list(tx: &Transaction<'_>, key: &str) -> Result<()> {
    for id in node_of(tx, key)? {
        let holds: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM nodes WHERE parent = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if holds {
            return Ok(());
        }
        tx.execute("DELETE FROM playlist_entries WHERE node_id = ?1", [id])?;
        tx.execute("DELETE FROM nodes WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM sync_node_keys WHERE node_id = ?1", [id])?;
    }
    forget_records(tx, key)
}

/// The lists of an answer: their keys and rows.
struct Lists {
    keys: Vec<String>,
    nodes: BTreeSet<i64>,
    /// The host's tracks that are in these lists and in no other list it
    /// still shares.
    tracks: Vec<(String, Option<i64>)>,
}

fn lists_of(tx: &Transaction<'_>, host: &str) -> Result<Lists> {
    let mut stmt =
        tx.prepare("SELECT key FROM sync_share_in WHERE host = ?1 AND state = 'withdrawn'")?;
    let keys = stmt
        .query_map([host], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut nodes = BTreeSet::new();
    for key in &keys {
        nodes.extend(node_of(tx, key)?);
    }
    let mut stmt = tx.prepare(
        "SELECT t.uid, (SELECT r.id FROM tracks r WHERE r.uid = t.uid ORDER BY r.id LIMIT 1) \
         FROM sync_share_tracks t WHERE t.host = ?1 AND NOT EXISTS ( \
             SELECT 1 FROM playlist_entries e JOIN tracks r ON r.id = e.track_id \
             JOIN sync_node_keys k ON k.node_id = e.node_id \
             JOIN sync_share_in s ON s.key = k.key \
             WHERE r.uid = t.uid AND s.state = 'active')",
    )?;
    let tracks = stmt
        .query_map([host], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Lists {
        keys,
        nodes,
        tracks,
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

/// Notes a change, so the next capture writes the thing as this device's.
fn dirty(tx: &Transaction<'_>, kind: &str, id: i64) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO sync_dirty (kind, key, ms) VALUES (?1, '#' || ?2, ?3)",
        params![kind, id, now_ms()],
    )?;
    Ok(())
}

/// The tracks become the person's: the host's records of them are dropped
/// and they are written again as this device's.
fn own_tracks(tx: &Transaction<'_>, tracks: &[(String, Option<i64>)]) -> Result<()> {
    for (uid, row) in tracks {
        tx.execute(
            "DELETE FROM sync_state WHERE kind = 'track' AND key = ?1",
            [uid],
        )?;
        tx.execute("DELETE FROM sync_share_tracks WHERE uid = ?1", [uid])?;
        if let Some(id) = row {
            dirty(tx, "track", *id)?;
        }
    }
    Ok(())
}

fn keep_in(tx: &Transaction<'_>, lists: &Lists) -> Result<()> {
    db::set_muted(tx, true)?;
    for &id in &lists.nodes {
        let (parent, name, kind): (Option<i64>, String, String) = tx.query_row(
            "SELECT parent, name, kind FROM nodes WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        // The top of what is kept moves out to the top of the library.
        if parent.is_none_or(|p| !lists.nodes.contains(&p)) {
            let mut stmt =
                tx.prepare("SELECT name FROM nodes WHERE parent IS NULL AND id <> ?1")?;
            let taken = stmt
                .query_map([id], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
            tx.execute(
                "UPDATE nodes SET parent = NULL, name = ?2, position = \
                 (SELECT COALESCE(MAX(position) + 1, 0) FROM nodes WHERE parent IS NULL) \
                 WHERE id = ?1",
                params![id, unique_name(&name, &taken)],
            )?;
        }
        if kind != "folder" {
            tx.execute(
                "UPDATE nodes SET uuid = ?2 WHERE id = ?1",
                params![id, fades_library::sync_access::new_list_uuid()],
            )?;
        }
        tx.execute("DELETE FROM sync_node_keys WHERE node_id = ?1", [id])?;
    }
    for key in &lists.keys {
        forget_records(tx, key)?;
    }
    share_lock::drop_empty_folder(tx)?;
    db::set_muted(tx, false)?;
    for &id in &lists.nodes {
        dirty(tx, "node", id)?;
        dirty(tx, "entries", id)?;
    }
    own_tracks(tx, &lists.tracks)
}

fn delete_in(tx: &Transaction<'_>, lists: &Lists) -> Result<()> {
    db::set_muted(tx, true)?;
    for &id in &lists.nodes {
        tx.execute("DELETE FROM playlist_entries WHERE node_id = ?1", [id])?;
    }
    for &id in &lists.nodes {
        tx.execute("DELETE FROM nodes WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM sync_node_keys WHERE node_id = ?1", [id])?;
    }
    for key in &lists.keys {
        forget_records(tx, key)?;
    }
    let mut kept = Vec::new();
    for (uid, row) in &lists.tracks {
        let removed = tx.execute(
            "DELETE FROM tracks WHERE uid = ?1 AND path = ?2 || ?1 \
             AND NOT EXISTS (SELECT 1 FROM playlist_entries e WHERE e.track_id = tracks.id) \
             AND NOT EXISTS (SELECT 1 FROM history_entries h WHERE h.track_id = tracks.id)",
            params![uid, PLACEHOLDER_PREFIX],
        )?;
        if removed > 0 {
            tx.execute(
                "DELETE FROM sync_state WHERE kind = 'track' AND key = ?1",
                [uid],
            )?;
            tx.execute("DELETE FROM sync_share_tracks WHERE uid = ?1", [uid])?;
        } else {
            kept.push((uid.clone(), *row));
        }
    }
    share_lock::drop_empty_folder(tx)?;
    db::set_muted(tx, false)?;
    own_tracks(tx, &kept)
}

fn answer(
    lib: &mut Library,
    host: &str,
    act: impl FnOnce(&Transaction<'_>, &Lists) -> Result<()>,
) -> Result<()> {
    let conn = lib.sync_connection();
    db::install(conn)?;
    let tx = conn.transaction()?;
    let lists = lists_of(&tx, host)?;
    act(&tx, &lists)?;
    tx.commit()?;
    Ok(())
}

/// Keeps what `host` stopped sharing, as the person's own.
pub fn keep(lib: &mut Library, host: &str) -> Result<()> {
    answer(lib, host, keep_in)
}

/// Deletes what `host` stopped sharing.
pub fn delete(lib: &mut Library, host: &str) -> Result<()> {
    answer(lib, host, delete_in)
}

/// The person removed the host's device: everything it shared becomes their
/// own (nothing is deleted).
pub fn release(lib: &mut Library, host: &str) -> Result<()> {
    let conn = lib.sync_connection();
    db::install(conn)?;
    conn.execute(
        "UPDATE sync_share_in SET state = 'withdrawn' WHERE host = ?1",
        [host],
    )?;
    keep(lib, host)?;
    let conn = lib.sync_connection();
    conn.execute("DELETE FROM sync_share_tracks WHERE host = ?1", [host])?;
    Ok(())
}
