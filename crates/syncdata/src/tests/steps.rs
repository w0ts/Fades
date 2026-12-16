//! An import goes in steps the app can write between, and one that is
//! stopped after any of them loses nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;

/// The app's own connection to a device's library: one that never waits, so
/// a library still held shows at once.
fn app(dev: &Dev) -> Library {
    let mut app = Library::open(dev.library()).expect("second connection");
    app.sync_connection()
        .busy_timeout(Duration::ZERO)
        .expect("no waiting");
    app
}

fn title(dev: &mut Dev, uid: &str) -> String {
    let id = dev.track_id(uid).expect("track");
    dev.lib.track(id).expect("read").expect("row").title
}

/// The identities in the list `name`, in order.
fn listed(dev: &mut Dev, name: &str) -> Vec<String> {
    let conn = dev.lib.sync_connection();
    let mut stmt = conn
        .prepare(
            "SELECT t.uid FROM playlist_entries e JOIN tracks t ON t.id = e.track_id \
             JOIN nodes n ON n.id = e.node_id WHERE n.name = ?1 ORDER BY e.position",
        )
        .expect("query");
    stmt.query_map([name], |r| r.get(0))
        .expect("rows")
        .flatten()
        .collect()
}

/// A device with `n` tracks, a list of them and a folder.
fn source(n: usize) -> Dev {
    let mut a = Dev::new("DEV-A");
    let ids: Vec<i64> = (0..n)
        .map(|i| a.add_track(&format!("t{i:03}"), "theirs"))
        .collect();
    let list = a.playlist("Set");
    a.lib.add_to_playlist(list, &ids).expect("listed");
    a.lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .expect("folder");
    a.export();
    a
}

#[test]
fn the_app_writes_between_the_steps_of_an_import() {
    let a = source(10);
    let mut b = Dev::in_file("DEV-B");
    let own = b.add_track("mine", "0");
    deliver(&a, &b);
    let writer = std::sync::Mutex::new(app(&b));
    let writes = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&writes);
    b.turns = Turns::smallest(move || {
        let n = count.fetch_add(1, Ordering::SeqCst) + 1;
        writer
            .lock()
            .expect("writer")
            .set_text(own, fades_library::TextField::Title, &n.to_string())
            .expect("the library is free");
    });
    b.import();
    let writes = writes.load(Ordering::SeqCst);
    assert!(writes > 20, "a step per record: {writes}");
    assert_eq!(title(&mut b, "mine"), writes.to_string());
    assert_eq!(listed(&mut b, "Set").len(), 10);
}

#[test]
fn an_edit_made_between_two_steps_wins_over_an_older_one_taken_in_after_it() {
    let mut devs = [source(6), Dev::in_file("DEV-B")];
    settle(&mut devs);
    for i in 0..6 {
        devs[0].set_title(&format!("t{i:03}"), "older");
    }
    devs[0].export();
    deliver(&devs[0], &devs[1]);
    let last = devs[1].track_id("t005").expect("track");
    let writer = std::sync::Mutex::new(app(&devs[1]));
    let once = std::sync::Once::new();
    devs[1].turns = Turns::smallest(move || {
        once.call_once(|| {
            std::thread::sleep(Duration::from_millis(2));
            writer
                .lock()
                .expect("writer")
                .set_text(last, fades_library::TextField::Title, "mine")
                .expect("written");
        });
    });
    devs[1].import();
    assert_eq!(title(&mut devs[1], "t005"), "mine");
    settle(&mut devs);
    assert_eq!(title(&mut devs[0], "t005"), "mine");
    assert_eq!(title(&mut devs[0], "t004"), "older");
}

