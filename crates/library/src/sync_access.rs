//! What the sync data layer (`fades-syncdata`) needs from a library: its
//! connection, to install the change journal and to read and write rows in
//! one transaction, and the NML key an entry keeps for a track.

use rusqlite::{Connection, Transaction, params};

use crate::{Library, Result, nml_io};

impl Library {
    /// The library's database connection, for `fades-syncdata`: it keeps the
    /// change journal (triggers and `sync_*` tables) in the same file and
    /// merges other devices' records in one transaction.
    pub fn sync_connection(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

/// The NML primary key a playlist entry keeps for `track` (what
/// `add_to_playlist` stores in `playlist_entries.key`).
pub fn entry_key_for_track(tx: &rusqlite::Transaction<'_>, track: i64) -> Result<String> {
    nml_io::primary_key_of(tx, track)
}

/// Takes `track` out of the collection with all it is in, as deleting it
/// does, inside the caller's transaction (which may have muted the journal).
pub fn drop_track(tx: &Transaction<'_>, track: i64) -> Result<()> {
    crate::maintenance::delete_track_rows(tx, track)
}

/// What on this device holds a track besides its collection: the playlists
/// and the sample sets. (Its plays do not: a history says what was, and
/// keeps nothing.)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeldIn {
    pub playlist: bool,
    pub sample_set: bool,
}

impl Library {
    /// What holds the track `id`.
    pub fn held_in(&self, id: i64) -> Result<HeldIn> {
        let any = |table: &str| -> Result<bool> {
            let sql = format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE track_id = ?1)");
            Ok(self.conn.query_row(&sql, [id], |r| r.get(0))?)
        };
        Ok(HeldIn {
            playlist: any("playlist_entries")?,
            sample_set: any("sample_cells")?,
        })
    }
}

/// A new identity for a playlist.
pub fn new_list_uuid() -> String {
    nml_io::new_uuid()
}

/// Whether the library has the tables of lists shared by someone else (it
/// has them once it synced).
fn has_shares(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sync_share_in')",
        [],
        |r| r.get(0),
    )?)
}

/// The rows of the lists someone else shared.
const SHARED_NODES: &str = "SELECT k.node_id FROM sync_node_keys k \
    JOIN sync_share_in s ON s.key = k.key";

/// Takes `track` out of the lists someone else shared, before it is deleted
/// from the collection: the person's own collection is theirs to change,
/// though the shared list itself is locked. Not an edit of the list, so the
/// journal is muted for it.
pub(crate) fn drop_shared_entries(tx: &Transaction<'_>, track: i64) -> Result<()> {
    if !has_shares(tx)? {
        return Ok(());
    }
    let muted: i64 = tx.query_row("SELECT muted FROM sync_mute", [], |r| r.get(0))?;
    tx.execute("UPDATE sync_mute SET muted = 1", [])?;
    tx.execute(
        &format!(
            "DELETE FROM playlist_entries WHERE track_id = ?1 AND node_id IN ({SHARED_NODES})"
        ),
        [track],
    )?;
    tx.execute("UPDATE sync_mute SET muted = ?1", params![muted])?;
    // Their records go too: an entry that is recorded and missing would be
    // told as removed at the next edit of the list, to a host that gave
    // Read and write.
    tx.execute(
        "DELETE FROM sync_state WHERE kind = 'entry' \
         AND substr(key, 1, instr(key, '/') - 1) IN (SELECT key FROM sync_share_in) \
         AND instr(key, '/u:' || (SELECT uid FROM tracks WHERE id = ?1) || '/') > 0",
        [track],
    )?;
    Ok(())
}

/// Runs `change` on the entries of list `node`. In a list someone else
/// shared it is not an edit of theirs: the journal is muted for it, as in
/// [`drop_shared_entries`].
pub(crate) fn as_shared_list(
    tx: &Transaction<'_>,
    node: i64,
    change: impl FnOnce(&Transaction<'_>) -> Result<()>,
) -> Result<()> {
    let shared = has_shares(tx)?
        && tx.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM ({SHARED_NODES}) WHERE node_id = ?1)"),
            [node],
            |r| r.get(0),
        )?;
    if !shared {
        return change(tx);
    }
    let muted: i64 = tx.query_row("SELECT muted FROM sync_mute", [], |r| r.get(0))?;
    tx.execute("UPDATE sync_mute SET muted = 1", [])?;
    change(tx)?;
    tx.execute("UPDATE sync_mute SET muted = ?1", params![muted])?;
    Ok(())
}

/// Forgets every share taken in, before the whole collection is replaced:
/// the lists go with it, and a host that still shares them sends them again.
pub(crate) fn release_shares(tx: &Transaction<'_>) -> Result<()> {
    if !has_shares(tx)? {
        return Ok(());
    }
    tx.execute_batch(
        "DELETE FROM sync_state WHERE (kind = 'node' AND key IN (SELECT key FROM sync_share_in)) \
             OR (kind = 'entry' AND substr(key, 1, instr(key, '/') - 1) IN (SELECT key FROM sync_share_in)); \
         DELETE FROM sync_files WHERE device IN (SELECT host FROM sync_share_in); \
         DELETE FROM sync_meta WHERE key LIKE 'share_manifest:%'; \
         DELETE FROM sync_share_in; DELETE FROM sync_share_tracks; DELETE FROM sync_local_nodes;",
    )?;
    Ok(())
}
