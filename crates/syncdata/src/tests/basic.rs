use fades_library::CuePoint;

use super::*;

#[test]
fn two_devices_share_tracks_cues_and_playlists() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    devs[0].add_track("aa01", "One");
    devs[0].add_track("aa02", "Two");
    devs[0].set_rating("aa01", 4);
    let id = devs[0].track_id("aa01").expect("id");
    let cue = CuePoint {
        kind: 0,
        name: "in".into(),
        start_s: 1.5,
        len_s: 0.0,
        hotcue: Some(0),
        display_order: 0,
        repeats: -1,
        color: None,
    };
    devs[0].lib.save_cues(id, &[cue]).expect("cues");
    let list = devs[0].playlist("Warmup");
    let ids: Vec<i64> = ["aa02", "aa01"]
        .iter()
        .filter_map(|u| devs[0].track_id(u))
        .collect();
    devs[0].lib.add_to_playlist(list, &ids).expect("add");
    devs[0]
        .lib
        .set_playlist_note(list, "opening set")
        .expect("note");
    devs[0]
        .lib
        .set_entry_comment(list, 1, "long intro")
        .expect("comment");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    let b_id = devs[1].track_id("aa01").expect("track on B");
    let row = devs[1].lib.track(b_id).expect("row").expect("row");
    assert_eq!((row.title.as_str(), row.rating), ("One", 4));
    assert!(
        crate::is_placeholder(&row.path),
        "no file on B: {}",
        row.path
    );
    assert_eq!(devs[1].lib.cues(b_id).expect("cues").len(), 1);
    let nodes = devs[1].lib.nodes().expect("nodes");
    assert_eq!(nodes.len(), 1);
    assert!(devs[1].snap().contains("opening set") && devs[1].snap().contains("long intro"));
}

#[test]
fn importing_twice_changes_nothing() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    devs[0].add_track("aa01", "One");
    devs[0].export();
    deliver(&devs[0], &devs[1]);
    let first = devs[1].import();
    assert!(first.registers_changed > 0);
    let before = devs[1].snap();
    let again = devs[1].import();
    assert_eq!((again.registers_changed, again.files_read), (0, 0));
    // Forget how far the files were read: the merge itself is idempotent.
    devs[1]
        .lib
        .sync_connection()
        .execute("DELETE FROM sync_files", [])
        .expect("reset");
    let reread = devs[1].import();
    assert!(reread.registers_seen > 0);
    assert_eq!(reread.registers_changed, 0);
    assert_eq!(devs[1].snap(), before);
}

#[test]
fn export_is_incremental() {
    let mut a = Dev::new("DEV-A");
    for i in 0..50 {
        a.add_track(&format!("t{i:04}"), "x");
    }
    let first = a.export();
    assert!(first.lines_written >= 50);
    let quiet = a.export();
    assert_eq!(quiet.lines_written, 0);
    a.set_rating("t0007", 3);
    let one = a.export();
    assert_eq!(one.lines_written, 1, "{one:?}");
    // A change that stores the same values writes nothing.
    a.set_title("t0007", "x");
    assert_eq!(a.export().lines_written, 0);
    // The file grew by that one line.
    let dir = shard::own_dir(a.root(), "DEV-A");
    let text = std::fs::read_to_string(dir.join("track-0000.jsonl")).expect("shard");
    assert!(text.lines().count() >= 52);
    assert!(text.lines().next().unwrap_or("").contains("fades_sync"));
}

#[test]
fn compaction_keeps_only_current_registers() {
    let mut a = Dev::new("DEV-A");
    a.add_track("aa01", "One");
    a.export();
    for r in 1..=5 {
        a.set_rating("aa01", r);
        a.export();
    }
    let dir = shard::own_dir(a.root(), "DEV-A");
    let lines = |dir: &Path| {
        std::fs::read_to_string(dir.join("track-0000.jsonl"))
            .expect("shard")
            .lines()
            .count()
    };
    let before = lines(&dir);
    Exporter::new("DEV-A", a.root())
        .run(
            &mut a.lib,
            ExportOptions {
                identify: false,
                compact: true,
            },
            &CancelToken::new(),
        )
        .expect("compact");
    assert!(lines(&dir) < before);
    let mut b = Dev::new("DEV-B");
    copy_records(a.root(), b.root(), "DEV-A");
    b.import();
    let id = b.track_id("aa01").expect("track");
    assert_eq!(b.lib.track(id).expect("row").expect("row").rating, 5);
}

