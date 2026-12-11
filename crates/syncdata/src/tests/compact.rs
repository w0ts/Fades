//! `compact`: dropping the old registers of former identities changes
//! nothing that devices or friends see (every story is told twice, with and
//! without it, and must end the same), and the one-time run on a library of
//! an earlier version keeps everything.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use super::*;
use crate::compact::{self, Outcome, Report, Stop, keep_all};
use crate::scope_db;
use crate::share_export::{self, GuestShare, ShareList};
use crate::share_in::Gate;

const A: &str = "DEV-A";
const B: &str = "DEV-B";
const G: &str = "DEV-G";

/// One run at a time: the run in progress is a single global.
static ONE_RUN: Mutex<()> = Mutex::new(());

fn pause() {
    sleep(Duration::from_millis(8));
}

/// The track takes a new identity, as when one is burned into its file.
fn move_track(d: &mut Dev, old: &str, new: &str) {
    let id = d.track_id(old).expect("track");
    let conn = d.lib.sync_connection();
    conn.execute(
        "INSERT OR IGNORE INTO uid_aliases (old_uid, track_id) VALUES (?1, ?2)",
        params![old, id],
    )
    .expect("alias");
    conn.execute("UPDATE tracks SET uid = ?2 WHERE id = ?1", params![id, new])
        .expect("move");
}

/// A and B in step, B with a file of its own for the track `old`, which is
/// rated and in the playlist "Set".
fn pair() -> [Dev; 2] {
    let mut devs = [Dev::new(A), Dev::new(B)];
    devs[0].add_track("old", "Track");
    devs[0].add_track("other", "Other");
    devs[0].set_rating("old", 2);
    let list = devs[0].playlist("Set");
    let ids: Vec<i64> = ["old", "other"]
        .iter()
        .filter_map(|u| devs[0].track_id(u))
        .collect();
    devs[0].lib.add_to_playlist(list, &ids).expect("add");
    settle(&mut devs);
    devs[1]
        .lib
        .sync_connection()
        .execute(
            "UPDATE tracks SET path = '/b/real.mp3' WHERE uid = 'old'",
            [],
        )
        .expect("path");
    devs
}

/// A snapshot without the lists' random keys.
fn plain(d: &mut Dev) -> String {
    let mut doc: Value = serde_json::from_str(&d.snap()).expect("json");
    for node in doc["nodes"].as_array_mut().expect("nodes") {
        let node = node.as_object_mut().expect("node");
        node.remove("key");
        node.remove("parent");
    }
    doc.to_string()
}

fn registers(d: &mut Dev, uid: &str) -> Vec<String> {
    let conn = d.lib.sync_connection();
    let mut stmt = conn
        .prepare("SELECT grp FROM sync_state WHERE kind = 'track' AND key = ?1 ORDER BY grp")
        .expect("query");
    stmt.query_map([uid], |r| r.get(0))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("groups")
}

/// Tells `story` keeping every register and dropping the old ones: what
/// every device holds at the end is the same.
fn same_either_way(story: fn() -> Vec<Dev>) -> Vec<Dev> {
    keep_all::ON.set(true);
    let kept: Vec<String> = story().iter_mut().map(plain).collect();
    keep_all::ON.set(false);
    let mut devs = story();
    let dropped: Vec<String> = devs.iter_mut().map(plain).collect();
    assert_eq!(kept, dropped);
    devs
}

#[test]
fn a_move_leaves_only_the_tombstone_of_the_former_identity() {
    let mut devs = same_either_way(|| {
        let mut devs = pair();
        move_track(&mut devs[0], "old", "new");
        settle(&mut devs);
        devs.into()
    });
    for d in &mut devs {
        assert_eq!(registers(d, "old"), ["@"], "{}", d.id);
        assert!(registers(d, "new").len() > 5);
    }
    assert_eq!(plain(&mut devs[0]), plain(&mut devs[1]));
}

#[test]
fn a_device_that_edits_the_old_identity_after_the_move() {
    same_either_way(|| {
        let mut devs = pair();
        move_track(&mut devs[0], "old", "new");
        devs[0].export();
        pause();
        devs[1].set_rating("old", 5);
        settle(&mut devs);
        devs.into()
    });
}

#[test]
fn a_device_whose_edit_of_the_old_identity_is_older_than_the_move() {
    let mut devs = same_either_way(|| {
        let mut devs = pair();
        devs[1].set_rating("old", 4);
        devs[1].set_title("old", "Renamed on B");
        devs[1].export();
        pause();
        move_track(&mut devs[0], "old", "new");
        settle(&mut devs);
        devs.into()
    });
    // What arrived late for the former identity is dropped again.
    assert_eq!(registers(&mut devs[0], "old"), ["@"]);
}