#[test]
fn a_list_edited_while_its_missing_tracks_arrive_keeps_them() {
    let mut a = source(6);
    let mut b = Dev::in_file("DEV-B");
    // The list comes first, and two of its tracks with it.
    deliver(&a, &b);
    let file = shard::own_dir(b.root(), "DEV-A").join("track-0000.jsonl");
    let whole = fs::read_to_string(&file).expect("records");
    let part: Vec<&str> = whole
        .lines()
        .filter(|l| {
            !["t002", "t003", "t004", "t005"]
                .iter()
                .any(|t| l.contains(t))
        })
        .collect();
    fs::write(&file, part.join("\n") + "\n").expect("cut");
    b.import();
    assert_eq!(listed(&mut b, "Set"), ["t000", "t001"]);
    // Read from the start again when it is there whole.
    b.sql("DELETE FROM sync_files", &[]);
    deliver(&a, &b);
    let path = b.library();
    b.turns = Turns::smallest(move || {
        let mut app = Library::open(&path).expect("app");
        let list = app.nodes().expect("nodes");
        let list = list.iter().find(|n| n.name == "Set").expect("list").id;
        app.move_playlist_entries(list, &[0], 2).expect("moved");
    });
    b.import();
    b.export();
    deliver(&b, &a);
    a.import();
    let mut left = listed(&mut a, "Set");
    left.sort();
    assert_eq!(left, ["t000", "t001", "t002", "t003", "t004", "t005"]);
    assert_eq!(listed(&mut a, "Set"), listed(&mut b, "Set"));
}

/// Imports on `b` and stops it after `steps` steps. Whether it got that far.
fn stopped_after(b: &mut Dev, steps: usize) -> bool {
    let cancel = CancelToken::new();
    let (token, count) = (cancel.clone(), AtomicUsize::new(0));
    let turns = Turns::smallest(move || {
        if count.fetch_add(1, Ordering::SeqCst) + 1 == steps {
            token.cancel();
        }
    });
    let opts = ImportOptions {
        backup_dir: Some(b.root().join("backups")),
        ..ImportOptions::default()
    };
    Importer::new(&b.id, b.dir.path())
        .with_turns(turns)
        .run(&mut b.lib, &opts, &cancel)
        .is_err()
}

#[test]
fn an_import_stopped_after_any_step_goes_on_the_next_time() {
    for steps in 1.. {
        let mut devs = [source(6), Dev::new("DEV-B")];
        let whole = devs[0].snap();
        deliver(&devs[0], &devs[1]);
        if !stopped_after(&mut devs[1], steps) {
            assert!(steps > 10, "every step was stopped once: {steps}");
            break;
        }
        // The round after it sends what this device has before it takes in
        // the rest.
        settle(&mut devs);
        assert_eq!(devs[1].snap(), whole, "stopped after {steps}");
        assert_eq!(devs[0].snap(), whole, "stopped after {steps}");
    }
}

#[test]
fn a_track_that_changed_identity_keeps_its_file_whatever_the_step() {
    // One identity sorts before the old one, the other after it.
    for new in ["aaa", "zzz"] {
        let mut devs = [source(3), Dev::in_file("DEV-B")];
        settle(&mut devs);
        let sql = "UPDATE tracks SET path = '/b/song.mp3' WHERE uid = 't001'";
        devs[1].sql(sql, &[]);
        devs[0].sql("UPDATE tracks SET uid = ?1 WHERE uid = 't001'", &[&new]);
        devs[0].sql(
            "INSERT INTO uid_aliases (old_uid, track_id) SELECT 't001', id FROM tracks WHERE uid = ?1",
            &[&new],
        );
        devs[1].turns = Turns::smallest(|| ());
        settle(&mut devs);
        let id = devs[1].track_id(new).expect("renamed");
        let row = devs[1].lib.track(id).expect("read").expect("row");
        assert_eq!(row.path, "/b/song.mp3");
        assert_eq!(devs[0].snap(), devs[1].snap());
    }
}

#[test]
fn a_large_removal_is_tried_on_a_copy_that_goes_away() {
    let mut devs = [source(300), Dev::in_file("DEV-B")];
    settle(&mut devs);
    devs[0].sql("DELETE FROM playlist_entries", &[]);
    for i in 0..250 {
        devs[0].delete_track(&format!("t{i:03}"));
    }
    devs[0].set_title("t299", "new");
    devs[0].export();
    deliver(&devs[0], &devs[1]);
    let before = devs[1].snap();
    let opts = ImportOptions {
        backup_dir: Some(devs[1].root().join("backups")),
        ..ImportOptions::default()
    };
    let outcome = devs[1].try_import(&opts);
    let ImportOutcome::NeedsConfirm(plan) = outcome else {
        panic!("needs a yes: {outcome:?}")
    };
    assert_eq!(plan.would_remove.tracks_removed, 250);
    assert_eq!(devs[1].snap(), before, "nothing of it is applied");
    let left = fs::read_dir(devs[1].root()).expect("folder").flatten();
    assert!(
        left.map(|e| e.file_name().into_string().unwrap_or_default())
            .all(|name| !name.contains("rehearsal"))
    );
}