#[test]
fn a_device_without_the_file_gets_a_stand_in_row() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    devs[0].add_track("aa01", "One");
    settle(&mut devs);
    let id = devs[1].track_id("aa01").expect("row");
    let row = devs[1].lib.track(id).expect("q").expect("row");
    assert!(crate::is_placeholder(&row.path));
    assert_eq!(row.title, "One");
    // The stand-in is not exported back as if it were a new track.
    assert_eq!(devs[1].export().lines_written, 0);
}

#[test]
fn a_file_that_arrives_later_joins_its_stand_in() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    devs[0].add_track("aa01", "One");
    devs[0].set_rating("aa01", 5);
    let list = devs[0].playlist("Set");
    let id = devs[0].track_id("aa01").expect("id");
    devs[0].lib.add_to_playlist(list, &[id]).expect("add");
    settle(&mut devs);
    let stand_in = devs[1].track_id("aa01").expect("stand-in");
    // A scan on B brings the file: a row of its own, same identity, no rating.
    devs[1].sql(
        "INSERT INTO tracks (path, title, uid) VALUES ('/music/b/one.mp3', 'one (scan)', 'aa01')",
        &[],
    );
    let before = devs[0].snap();
    // The next export joins them before it looks for edits.
    assert_eq!(devs[1].export().lines_written, 0, "the scan is no edit");
    let row = devs[1].lib.track(stand_in).expect("q").expect("row");
    assert_eq!(
        (row.path.as_str(), row.title.as_str(), row.rating),
        ("/music/b/one.mp3", "One", 5)
    );
    let count: i64 = devs[1]
        .lib
        .sync_connection()
        .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
        .expect("count");
    assert_eq!(count, 1, "one row per track");
    let entries: i64 = devs[1]
        .lib
        .sync_connection()
        .query_row(
            "SELECT COUNT(*) FROM playlist_entries WHERE track_id = ?1",
            [stand_in],
            |r| r.get(0),
        )
        .expect("entries");
    assert_eq!(entries, 1, "the playlist entry stays on the row");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), before);
    assert_eq!(devs[0].snap(), devs[1].snap());
}

#[test]
fn relink_library_gives_the_file_to_the_stand_in() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    devs[0].add_track("aa01", "One");
    settle(&mut devs);
    let stand_in = devs[1].track_id("aa01").expect("stand-in");
    devs[1].sql(
        "INSERT INTO tracks (path, uid) VALUES ('/audio/one.mp3', 'aa01')",
        &[],
    );
    assert_eq!(crate::relink_library(&mut devs[1].lib).expect("relink"), 1);
    let row = devs[1].lib.track(stand_in).expect("q").expect("row");
    assert_eq!(row.path, "/audio/one.mp3");
    assert_eq!(crate::relink_library(&mut devs[1].lib).expect("again"), 0);
}