#[test]
fn a_device_that_deletes_the_old_identity_before_it_hears_of_the_move() {
    for later in [false, true] {
        let story = if later {
            || {
                let mut devs = pair();
                move_track(&mut devs[0], "old", "new");
                devs[0].export();
                pause();
                devs[1].delete_track("old");
                settle(&mut devs);
                Vec::from(devs)
            }
        } else {
            || {
                let mut devs = pair();
                devs[1].delete_track("old");
                devs[1].export();
                pause();
                move_track(&mut devs[0], "old", "new");
                settle(&mut devs);
                Vec::from(devs)
            }
        };
        same_either_way(story);
    }
}

#[test]
fn a_moved_track_deleted_before_the_other_device_syncs() {
    same_either_way(|| {
        let mut devs = pair();
        move_track(&mut devs[0], "old", "new");
        devs[0].export();
        pause();
        devs[0].delete_track("new");
        settle(&mut devs);
        devs.into()
    });
}

#[test]
fn a_third_device_that_joins_after_two_moves_with_a_file_of_the_first_identity() {
    same_either_way(|| {
        let mut devs: Vec<Dev> = pair().into();
        move_track(&mut devs[0], "old", "mid");
        settle(&mut devs);
        pause();
        move_track(&mut devs[0], "mid", "new");
        // Rewritten files: what was dropped is not in them any more.
        let root = devs[0].root().to_path_buf();
        Exporter::new(A, root)
            .run(
                &mut devs[0].lib,
                ExportOptions {
                    identify: false,
                    compact: true,
                },
                &CancelToken::new(),
            )
            .expect("export");
        settle(&mut devs);
        let mut c = Dev::new("DEV-C");
        c.add_track("old", "C's file");
        devs.push(c);
        settle(&mut devs);
        devs
    });
}

fn list_key(d: &mut Dev, name: &str) -> String {
    scope_db::catalog(&mut d.lib)
        .expect("catalog")
        .lists
        .into_values()
        .find(|l| l.name == name)
        .map(|l| l.key)
        .expect("list")
}

/// A shares "Set" with the friend G, who takes it in.
fn share(a: &mut Dev, g: &mut Dev) {
    a.export();
    let out = GuestShare {
        guest: G.to_owned(),
        host_name: "Ana".to_owned(),
        folder: "f".to_owned(),
        dir: a.root().join("share-out"),
        lists: vec![ShareList {
            key: list_key(a, "Set"),
            access: "read".to_owned(),
            since: 0,
        }],
    };
    share_export::export(&mut a.lib, A, &out).expect("cut");
    let gate = Gate {
        accepted: out.lists.iter().map(|l| l.key.clone()).collect(),
        host: A.to_owned(),
        mine: [G.to_owned()].into(),
    };
    let options = ImportOptions {
        backup_dir: Some(g.root().join("backups")),
        confirmed: true,
        device_name: G.to_owned(),
    };
    Importer::new(G, &out.dir)
        .with_gate(gate)
        .run(&mut g.lib, &options, &CancelToken::new())
        .expect("receive");
}

#[test]
fn a_friend_gets_the_same_before_and_after_a_move() {
    same_either_way(|| {
        let [mut a, b] = pair();
        let mut fresh = Dev::new(G);
        let mut owner = Dev::new(G);
        owner.add_track("old", "The friend's own copy");
        owner.export();
        share(&mut a, &mut fresh);
        share(&mut a, &mut owner);
        pause();
        move_track(&mut a, "old", "new");
        share(&mut a, &mut fresh);
        share(&mut a, &mut owner);
        vec![a, b, fresh, owner]
    });
}

// ------------------------------------------------- the run on an old library

/// A library file as an earlier version left it: `sync_state` without row
/// ids, stored transients, a track that moved.
fn old_library(path: &Path) {
    let mut lib = Library::open(path).expect("library");
    crate::db::install(lib.sync_connection()).expect("install");
    let conn = lib.sync_connection();
    conn.execute_batch(&format!(
        "DROP TABLE sync_state; CREATE TABLE sync_state ({}) WITHOUT ROWID; {}",
        crate::db::STATE_COLUMNS,
        crate::db::STATE_INDEX
    ))
    .expect("old table");
    conn.execute_batch(
        "INSERT INTO tracks (id, path, title, uid) VALUES (1, '/m/a.mp3', 'A', 'new');
         INSERT INTO sync_meta (key, value) VALUES ('device', 'DEV-A'), ('exported_seq', '100');
         INSERT INTO sync_state VALUES
           ('track', 'old', '@', '0000000000000200-00000000-DEV-A',
            '{\"alive\":false,\"moved_to\":\"new\"}', 'DEV-A', 90),
           ('track', 'old', 'tags', '0000000000000100-00000000-DEV-A', '{}', 'DEV-A', 1),
           ('track', 'old', 'key', '0000000000000100-00000000-DEV-A', '{}', 'DEV-A', 101),
           ('track', 'old', 'rating', '0000000000000300-00000000-DEV-B', '{}', 'DEV-B', 3),
           ('track', 'new', 'tags', '0000000000000200-00000000-DEV-A', '{}', 'DEV-A', 91);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 24)
           INSERT INTO tracks (id, path, uid) SELECT 100 + i, '/m/' || i, 'u' || i FROM n;
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 24)
           INSERT INTO transients (track_id, data) SELECT 100 + i, zeroblob(1048576) FROM n;",
    )
    .expect("fill");
}

