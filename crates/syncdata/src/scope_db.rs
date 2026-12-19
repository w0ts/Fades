//! The scope's side of the library file: the catalog a scope is resolved
//! against, the lists removed at another device's request, the collection
//! definitions other devices sent, and the filter each device's records were
//! last read with.

use std::collections::{BTreeMap, BTreeSet};

use fades_library::Library;
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};

use crate::capture_lists::node_key;
use crate::db;
use crate::error::Result;
use crate::project::Effects;
use crate::scope::{Catalog, CatalogList, ListKind};
use crate::scope_file::Filter;

/// A list's row: id, parent, name, kind and smart query.
type NodeRow = (i64, Option<i64>, String, String, Option<String>);

/// The lists, their tracks (playlists only: the app fills in what smart
/// lists match and the collections' members) and every track identity.
pub fn catalog(lib: &mut Library) -> Result<Catalog> {
    let conn = lib.sync_connection();
    db::install(conn)?;
    let tx = conn.transaction()?;
    let rows: Vec<NodeRow> = {
        let mut stmt =
            tx.prepare("SELECT id, parent, name, kind, query FROM nodes ORDER BY position, id")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    // Lists someone else shared are not this library's to offer or share.
    let theirs = crate::share_lock::marked(&tx)?;
    let mut out = Catalog::default();
    for (id, parent, name, kind, query) in rows {
        let Some(key) = node_key(&tx, id)?.filter(|k| !theirs.contains_key(k)) else {
            continue;
        };
        let parent = match parent {
            Some(p) => node_key(&tx, p)?,
            None => None,
        };
        let kind = match kind.as_str() {
            "folder" => ListKind::Folder,
            "smartlist" => ListKind::Smart,
            _ => ListKind::Playlist,
        };
        let tracks = if kind == ListKind::Playlist {
            entry_uids(&tx, id)?
        } else {
            BTreeSet::new()
        };
        let collections = query
            .as_deref()
            .filter(|_| kind == ListKind::Smart)
            .map_or_else(Vec::new, fades_library::smart::query_collections);
        out.lists.insert(
            key.clone(),
            CatalogList {
                key,
                id,
                name,
                kind,
                parent,
                query,
                tracks,
                collections,
                brought_by: Vec::new(),
            },
        );
    }
    out.tracks = track_uids(&tx)?.into_values().collect();
    tx.commit()?;
    Ok(out)
}

fn entry_uids(tx: &Transaction<'_>, node: i64) -> Result<BTreeSet<String>> {
    let mut stmt = tx.prepare_cached(
        "SELECT t.uid FROM playlist_entries e JOIN tracks t ON t.id = e.track_id \
         WHERE e.node_id = ?1 AND t.uid IS NOT NULL",
    )?;
    let rows = stmt.query_map([node], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every track's row and identity (tracks without one are left out).
pub fn track_uids(conn: &Connection) -> Result<BTreeMap<i64, String>> {
    let mut stmt = conn.prepare("SELECT id, uid FROM tracks WHERE uid IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The identities the track `row` also answers for: those of the files
/// merged into it, and those it went by before.
pub fn earlier_uids(conn: &Connection, row: i64) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT old_uid FROM uid_aliases WHERE track_id = ?1 ORDER BY old_uid")?;
    let rows = stmt.query_map([row], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every track that has its audio file here: identity, path and size in
/// bytes (as far as known). Stand-in rows are left out.
pub fn audio_files(conn: &Connection) -> Result<Vec<(String, String, u64)>> {
    let mut stmt = conn.prepare(
        "SELECT uid, path, COALESCE(filesize_kib, 0) FROM tracks \
         WHERE uid IS NOT NULL AND path NOT LIKE 'fades-sync:%'",
    )?;
    let rows = stmt.query_map([], |r| {
        let kib: i64 = r.get(2)?;
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            u64::try_from(kib).unwrap_or(0) * 1024,
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The lists removed here because another device's user asked: they are
/// not brought back from the registers until a scope holds them again.
pub(crate) fn removed(conn: &Connection) -> Result<BTreeSet<String>> {
    let mut stmt = conn.prepare("SELECT key FROM sync_removed")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Lets a list come back (a scope holds it again).
pub(crate) fn forget_removed(tx: &Transaction<'_>, key: &str) -> Result<()> {
    tx.prepare_cached("DELETE FROM sync_removed WHERE key = ?1")?
        .execute([key])?;
    Ok(())
}

/// The local rows of the list `key`.
fn local_ids(tx: &Transaction<'_>, key: &str) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare_cached(
        "SELECT k.node_id FROM sync_node_keys k JOIN nodes n ON n.id = k.node_id WHERE k.key = ?1",
    )?;
    let rows = stmt.query_map([key], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// How many rows the lists `keys` have here, with their entries: what
/// [`remove_lists`] takes away at most.
pub(crate) fn rows_of(conn: &Connection, keys: &BTreeSet<String>) -> Result<usize> {
    let mut rows = 0;
    for key in keys {
        let n: i64 = conn.query_row(
            "SELECT COUNT(DISTINCT n.id) + COUNT(e.rowid) FROM sync_node_keys k \
             JOIN nodes n ON n.id = k.node_id \
             LEFT JOIN playlist_entries e ON e.node_id = n.id WHERE k.key = ?1",
            [key],
            |r| r.get(0),
        )?;
        rows += usize::try_from(n).unwrap_or(0);
    }
    Ok(rows)
}

/// Removes the lists `keys` from this library only (the caller mutes the
/// journal, so nothing of it travels): their entries, then the lists, the
/// deepest first. A folder that still holds a list not being removed stays.
/// Track rows and files are never touched. Each removed list is kept in
/// `sync_removed`.
pub(crate) fn remove_lists(
    tx: &Transaction<'_>,
    keys: &BTreeSet<String>,
    fx: &mut Effects,
) -> Result<()> {
    let mut ids: Vec<(i64, String)> = Vec::new();
    for key in keys {
        ids.extend(local_ids(tx, key)?.into_iter().map(|id| (id, key.clone())));
    }
    let doomed: BTreeSet<i64> = ids.iter().map(|(id, _)| *id).collect();
    let mut left: BTreeSet<i64> = doomed.clone();
    // Children before parents: a pass removes what holds nothing that stays.
    while !left.is_empty() {
        let mut progressed = false;
        for (id, key) in &ids {
            if !left.contains(id) {
                continue;
            }
            let kids: Vec<i64> = {
                let mut stmt = tx.prepare_cached("SELECT id FROM nodes WHERE parent = ?1")?;
                let rows = stmt.query_map([id], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            if kids.iter().any(|k| left.contains(k)) {
                continue;
            }
            left.remove(id);
            progressed = true;
            if kids.iter().any(|k| !doomed.contains(k)) {
                continue;
            }
            fx.entries_removed +=
                tx.execute("DELETE FROM playlist_entries WHERE node_id = ?1", [id])?;
            tx.execute("DELETE FROM nodes WHERE id = ?1", [id])?;
            tx.execute("DELETE FROM sync_node_keys WHERE node_id = ?1", [id])?;
            tx.execute(
                "INSERT OR IGNORE INTO sync_removed (key) VALUES (?1)",
                [key],
            )?;
            fx.nodes_removed += 1;
        }
        if !progressed {
            break;
        }
    }
    Ok(())
}

/// The filter a device's records were last read with (`None`: never read
/// with one, which is the whole library, as before scopes). One this
/// version cannot read counts as nothing taken, so the files are read again.
pub(crate) fn seen(conn: &Connection, device: &str) -> Result<Option<Filter>> {
    Ok(db::meta(conn, &format!("scope_seen:{device}"))?
        .map(|t| serde_json::from_str(&t).unwrap_or_else(|_| Filter::nothing())))
}

pub(crate) fn set_seen(conn: &Connection, device: &str, filter: &Filter) -> Result<()> {
    db::set_meta(
        conn,
        &format!("scope_seen:{device}"),
        &serde_json::to_string(filter).unwrap_or_default(),
    )
}

/// Keeps the collection definitions `device` sent (replacing its earlier
/// ones).
pub(crate) fn store_collections(
    tx: &Transaction<'_>,
    device: &str,
    collections: &BTreeMap<String, BTreeSet<String>>,
) -> Result<()> {
    let text = serde_json::to_string(collections).unwrap_or_default();
    let key = format!("scope_collections:{device}");
    if db::meta(tx, &key)?.as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    tx.execute("DELETE FROM sync_collections WHERE source = ?1", [device])?;
    for (name, members) in collections {
        for uid in members {
            tx.execute(
                "INSERT OR IGNORE INTO sync_collections (source, name, uid) VALUES (?1, ?2, ?3)",
                params![device, name, uid],
            )?;
        }
    }
    db::set_meta(tx, &key, &text)
}

/// The collections other devices sent, by name, with the rows of their
/// members here: what a smart list's collection rule needs when the
/// collection's folders are on another device. Names compare as the rules
/// do (any case); members of the same name from several devices add up.
pub fn synced_collections(conn: &Connection) -> Result<BTreeMap<String, BTreeSet<i64>>> {
    collections_from(conn, None)
}

/// Like [`synced_collections`], but only what the devices in `listed` (their
/// records directory names, see `shard::device_dir`) sent: a device that left
/// the list, or this one, brings nothing, whatever rows an earlier version
/// left behind.
pub fn synced_collections_of(
    conn: &Connection,
    listed: &BTreeSet<String>,
) -> Result<BTreeMap<String, BTreeSet<i64>>> {
    collections_from(conn, Some(listed))
}

/// Drops the collection definitions of every device not in `keep` (and the
/// remembered copy of what it sent). Only these rows: nothing else is touched.
pub(crate) fn forget_collections_except(
    tx: &Transaction<'_>,
    keep: &BTreeSet<String>,
) -> Result<()> {
    for source in stale_collection_sources(tx, keep)? {
        tx.execute("DELETE FROM sync_collections WHERE source = ?1", [&source])?;
        tx.execute(
            "DELETE FROM sync_meta WHERE key = ?1",
            [format!("scope_collections:{source}")],
        )?;
    }
    Ok(())
}

/// The devices holding collection rows that are not in `keep`.
pub(crate) fn stale_collection_sources(
    conn: &Connection,
    keep: &BTreeSet<String>,
) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT source FROM sync_collections")?;
    let all = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(all.into_iter().filter(|s| !keep.contains(s)).collect())
}

fn collections_from(
    conn: &Connection,
    listed: Option<&BTreeSet<String>>,
) -> Result<BTreeMap<String, BTreeSet<i64>>> {
    let installed: Option<String> = conn
        .query_row(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'sync_collections'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if installed.is_none() {
        return Ok(BTreeMap::new());
    }
    let mut stmt = conn.prepare(
        "SELECT c.name, t.id, c.source FROM sync_collections c \
         JOIN tracks t ON t.uid = c.uid \
         UNION SELECT c.name, t.id, c.source FROM sync_collections c \
         JOIN uid_aliases a ON a.old_uid = c.uid JOIN tracks t ON t.id = a.track_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    for row in rows {
        let (name, id, source) = row?;
        if listed.is_some_and(|l| !l.contains(&source)) {
            continue;
        }
        let slot = out
            .keys()
            .find(|n| n.trim().eq_ignore_ascii_case(name.trim()))
            .cloned()
            .unwrap_or(name);
        out.entry(slot).or_default().insert(id);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use fades_library::NodeKind;

    use super::*;

    #[test]
    fn removing_a_folder_keeps_it_while_it_holds_a_list_that_stays() {
        let mut lib = Library::open_in_memory().expect("lib");
        let folder = lib
            .create_node(None, NodeKind::Folder, "F", None)
            .expect("f");
        let gone = lib
            .create_node(Some(folder), NodeKind::Playlist, "Gone", None)
            .expect("p");
        let stays = lib
            .create_node(Some(folder), NodeKind::Playlist, "Stays", None)
            .expect("p");
        let cat = catalog(&mut lib).expect("catalog");
        let key_of = |id: i64| {
            cat.lists
                .values()
                .find(|l| l.id == id)
                .map(|l| l.key.clone())
                .expect("key")
        };
        let keys: BTreeSet<String> = [key_of(folder), key_of(gone)].into();
        let conn = lib.sync_connection();
        let tx = conn.transaction().expect("tx");
        let mut fx = Effects::default();
        remove_lists(&tx, &keys, &mut fx).expect("remove");
        tx.commit().expect("commit");
        assert_eq!(fx.nodes_removed, 1);
        let left: Vec<i64> = {
            let mut stmt = conn.prepare("SELECT id FROM nodes ORDER BY id").expect("q");
            stmt.query_map([], |r| r.get(0))
                .expect("rows")
                .collect::<rusqlite::Result<_>>()
                .expect("ids")
        };
        assert_eq!(left, vec![folder, stays]);
        assert_eq!(removed(conn).expect("removed"), [key_of(gone)].into());
    }
}
