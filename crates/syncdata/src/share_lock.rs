//! The lock on playlists someone else shared with this device: the tables
//! that say which lists came from whom, and the triggers that refuse an
//! edit of them below every screen.
//!
//! The triggers live in the library file, so they hold for every connection
//! and every code path that edits the library, not only the ones that look
//! first. They stand aside while the journal is muted: that is a merge
//! writing what the host sent (or this device clearing a share away), never
//! an edit of the person. What follows the access level:
//!
//! - a list's place and existence are the host's, at every level;
//! - its entries (add, remove, reorder, comment), and a playlist's name and
//!   notes, are locked unless the share is Read and write.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};

use crate::error::Result;

/// The local folder the shared lists show in. It is of this device only: it
/// has no sync identity.
pub const FOLDER_NAME: &str = "Shared with me";

/// The access level that lets this device change a playlist: its entries,
/// name and notes (anything else is Read only).
pub const READ_WRITE: &str = "read_write";
/// The narrowest access level.
pub const READ: &str = "read";

/// What the refused edit says.
const REFUSED: &str = "Shared with you read only: it cannot be changed.";

pub(crate) const TABLES: &str = r"
CREATE TABLE IF NOT EXISTS sync_share_in (
    key TEXT PRIMARY KEY, host TEXT NOT NULL, host_name TEXT NOT NULL,
    access TEXT NOT NULL, state TEXT NOT NULL, picked INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_share_tracks (uid TEXT PRIMARY KEY, host TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_local_nodes (node_id INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS sync_share_theirs (
    guest TEXT NOT NULL, uid TEXT NOT NULL, brought INTEGER NOT NULL,
    PRIMARY KEY (guest, uid)
) WITHOUT ROWID;
";

/// A share with this access lets this device edit the list's entries.
pub fn entries_editable(access: &str) -> bool {
    access == READ_WRITE
}

/// SQL: node `id` came from a share (`more`: a further condition on the
/// mark `s`).
fn marked_sql(id: &str, more: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM sync_node_keys k JOIN sync_share_in s ON s.key = k.key \
         WHERE k.node_id = {id}{more})"
    )
}

/// SQL: node `id` is the host's, or the local folder they show in.
fn guarded_sql(id: &str) -> String {
    format!(
        "({} OR EXISTS (SELECT 1 FROM sync_local_nodes l WHERE l.node_id = {id}))",
        marked_sql(id, "")
    )
}

fn refuse(name: &str, event: &str, table: &str, when: &str) -> String {
    format!(
        "CREATE TRIGGER IF NOT EXISTS {name} BEFORE {event} ON {table} \
         WHEN (SELECT muted FROM sync_mute) = 0 AND ({when}) \
         BEGIN SELECT RAISE(ABORT, '{REFUSED}'); END;\n"
    )
}

pub(crate) fn triggers() -> String {
    let locked = |id: &str| marked_sql(id, &format!(" AND s.access <> '{READ_WRITE}'"));
    // Never changed here, and changed only in a playlist shared Read and
    // write.
    let shape = "OLD.kind IS NOT NEW.kind OR OLD.query IS NOT NEW.query OR \
                 OLD.parent IS NOT NEW.parent";
    let words = "OLD.name IS NOT NEW.name OR OLD.notes IS NOT NEW.notes";
    let writable = format!(
        "OLD.kind = 'playlist' AND {}",
        marked_sql("OLD.id", &format!(" AND s.access = '{READ_WRITE}'"))
    );
    // The one of an earlier version, which locked names at every level.
    let mut sql = String::from("DROP TRIGGER IF EXISTS share_lock_node_upd;\n");
    sql += &refuse(
        "share_lock_node_ins",
        "INSERT",
        "nodes",
        &guarded_sql("NEW.parent"),
    );
    sql += &refuse(
        "share_lock_node_change",
        "UPDATE OF name, kind, query, notes, parent",
        "nodes",
        &format!(
            "({} AND (({shape}) OR (({words}) AND NOT ({writable})))) \
             OR (OLD.parent IS NOT NEW.parent AND {})",
            guarded_sql("OLD.id"),
            guarded_sql("NEW.parent")
        ),
    );
    sql += &refuse(
        "share_lock_node_del",
        "DELETE",
        "nodes",
        &guarded_sql("OLD.id"),
    );
    sql += &refuse(
        "share_lock_entry_ins",
        "INSERT",
        "playlist_entries",
        &locked("NEW.node_id"),
    );
    sql += &refuse(
        "share_lock_entry_upd",
        "UPDATE OF node_id, position, comment",
        "playlist_entries",
        &format!("{} OR {}", locked("OLD.node_id"), locked("NEW.node_id")),
    );
    sql += &refuse(
        "share_lock_entry_del",
        "DELETE",
        "playlist_entries",
        &locked("OLD.node_id"),
    );
    sql += "CREATE TRIGGER IF NOT EXISTS share_local_node_gone AFTER DELETE ON nodes \
            BEGIN DELETE FROM sync_local_nodes WHERE node_id = OLD.id; END;\n";
    sql
}

/// Whether the sharing tables exist yet (before the first round they do
/// not).
pub(crate) fn has_tables(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'sync_share_theirs')",
        [],
        |r| r.get(0),
    )?)
}

/// The sync keys of the lists that came from someone else, with the access
/// each has.
pub(crate) fn marked(conn: &Connection) -> Result<BTreeMap<String, String>> {
    let mut stmt = conn.prepare_cached("SELECT key, access FROM sync_share_in")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether node `id` is the local folder of the shared lists.
pub(crate) fn is_local(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM sync_local_nodes WHERE node_id = ?1)")?
        .query_row([id], |r| r.get(0))?)
}

fn existing_folder(conn: &Connection) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT n.id FROM sync_local_nodes l JOIN nodes n ON n.id = l.node_id \
             ORDER BY n.id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

/// The local folder of the shared lists, made when there is none. The
/// journal must be muted.
pub(crate) fn folder(tx: &Transaction<'_>) -> Result<i64> {
    if let Some(id) = existing_folder(tx)? {
        return Ok(id);
    }
    tx.execute(
        "INSERT INTO nodes (parent, position, kind, name, uuid, query) \
         SELECT NULL, COALESCE(MAX(position) + 1, 0), 'folder', ?1, NULL, NULL \
         FROM nodes WHERE parent IS NULL",
        [FOLDER_NAME],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT OR REPLACE INTO sync_local_nodes (node_id) VALUES (?1)",
        params![id],
    )?;
    Ok(id)
}

/// Removes the local folder once nothing is in it. The journal must be
/// muted.
pub(crate) fn drop_empty_folder(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "DELETE FROM nodes WHERE id IN (SELECT node_id FROM sync_local_nodes) \
         AND NOT EXISTS (SELECT 1 FROM nodes c WHERE c.parent = nodes.id)",
        [],
    )?;
    Ok(())
}
