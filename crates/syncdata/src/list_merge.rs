//! Two lists of the same name made one (a name conflict between two own
//! devices answered with Merge, see `pair`): the device that holds the list
//! that goes adds it to the one that stays, as an ordinary edit of its
//! library, which then travels like any other.

use fades_library::Library;
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::error::Result;
use crate::scope::{CatalogList, ListKind};
use crate::scope_db;

/// What a due merge of two lists does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Everything in the list that goes is added to the one that stays.
    Join,
    /// They cannot be one list without losing something (a smart list and
    /// a playlist, or two smart lists with other rules): the one that goes
    /// stays too, under a name of its own.
    Rename,
    /// Nothing left to do.
    Nothing,
}

fn step(gone: &CatalogList, stays: &CatalogList) -> Step {
    let same_content = match (gone.kind, stays.kind) {
        (ListKind::Smart, ListKind::Smart) => gone.query == stays.query,
        (a, b) => a == b,
    };
    let same_name = gone.name.trim().to_lowercase() == stays.name.trim().to_lowercase();
    match (same_content, same_name) {
        (true, _) => Step::Join,
        (false, true) => Step::Rename,
        (false, false) => Step::Nothing,
    }
}

/// A merge that is due: the rows of the list that goes and of the one that
/// stays, their kind, and what to do.
struct Due {
    gone: i64,
    stays: i64,
    kind: ListKind,
    step: Step,
}

/// The merge of the list `from` into `into`, once both are here.
fn due(lib: &mut Library, from: &str, into: &str) -> Result<Option<Due>> {
    if from == into {
        return Ok(None);
    }
    let catalog = scope_db::catalog(lib)?;
    let (Some(gone), Some(stays)) = (catalog.lists.get(from), catalog.lists.get(into)) else {
        return Ok(None);
    };
    let step = step(gone, stays);
    Ok((step != Step::Nothing).then_some(Due {
        gone: gone.id,
        stays: stays.id,
        kind: gone.kind,
        step,
    }))
}

/// Whether merging the list `from` into `into` would change the library
/// now: the caller keeps a copy of it first.
pub fn is_due(lib: &mut Library, from: &str, into: &str) -> Result<bool> {
    Ok(due(lib, from, into)?.is_some())
}

/// Adds the list `from` to the list `into` (both by sync key) and removes
/// `from`: a playlist's entries not in `into` yet are appended in their
/// order with their comments (those whose track is not in the library too),
/// and its note; a folder's lists move into `into`. Two lists that cannot
/// be one without losing something both stay, `from` under another name.
/// Track rows and files are never touched. `Ok(false)` while there is
/// nothing to do (either list is not here).
pub fn merge_list_into(lib: &mut Library, from: &str, into: &str) -> Result<bool> {
    let Some(due) = due(lib, from, into)? else {
        return Ok(false);
    };
    if due.step == Step::Rename {
        let name_apart = apart(lib, due.gone)?;
        lib.rename_node(due.gone, &name_apart)?;
        return Ok(true);
    }
    if due.kind == ListKind::Folder {
        for child in children(lib.sync_connection(), due.gone)? {
            lib.move_node(child, Some(due.stays))?;
        }
    } else {
        join_entries(lib.sync_connection(), due.gone, due.stays)?;
    }
    lib.delete_node(due.gone)?;
    Ok(true)
}