#[test]
fn a_list_filled_anew_asks_nothing() {
    // As many entries leave the list as come in: nothing is lost.
    let mut devs = [source(300), Dev::in_file("DEV-B")];
    let ids: Vec<i64> = (0..300)
        .map(|i| devs[0].add_track(&format!("u{i:03}"), "other"))
        .collect();
    settle(&mut devs);
    let list = devs[0].lib.nodes().expect("nodes");
    let list = list.iter().find(|n| n.name == "Set").expect("list").id;
    let all: Vec<usize> = (0..300).collect();
    devs[0].lib.remove_entries(list, &all).expect("emptied");
    devs[0].lib.add_to_playlist(list, &ids).expect("filled");
    devs[0].export();
    deliver(&devs[0], &devs[1]);
    devs[1].turns = Turns::smallest(|| ());
    let opts = ImportOptions {
        backup_dir: Some(devs[1].root().join("backups")),
        ..ImportOptions::default()
    };
    assert!(matches!(
        devs[1].try_import(&opts),
        ImportOutcome::Applied(_)
    ));
    assert_eq!(devs[0].snap(), devs[1].snap());
}

/// The folder each of the lists named `in …` is in.
fn folders(dev: &mut Dev) -> Vec<(String, Option<String>)> {
    let nodes = dev.lib.nodes().expect("nodes");
    let name = |id: i64| nodes.iter().find(|n| n.id == id).map(|n| n.name.clone());
    let mut out: Vec<_> = nodes
        .iter()
        .filter(|n| n.name.starts_with("in "))
        .map(|n| (n.name.clone(), n.parent.and_then(name)))
        .collect();
    out.sort();
    out
}

/// Makes a list at the top level after every step of `dev`'s next import.
fn makes_lists_meanwhile(dev: &mut Dev) {
    let writer = std::sync::Mutex::new(app(dev));
    let count = AtomicUsize::new(0);
    dev.turns = Turns::smallest(move || {
        let name = format!("own {}", count.fetch_add(1, Ordering::SeqCst));
        writer
            .lock()
            .expect("writer")
            .create_node(None, NodeKind::Playlist, &name, None)
            .expect("the library is free");
    });
}

#[test]
fn lists_stay_in_their_folder_when_one_is_made_while_they_arrive() {
    let mut devs = [Dev::new("DEV-A"), Dev::in_file("DEV-B")];
    let a = &mut devs[0].lib;
    let gigs = a
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .expect("folder");
    for i in 0..8 {
        a.create_node(Some(gigs), NodeKind::Playlist, &format!("in {i}"), None)
            .expect("list");
    }
    let before = folders(&mut devs[0]);
    devs[0].export();
    deliver(&devs[0], &devs[1]);
    makes_lists_meanwhile(&mut devs[1]);
    devs[1].import();
    assert_eq!(folders(&mut devs[1]), before);
    devs[1].turns = Turns::default();
    settle(&mut devs);
    assert_eq!(folders(&mut devs[0]), before);
    assert_eq!(devs[0].snap(), devs[1].snap());
}

#[test]
fn lists_moved_out_of_a_folder_that_went_stay_where_they_were_moved() {
    let mut devs = [Dev::new("DEV-A"), Dev::in_file("DEV-B")];
    let a = &mut devs[0].lib;
    let mut folder = |name: &str| {
        a.create_node(None, NodeKind::Folder, name, None)
            .expect("folder")
    };
    let (old, new) = (folder("Old"), folder("New"));
    let lists: Vec<i64> = (0..8)
        .map(|i| {
            a.create_node(Some(old), NodeKind::Playlist, &format!("in {i}"), None)
                .expect("list")
        })
        .collect();
    settle(&mut devs);
    let a = &mut devs[0].lib;
    for list in lists {
        a.move_node(list, Some(new)).expect("moved");
    }
    a.delete_node(old).expect("deleted");
    let after = folders(&mut devs[0]);
    assert!(after.iter().all(|(_, f)| f.as_deref() == Some("New")));
    devs[0].export();
    deliver(&devs[0], &devs[1]);
    makes_lists_meanwhile(&mut devs[1]);
    devs[1].import();
    assert_eq!(folders(&mut devs[1]), after);
    devs[1].turns = Turns::default();
    settle(&mut devs);
    assert_eq!(folders(&mut devs[0]), after);
    assert_eq!(devs[0].snap(), devs[1].snap());
}