fn text(path: &Path, query: &str) -> String {
    rusqlite::Connection::open(path)
        .expect("open")
        .query_row(query, [], |r| r.get(0))
        .expect("query")
}

const REGISTERS: &str = "SELECT group_concat(key || ' ' || grp, ', ') FROM \
    (SELECT key, grp FROM sync_state ORDER BY key, grp)";
const SCHEMA: &str = "SELECT sql FROM sqlite_master WHERE name = 'sync_state'";
const TRANSIENTS: &str = "SELECT CAST(COUNT(*) AS TEXT) FROM transients";

const PLENTY: fn(&Path) -> Option<u64> = |_| Some(u64::MAX);

const FULL: fn(&Path) -> Option<u64> = |_| Some(1024);

#[test]
fn an_earlier_library_is_brought_up_to_date_and_shrinks() {
    let _one = ONE_RUN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("library.sqlite");
    old_library(&path);
    let before = std::fs::metadata(&path).expect("size").len();
    let outcome = compact::run(&path, &Arc::default(), PLENTY);
    assert_eq!(
        outcome,
        Outcome::Done(Report {
            transients: 24,
            old_registers: 1,
            converted: true,
            vacuumed: true,
        })
    );
    let after = std::fs::metadata(&path).expect("size").len();
    assert!(before > 24 << 20 && after < 2 << 20, "{before} -> {after}");
    // Only the exported register older than the move went: the one never
    // sent and the newer one stay.
    assert_eq!(
        text(&path, REGISTERS),
        "new tags, old @, old key, old rating"
    );
    assert!(!text(&path, SCHEMA).contains("WITHOUT ROWID"));
    // The table stays, for earlier versions.
    assert_eq!(text(&path, TRANSIENTS), "0");
    let mut lib = Library::open(&path).expect("opens");
    crate::db::install(lib.sync_connection()).expect("install");
    // The primary key still replaces.
    lib.sync_connection()
        .execute(
            "INSERT OR REPLACE INTO sync_state SELECT * FROM sync_state",
            [],
        )
        .expect("replace");
    drop(lib);
    assert_eq!(
        text(&path, REGISTERS),
        "new tags, old @, old key, old rating"
    );
    assert_eq!(
        compact::run(&path, &Arc::default(), PLENTY),
        Outcome::Done(Report::default())
    );
}

#[test]
fn without_room_or_when_stopped_the_library_is_as_it_was() {
    let _one = ONE_RUN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("library.sqlite");
    old_library(&path);
    let registers = text(&path, REGISTERS);
    assert!(matches!(
        compact::run(&path, &Arc::default(), FULL),
        Outcome::NoRoom { .. }
    ));
    let stop = Arc::new(Stop::default());
    stop.stop();
    assert_eq!(compact::run(&path, &stop, PLENTY), Outcome::Stopped);
    assert_eq!(text(&path, REGISTERS), registers);
    assert_eq!(text(&path, TRANSIENTS), "24");
    assert!(text(&path, SCHEMA).contains("WITHOUT ROWID"));
}

#[test]
fn a_writer_that_finds_the_library_locked_stops_the_run_and_writes() {
    let _one = ONE_RUN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("library.sqlite");
    let mut lib = Library::open(&path).expect("library");
    let stop = Arc::new(Stop::default());
    let holder = rusqlite::Connection::open(&path).expect("open");
    holder.execute_batch("BEGIN IMMEDIATE").expect("lock");
    let watched = Arc::clone(&stop);
    let release = std::thread::spawn(move || {
        while !watched.asked() {
            sleep(Duration::from_millis(1));
        }
        holder.execute_batch("ROLLBACK").expect("release");
    });
    compact::pretend_running(Some(Arc::clone(&stop)));
    compact::ask_to_yield(&mut lib).expect("handler");
    lib.create_node(None, NodeKind::Playlist, "New", None)
        .expect("written");
    compact::pretend_running(None);
    compact::stop_asking(&mut lib).expect("handler");
    release.join().expect("thread");
}