/// A free name for `node`, different from the one it has.
fn apart(lib: &mut Library, node: i64) -> Result<String> {
    let (parent, name): (Option<i64>, String) = lib.sync_connection().query_row(
        "SELECT parent, name FROM nodes WHERE id = ?1",
        [node],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(lib.unique_node_name(parent, &format!("{name} 2"))?)
}

fn children(conn: &Connection, node: i64) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare("SELECT id FROM nodes WHERE parent = ?1 ORDER BY position")?;
    let rows = stmt.query_map([node], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One entry: its track (when it is in the library), key and comment.
type EntryRow = (Option<i64>, String, Option<String>);

fn entries(conn: &Connection, node: i64) -> Result<Vec<EntryRow>> {
    let mut stmt = conn.prepare(
        "SELECT track_id, key, comment FROM playlist_entries WHERE node_id = ?1 ORDER BY position",
    )?;
    let rows = stmt.query_map([node], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether `a` and `b` are the same track in a list.
fn same_entry(a: &EntryRow, b: &EntryRow) -> bool {
    match (a.0, b.0) {
        (Some(x), Some(y)) => x == y,
        (None, None) => a.1 == b.1,
        _ => false,
    }
}

/// Appends the entries (and the note) of playlist `gone` that `stays` does
/// not have; a comment fills in where `stays` has none for that track.
fn join_entries(conn: &mut Connection, gone: i64, stays: i64) -> Result<()> {
    let tx = conn.transaction()?;
    let mut there = entries(&tx, stays)?;
    let mut position: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_entries WHERE node_id = ?1",
        [stays],
        |r| r.get(0),
    )?;
    for entry in entries(&tx, gone)? {
        if there.iter().any(|t| same_entry(t, &entry)) {
            if let (Some(track), Some(comment)) = (entry.0, &entry.2) {
                tx.execute(
                    "UPDATE playlist_entries SET comment = ?3 \
                     WHERE node_id = ?1 AND track_id = ?2 AND COALESCE(comment, '') = ''",
                    params![stays, track, comment],
                )?;
            }
            continue;
        }
        tx.execute(
            "INSERT INTO playlist_entries (node_id, position, track_id, key, comment) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![stays, position, entry.0, entry.1, entry.2],
        )?;
        position += 1;
        there.push(entry);
    }
    join_notes(&tx, gone, stays)?;
    tx.commit()?;
    Ok(())
}

/// Adds the note of `gone` under the one of `stays`, unless it is there.
fn join_notes(conn: &Connection, gone: i64, stays: i64) -> Result<()> {
    let note = |node: i64| -> Result<String> {
        let text: Option<Option<String>> = conn
            .query_row("SELECT notes FROM nodes WHERE id = ?1", [node], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(text.flatten().unwrap_or_default())
    };
    let (theirs, ours) = (note(gone)?, note(stays)?);
    if theirs.is_empty() || ours.contains(&theirs) {
        return Ok(());
    }
    let both = if ours.is_empty() {
        theirs
    } else {
        format!("{ours}\n{theirs}")
    };
    conn.execute(
        "UPDATE nodes SET notes = ?2 WHERE id = ?1",
        params![stays, both],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use fades_library::NodeKind;

    use super::*;

    fn key_of(lib: &mut Library, name: &str) -> String {
        let cat = scope_db::catalog(lib).expect("catalog");
        cat.lists
            .values()
            .find(|l| l.name == name)
            .map(|l| l.key.clone())
            .expect(name)
    }

    #[test]
    fn the_list_that_goes_adds_its_tracks_in_order_once_and_leaves() {
        let mut lib = Library::open_in_memory().expect("lib");
        let mut ids = Vec::new();
        for uid in ["u1", "u2", "u3"] {
            lib.sync_connection()
                .execute(
                    "INSERT INTO tracks (path, uid) VALUES (?1, ?2)",
                    [format!("/m/{uid}.mp3"), uid.to_owned()],
                )
                .expect("track");
            ids.push(lib.sync_connection().last_insert_rowid());
        }
        let stays = lib
            .create_node(None, NodeKind::Playlist, "Ingrid", None)
            .expect("stays");
        let goes = lib
            .create_node(None, NodeKind::Playlist, "Ingrid", None)
            .expect("goes");
        lib.add_to_playlist(stays, &[ids[1]]).expect("one");
        lib.add_to_playlist(goes, &[ids[2], ids[1], ids[0]])
            .expect("three");
        lib.sync_connection()
            .execute("UPDATE nodes SET uuid = 'k-goes' WHERE id = ?1", [goes])
            .expect("key");
        lib.sync_connection()
            .execute("UPDATE nodes SET uuid = 'k-stays' WHERE id = ?1", [stays])
            .expect("key");
        assert!(!merge_list_into(&mut lib, "k-goes", "k-not-here").expect("waits"));
        assert!(merge_list_into(&mut lib, "k-goes", "k-stays").expect("merged"));
        let entries: Vec<i64> = {
            let conn = lib.sync_connection();
            let mut stmt = conn
                .prepare(
                    "SELECT track_id FROM playlist_entries WHERE node_id = ?1 ORDER BY position",
                )
                .expect("q");
            stmt.query_map([stays], |r| r.get(0))
                .expect("rows")
                .collect::<rusqlite::Result<_>>()
                .expect("ids")
        };
        assert_eq!(entries, [ids[1], ids[2], ids[0]]);
        assert_eq!(key_of(&mut lib, "Ingrid"), "k-stays");
        let lists: i64 = lib
            .sync_connection()
            .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))
            .expect("count");
        assert_eq!(lists, 1);
    }

    /// A list with its sync key.
    fn list(lib: &mut Library, kind: NodeKind, name: &str, query: Option<&str>, key: &str) -> i64 {
        let id = lib.create_node(None, kind, name, None).expect("node");
        lib.sync_connection()
            .execute(
                "UPDATE nodes SET uuid = ?2, query = ?3 WHERE id = ?1",
                params![id, key, query],
            )
            .expect("key");
        id
    }

    #[test]
    fn missing_tracks_comments_and_the_note_come_along() {
        let mut lib = Library::open_in_memory().expect("lib");
        let stays = list(&mut lib, NodeKind::Playlist, "Set", None, "k-a");
        let goes = list(&mut lib, NodeKind::Playlist, "Set", None, "k-b");
        let conn = lib.sync_connection();
        conn.execute(
            "INSERT INTO playlist_entries (node_id, position, track_id, key, comment) \
             VALUES (?1, 0, NULL, 'not in the library', 'bring the record')",
            [goes],
        )
        .expect("entry");
        conn.execute("UPDATE nodes SET notes = 'warm up' WHERE id = ?1", [goes])
            .expect("note");
        assert!(is_due(&mut lib, "k-b", "k-a").expect("due"));
        assert!(merge_list_into(&mut lib, "k-b", "k-a").expect("merged"));
        assert!(!is_due(&mut lib, "k-b", "k-a").expect("done"));
        let conn = lib.sync_connection();
        assert_eq!(
            entries(conn, stays).expect("entries"),
            [(
                None,
                "not in the library".to_owned(),
                Some("bring the record".to_owned())
            )]
        );
        let note: String = conn
            .query_row("SELECT notes FROM nodes WHERE id = ?1", [stays], |r| {
                r.get(0)
            })
            .expect("note");
        assert_eq!(note, "warm up");
    }

    #[test]
    fn lists_that_cannot_be_one_both_stay() {
        let mut lib = Library::open_in_memory().expect("lib");
        list(
            &mut lib,
            NodeKind::Smartlist,
            "Fast",
            Some("bpm>140"),
            "k-a",
        );
        list(&mut lib, NodeKind::Playlist, "Fast", None, "k-b");
        list(
            &mut lib,
            NodeKind::Smartlist,
            "fast",
            Some("bpm>150"),
            "k-c",
        );
        for goes in ["k-b", "k-c"] {
            assert!(merge_list_into(&mut lib, goes, "k-a").expect("renamed"));
            assert!(!merge_list_into(&mut lib, goes, "k-a").expect("once"));
        }
        let cat = scope_db::catalog(&mut lib).expect("catalog");
        assert_eq!(cat.lists.len(), 3);
        assert_eq!(cat.lists["k-a"].name, "Fast");
        assert_eq!(cat.lists["k-c"].query.as_deref(), Some("bpm>150"));
    }
}
