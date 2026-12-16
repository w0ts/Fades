use std::thread::sleep;
use std::time::Duration;

use super::*;

fn pause() {
    sleep(Duration::from_millis(8));
}

fn two_with_tracks(uids: &[&str]) -> [Dev; 2] {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    for u in uids {
        devs[0].add_track(u, "t");
    }
    settle(&mut devs);
    devs
}

#[test]
fn edits_to_different_field_groups_both_survive() {
    let mut devs = two_with_tracks(&["aa01"]);
    devs[0].set_rating("aa01", 5);
    devs[1].set_title("aa01", "Renamed on B");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    let id = devs[0].track_id("aa01").expect("id");
    let row = devs[0].lib.track(id).expect("q").expect("row");
    assert_eq!((row.rating, row.title.as_str()), (5, "Renamed on B"));
}

#[test]
fn the_later_edit_of_one_group_wins_everywhere() {
    let mut devs = two_with_tracks(&["aa01"]);
    devs[0].set_title("aa01", "from A");
    pause();
    devs[1].set_title("aa01", "from B");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    assert!(devs[0].snap().contains("from B"));
    // And the other way round, with A last.
    devs[1].set_title("aa01", "B again");
    pause();
    devs[0].set_title("aa01", "A last");
    settle(&mut devs);
    assert!(devs[1].snap().contains("A last"));
}

#[test]
fn a_newer_delete_beats_an_older_edit() {
    let mut devs = two_with_tracks(&["aa01"]);
    devs[0].set_rating("aa01", 2);
    pause();
    devs[1].delete_track("aa01");
    settle(&mut devs);
    assert!(devs[0].track_id("aa01").is_none() && devs[1].track_id("aa01").is_none());
    assert_eq!(devs[0].snap(), devs[1].snap());
}

#[test]
fn a_later_edit_beats_an_older_delete() {
    let mut devs = two_with_tracks(&["aa01"]);
    devs[1].delete_track("aa01");
    pause();
    devs[0].set_rating("aa01", 4);
    settle(&mut devs);
    let id = devs[1].track_id("aa01").expect("resurrected on B");
    assert_eq!(devs[1].lib.track(id).expect("q").expect("row").rating, 4);
    assert_eq!(devs[0].snap(), devs[1].snap());
}

#[test]
fn a_deleted_track_that_is_added_again_comes_back() {
    let mut devs = two_with_tracks(&["aa01"]);
    devs[0].delete_track("aa01");
    settle(&mut devs);
    assert!(devs[1].track_id("aa01").is_none());
    pause();
    devs[0].add_track("aa01", "back");
    settle(&mut devs);
    assert!(devs[1].track_id("aa01").is_some());
    assert_eq!(devs[0].snap(), devs[1].snap());
}

/// A track put back from the trash: its row went with the file and is
/// written again with everything it had.
#[test]
fn a_track_put_back_returns_on_the_other_devices_with_its_places() {
    let mut devs = two_with_tracks(&["aa01", "aa02"]);
    devs[0].set_rating("aa01", 4);
    let list = devs[0].playlist("Set");
    let ids = ["aa01", "aa02"].map(|u| devs[0].track_id(u).expect("id"));
    devs[0].lib.add_to_playlist(list, &ids).expect("add");
    settle(&mut devs);
    let before = devs[1].snap();
    let kept = devs[0]
        .lib
        .keep_track(ids[0])
        .expect("keep")
        .expect("track");
    devs[0].lib.delete_tracks(&[ids[0]]).expect("delete");
    settle(&mut devs);
    assert!(devs[1].track_id("aa01").is_none(), "gone there too");
    pause();
    devs[0]
        .lib
        .bring_back(&kept, Path::new("/music/DEV-A/aa01.mp3"))
        .expect("back");
    settle(&mut devs);
    assert_eq!(devs[1].snap(), before);
    assert_eq!(devs[0].snap(), devs[1].snap());
}

/// A computer finds a deleted track's file again: the track returns on both
/// devices, once, also when the other one had it back before.
#[test]
fn a_deleted_track_found_again_is_one_track_everywhere() {
    for there_first in [false, true] {
        let mut devs = two_with_tracks(&["aa01", "aa02"]);
        devs[0].set_rating("aa01", 4);
        settle(&mut devs);
        let before = devs[1].snap();
        let file = Path::new("/music/DEV-A/found.mp3");
        let keep = |dev: &mut Dev| {
            let id = dev.track_id("aa01").expect("id");
            (id, dev.lib.keep_track(id).expect("keep").expect("track"))
        };
        let (id, kept) = keep(&mut devs[0]);
        let (_, kept_there) = keep(&mut devs[1]);
        devs[0].lib.delete_tracks(&[id]).expect("delete");
        settle(&mut devs);
        assert!(devs[1].track_id("aa01").is_none(), "gone there too");
        pause();
        if there_first {
            let back = Path::new("/music/DEV-B/aa01.mp3");
            devs[1].lib.bring_back(&kept_there, back).expect("back");
            settle(&mut devs);
        }
        let found = devs[0].lib.bring_back_found(&kept, "aa01", file);
        assert!(found.expect("found").is_some());
        settle(&mut devs);
        assert_eq!(devs[0].snap(), devs[1].snap());
        assert_eq!(devs[1].snap(), before);
        for dev in &devs {
            assert_eq!(dev.lib.tracks().expect("tracks").len(), 2, "{there_first}");
        }
    }
}