#[test]
fn burned_and_hash_identities_both_sync_and_a_burn_moves_the_row() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    let hash_uid = "0123456789abcdef0123456789abcdef0".to_owned();
    devs[0].add_track(&hash_uid, "Hash track");
    devs[0].add_track("f00dfeedf00dfeedf00dfeedf00dfeed", "Burned track");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    // B has the same file with its own path: give B's row a real path.
    let b_id = devs[1].track_id(&hash_uid).expect("row");
    devs[1]
        .lib
        .sync_connection()
        .execute(
            "UPDATE tracks SET path = '/b/real.mp3' WHERE id = ?1",
            [b_id],
        )
        .expect("path");
    // A burns the identity into the file: the uid changes, the old one stays an alias.
    let burned = "abcdefabcdefabcdefabcdefabcdefab";
    let a_id = devs[0].track_id(&hash_uid).expect("row");
    {
        let conn = devs[0].lib.sync_connection();
        conn.execute(
            "INSERT INTO uid_aliases (old_uid, track_id) VALUES (?1, ?2)",
            params![hash_uid, a_id],
        )
        .expect("alias");
        conn.execute(
            "UPDATE tracks SET uid = ?2, uid_burn = 'burned' WHERE id = ?1",
            params![a_id, burned],
        )
        .expect("burn");
    }
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    let moved = devs[1]
        .track_id(burned)
        .expect("B follows the new identity");
    assert_eq!(moved, b_id, "the same row, not a duplicate");
    let row = devs[1].lib.track(moved).expect("q").expect("row");
    assert_eq!(row.path, "/b/real.mp3", "B keeps its own path");
    let count: i64 = devs[1]
        .lib
        .sync_connection()
        .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
        .expect("count");
    assert_eq!(count, 2);
}

/// A received file moved into the tree: its row follows by path alone,
/// nothing is told to the other devices, and its cues, grid, lists and
/// history stay with it.
#[test]
fn a_repointed_file_is_no_synced_edit_and_keeps_everything() {
    let mut dev = Dev::new("pad");
    let id = dev.add_track("u1", "One");
    let list = dev.playlist("Set");
    dev.lib.add_to_playlist(list, &[id]).expect("add");
    dev.sql(
        "INSERT INTO cues (track_id, position, kind, start_s) VALUES (?1, 0, 0, 4.0)",
        params![id],
    );
    dev.sql(
        "UPDATE tracks SET bpm = 124.0, grid_anchor_s = 0.1 WHERE id = ?1",
        params![id],
    );
    let now = fades_library::clock::LocalTime::now();
    let session = dev.lib.start_history_session(now).expect("session");
    dev.lib
        .add_history_entry(session, id, 0, now)
        .expect("played");
    dev.export();
    let dirty = |dev: &mut Dev| -> i64 {
        dev.lib
            .sync_connection()
            .query_row("SELECT COUNT(*) FROM sync_dirty", [], |r| r.get(0))
            .expect("count")
    };
    assert_eq!(dirty(&mut dev), 0, "exported: nothing waits");
    let before = dev.snap();
    let moved = dev
        .lib
        .repoint(&[(id, "/Received/Salim/Techno/one.mp3".to_owned())])
        .expect("repoint");
    assert_eq!(moved, 1);
    assert_eq!(dirty(&mut dev), 0, "a path is not a synced edit");
    assert_eq!(dev.snap(), before, "every synced field as it was");
    let row = dev.lib.track(id).expect("q").expect("row");
    assert_eq!(row.path, "/Received/Salim/Techno/one.mp3");
    assert_eq!(dev.lib.cues(id).expect("cues").len(), 1);
    assert_eq!(dev.lib.node_tracks(list).expect("entries"), [id]);
    let played = dev.lib.history_entries(session).expect("history");
    assert_eq!(played[0].track_id, Some(id));
    dev.lib
        .repoint_folder("/Received/Salim", "/Received/Salim B")
        .expect("folder");
    assert_eq!(dirty(&mut dev), 0);
}

/// A device that writes its places beside its records: the others import
/// as before (the file is not a record), and read the places back.
#[test]
fn a_places_file_beside_the_records_changes_no_import() {
    let mut devs = [Dev::new("mac"), Dev::new("pad")];
    devs[0].add_track("u1", "One");
    devs[0].export();
    let dir = crate::places::records_dir(devs[0].root(), "mac");
    let places = crate::places::Places::from([("u1".to_owned(), "Techno/one.mp3".to_owned())]);
    crate::places::write_at(&dir, &places).expect("places");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    assert!(devs[1].track_id("u1").is_some());
    let theirs = crate::places::records_dir(devs[1].root(), "mac");
    assert_eq!(crate::places::read_at(&theirs), places);
}
