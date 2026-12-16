//! The tracks that arrived by sync: first written by another of the
//! person's devices. Such a track is never a loose track of this device's
//! own first collection, nor a member of the collections it publishes: it
//! belongs to what the other device shares. A stand-in (a row whose audio is
//! not on this device) that is no longer shared, and was never edited here,
//! leaves the library ([`forget_uncovered`]). A track whose audio is here
//! always stays, shared or not.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::db;
use crate::error::Result;
use crate::record::{EXISTS, Kind};
use crate::shard;
use crate::track_map::PLACEHOLDER_PREFIX;

/// Whether the library has the table of earlier identities.
fn has_aliases(conn: &Connection) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'uid_aliases'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The condition on `t` (a track row) that it was made here: this device
/// wrote its existence, under its identity or an earlier one. Two lookups,
/// each by the whole key of `sync_state`; CROSS JOIN keeps the track's few
/// earlier identities first. Any other order reads every register this
/// device wrote, for each track.
fn made_here(aliases: bool) -> String {
    let wrote = "s.kind = ?2 AND s.grp = ?3 AND s.author = ?1";
    let now = format!("EXISTS (SELECT 1 FROM sync_state s WHERE {wrote} AND s.key = t.uid)");
    if !aliases {
        return now;
    }
    format!(
        "({now} OR EXISTS (SELECT 1 FROM uid_aliases a CROSS JOIN sync_state s \
         ON s.key = a.old_uid WHERE a.track_id = t.id AND {wrote}))"
    )
}

fn arrived_sql(aliases: bool) -> String {
    format!(
        "SELECT t.id FROM tracks t WHERE t.path LIKE ?4 OR (\
         EXISTS (SELECT 1 FROM sync_state s WHERE s.kind = ?2 AND s.grp = ?3 \
         AND s.key = t.uid AND s.author != ?1) AND NOT {})",
        made_here(aliases)
    )
}

/// The rows of the tracks that arrived by sync (see the module), and the
/// stand-ins of tracks whose audio is elsewhere. Nothing before this library
/// first synced.
pub fn arrived_tracks(conn: &Connection) -> Result<BTreeSet<i64>> {
    let installed = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sync_state'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    let placeholders = format!("{PLACEHOLDER_PREFIX}%");
    let own = if installed {
        db::meta(conn, "device")?
    } else {
        None
    };
    let Some(own) = own else {
        let mut stmt = conn.prepare("SELECT id FROM tracks WHERE path LIKE ?1")?;
        let rows = stmt.query_map([&placeholders], |r| r.get(0))?;
        return Ok(rows.collect::<rusqlite::Result<_>>()?);
    };
    let sql = arrived_sql(has_aliases(conn)?);
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![own, Kind::Track.as_str(), EXISTS, placeholders],
        |r| r.get(0),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Removes from the library the stand-ins (no audio on this device) that
/// arrived from one of `devices` (their records directory names), that no
/// share covers any more (`covered`: the identities still taken), and that
/// were never edited here: no register of this device (`own`) on them, in no
/// list and no history here. Their rows and their registers go (so a later
/// share brings them back whole). A row with a file is never removed. The
/// caller has muted the journal. Returns how many went.
pub(crate) fn forget_uncovered(
    tx: &Transaction<'_>,
    own: &str,
    devices: &BTreeSet<String>,
    covered: &BTreeSet<String>,
) -> Result<usize> {
    let candidates: Vec<(i64, String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT t.id, t.uid, s.author FROM tracks t JOIN sync_state s \
             ON s.kind = ?1 AND s.grp = ?2 AND s.key = t.uid \
             WHERE t.uid IS NOT NULL AND t.path LIKE ?4 AND s.author != ?3 \
             AND NOT EXISTS (SELECT 1 FROM sync_state o WHERE o.kind = ?1 AND o.key = t.uid \
                 AND o.author = ?3) \
             AND NOT EXISTS (SELECT 1 FROM playlist_entries e WHERE e.track_id = t.id) \
             AND NOT EXISTS (SELECT 1 FROM history_entries h WHERE h.track_id = t.id)",
        )?;
        let stand_ins = format!("{PLACEHOLDER_PREFIX}%");
        let rows = stmt.query_map(params![Kind::Track.as_str(), EXISTS, own, stand_ins], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let aliases = has_aliases(tx)?;
    let mut gone = 0;
    for (id, uid, author) in candidates {
        if covered.contains(&uid) || !devices.contains(&shard::device_dir(&author)) {
            continue;
        }
        if aliases {
            let made: bool = tx
                .query_row(
                    "SELECT 1 FROM uid_aliases a JOIN sync_state s ON s.key = a.old_uid \
                     WHERE a.track_id = ?1 AND s.kind = ?2 AND s.author = ?3 LIMIT 1",
                    params![id, Kind::Track.as_str(), own],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if made {
                continue;
            }
        }
        tx.execute("DELETE FROM tracks WHERE id = ?1", [id])?;
        tx.execute(
            "DELETE FROM sync_state WHERE kind = ?1 AND key = ?2",
            params![Kind::Track.as_str(), uid],
        )?;
        gone += 1;
    }
    Ok(gone)
}

#[cfg(test)]
#[path = "arrived_tests.rs"]
mod tests;