#[test]
fn concurrent_reorders_lose_no_entry() {
    let mut devs = two_with_tracks(&["t1", "t2", "t3", "t4"]);
    let list = devs[0].playlist("Set");
    let ids: Vec<i64> = ["t1", "t2", "t3", "t4"]
        .iter()
        .filter_map(|u| devs[0].track_id(u))
        .collect();
    devs[0].lib.add_to_playlist(list, &ids).expect("add");
    settle(&mut devs);
    let b_list = devs[1].lib.nodes().expect("nodes")[0].id;
    devs[0]
        .lib
        .move_playlist_entries(list, &[3], 0)
        .expect("move");
    devs[1]
        .lib
        .move_playlist_entries(b_list, &[0], 4)
        .expect("move");
    let t2 = devs[1].track_id("t2").expect("t2");
    devs[1]
        .lib
        .add_to_playlist(b_list, &[t2])
        .expect("add again");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    let n: i64 = devs[0]
        .lib
        .sync_connection()
        .query_row("SELECT COUNT(*) FROM playlist_entries", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 5, "four original entries and the one added");
}

#[test]
fn comments_and_notes_merge_per_field() {
    let mut devs = two_with_tracks(&["t1", "t2"]);
    let list = devs[0].playlist("Set");
    let ids: Vec<i64> = ["t1", "t2"]
        .iter()
        .filter_map(|u| devs[0].track_id(u))
        .collect();
    devs[0].lib.add_to_playlist(list, &ids).expect("add");
    settle(&mut devs);
    let b_list = devs[1].lib.nodes().expect("nodes")[0].id;
    devs[0]
        .lib
        .set_entry_comment(list, 0, "A's comment")
        .expect("c");
    devs[1]
        .lib
        .set_playlist_note(b_list, "B's note")
        .expect("n");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    let s = devs[0].snap();
    assert!(s.contains("A's comment") && s.contains("B's note"));
}

#[test]
fn moving_folders_into_each_other_never_loops() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    let fa = devs[0]
        .lib
        .create_node(None, NodeKind::Folder, "F1", None)
        .expect("f");
    let ga = devs[0]
        .lib
        .create_node(None, NodeKind::Folder, "F2", None)
        .expect("g");
    settle(&mut devs);
    let nodes = devs[1].lib.nodes().expect("nodes");
    let (fb, gb) = (nodes[0].id, nodes[1].id);
    devs[0].lib.move_node(fa, Some(ga)).expect("move");
    devs[1].lib.move_node(gb, Some(fb)).expect("move");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    let top: i64 = devs[0]
        .lib
        .sync_connection()
        .query_row("SELECT COUNT(*) FROM nodes WHERE parent IS NULL", [], |r| {
            r.get(0)
        })
        .expect("count");
    assert!(top >= 1, "a loop is broken by putting its lists at the top");
}

#[test]
fn a_deleted_folder_keeps_the_lists_added_to_it_meanwhile() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    let folder = devs[0]
        .lib
        .create_node(None, NodeKind::Folder, "Box", None)
        .expect("f");
    settle(&mut devs);
    let b_folder = devs[1].lib.nodes().expect("nodes")[0].id;
    devs[0].lib.delete_node(folder).expect("delete");
    devs[1]
        .lib
        .create_node(Some(b_folder), NodeKind::Playlist, "Inside", None)
        .expect("p");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    let names: Vec<String> = devs[0]
        .lib
        .nodes()
        .expect("nodes")
        .into_iter()
        .map(|n| n.name)
        .collect();
    assert_eq!(names, ["Inside"]);
}

#[test]
fn local_only_lists_never_travel() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    devs[0]
        .lib
        .create_node(None, NodeKind::Playlist, "_RECORDINGS", None)
        .expect("p");
    settle(&mut devs);
    assert_eq!(devs[1].lib.nodes().expect("nodes").len(), 0);
}

#[test]
fn history_sessions_merge() {
    let mut devs = two_with_tracks(&["t1"]);
    let s = devs[0].lib.sync_connection();
    s.execute(
        "INSERT INTO history_sessions (name) VALUES ('2026/12/8 20:00')",
        [],
    )
    .expect("s");
    let sid = s.last_insert_rowid();
    let tid: i64 = s
        .query_row("SELECT id FROM tracks WHERE uid = 't1'", [], |r| r.get(0))
        .expect("t");
    s.execute("INSERT INTO history_entries (session_id, position, track_id, deck, start_date, start_time) VALUES (?1, 0, ?2, 1, 20261208, 72000)", [sid, tid]).expect("e");
    s.execute("INSERT INTO history_entries (session_id, position, track_id, deck, start_date, start_time, guest_title) VALUES (?1, 1, NULL, 2, 20261208, 72300, 'Guest song')", [sid]).expect("g");
    settle(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    assert!(devs[1].snap().contains("Guest song"));
}
