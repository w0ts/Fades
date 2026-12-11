//! The cut for someone else (`share_export`): what a guest can ever
//! receive is only the ticked playlists, whatever else the library holds.
//! These are the hard gates of sharing: a guest never gets another list,
//! the history, the collections, a path, or any file but the cut.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::record::{Kind, Register};
use crate::scope_db;
use crate::share_export::{self, GuestShare, MANIFEST, ShareList};

const A: &str = "DEV-A";
const G: &str = "DEV-G";

fn list_key(d: &mut Dev, name: &str) -> String {
    scope_db::catalog(&mut d.lib)
        .expect("catalog")
        .lists
        .into_values()
        .find(|l| l.name == name)
        .map(|l| l.key)
        .expect("list")
}

fn sql(d: &mut Dev, text: &str) {
    d.lib.sync_connection().execute_batch(text).expect("sql");
}

/// A: tracks u1..u4 with rating, plays and paths; playlists P1 (u1, u2),
/// P2 (u2, u3), P3 (u4); a folder Gigs (notes "secret") with a playlist Set
/// (u3); a history session with a play of u1.
fn library() -> Dev {
    let mut a = Dev::new(A);
    for (uid, title) in [
        ("u1", "One"),
        ("u2", "Two"),
        ("u3", "Three"),
        ("u4", "Four"),
    ] {
        a.add_track(uid, title);
    }
    a.set_rating("u1", 5);
    for (name, uids) in [
        ("P1", &["u1", "u2"][..]),
        ("P2", &["u2", "u3"]),
        ("P3", &["u4"]),
    ] {
        let list = a.playlist(name);
        let ids: Vec<i64> = uids.iter().filter_map(|u| a.track_id(u)).collect();
        a.lib.add_to_playlist(list, &ids).expect("add");
    }
    let gigs = a
        .lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .expect("folder");
    let set = a
        .lib
        .create_node(Some(gigs), NodeKind::Playlist, "Set", None)
        .expect("set");
    let u3 = a.track_id("u3").expect("u3");
    a.lib.add_to_playlist(set, &[u3]).expect("add");
    sql(
        &mut a,
        "UPDATE nodes SET notes = 'secret notes' WHERE name = 'Gigs'",
    );
    sql(
        &mut a,
        "UPDATE tracks SET playcount = 9, last_played = '2026-12-01' WHERE uid = 'u1'",
    );
    sql(
        &mut a,
        "INSERT INTO history_sessions (name) VALUES ('2026-12-01 secret gig')",
    );
    sql(
        &mut a,
        "INSERT INTO history_entries (session_id, position, track_id, deck, start_date, start_time) \
         SELECT s.id, 0, t.id, 0, 20261201, 2000 FROM history_sessions s, tracks t WHERE t.uid = 'u1'",
    );
    a
}

fn share_of(a: &Dev) -> GuestShare {
    GuestShare {
        guest: G.to_owned(),
        host_name: "Host".to_owned(),
        folder: "fades-share-A-G".to_owned(),
        dir: a.root().join("share-out").join(G),
        lists: Vec::new(),
    }
}

fn cut_for(a: &mut Dev, names: &[&str]) -> (GuestShare, share_export::ShareReport) {
    a.export();
    let mut share = share_of(a);
    share.lists = names
        .iter()
        .map(|n| ShareList {
            key: list_key(a, n),
            access: "read".to_owned(),
            since: 0,
        })
        .collect();
    let report = share_export::export(&mut a.lib, A, &share).expect("cut");
    (share, report)
}

/// Every register of the cut, read as the guest's importer would.
fn read_cut(share: &GuestShare) -> Vec<Register> {
    let dir = shard::own_dir(&share.dir, A);
    let mut out = Vec::new();
    for e in fs::read_dir(dir).expect("dir").flatten() {
        out.extend(shard::read(&e.path(), "", 0).expect("read").registers);
    }
    out
}

fn files_under(root: &Path) -> BTreeSet<String> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeSet<String>) {
        for e in fs::read_dir(dir).expect("dir").flatten() {
            if e.path().is_dir() {
                walk(&e.path(), root, out);
            } else {
                let rel = e.path().strip_prefix(root).expect("rel").to_path_buf();
                out.insert(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(root, root, &mut out);
    out
}

fn all_text(root: &Path) -> String {
    files_under(root)
        .iter()
        .map(|f| fs::read_to_string(root.join(f)).expect("text"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn cut_has_only_shared_lists_entries_tracks() {
    let mut a = library();
    let (share, report) = cut_for(&mut a, &["P1"]);
    assert!(report.written);
    let p1 = list_key(&mut a, "P1");
    let regs = read_cut(&share);
    let nodes: BTreeSet<&str> = regs
        .iter()
        .filter(|r| r.kind == Kind::Node)
        .map(|r| r.key.as_str())
        .collect();
    assert_eq!(nodes, BTreeSet::from([p1.as_str()]), "no other list");
    assert!(
        regs.iter()
            .filter(|r| r.kind == Kind::Entry)
            .all(|r| r.key.starts_with(&format!("{p1}/"))),
        "entries of the ticked list only"
    );
    let tracks: BTreeSet<&str> = regs
        .iter()
        .filter(|r| r.kind == Kind::Track)
        .map(|r| r.key.as_str())
        .collect();
    assert_eq!(tracks, BTreeSet::from(["u1", "u2"]));
    assert!(
        regs.iter()
            .all(|r| matches!(r.kind, Kind::Node | Kind::Entry | Kind::Track)),
        "no session, no play"
    );
    // Nothing of the rest of the library is anywhere in the folder.
    let text = all_text(&share.dir);
    for secret in [
        "P2", "P3", "Gigs", "Set", "u3", "u4", "Three", "Four", "secret", "history",
    ] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
    let files = files_under(&share.dir);
    let want: BTreeSet<String> = [
        MANIFEST.to_owned(),
        format!("records/{A}/node-0000.jsonl"),
        format!("records/{A}/entry-0000.jsonl"),
        format!("records/{A}/track-0000.jsonl"),
    ]
    .into();
    assert_eq!(files, want, "no file but the cut and its manifest");
}

#[test]
fn cut_carries_track_data_but_never_a_path() {
    let mut a = library();
    let (share, _) = cut_for(&mut a, &["P1"]);
    let regs = read_cut(&share);
    let groups: BTreeSet<&str> = regs
        .iter()
        .filter(|r| r.kind == Kind::Track && r.key == "u1")
        .map(|r| r.group.as_str())
        .collect();
    for g in ["tags", "rating", "plays", "grid", "analysis"] {
        assert!(groups.contains(g), "{g} is shared: {groups:?}");
    }
    let text = all_text(&share.dir);
    assert!(!text.contains("/music/"), "no path: {text}");
    assert!(!text.contains(".mp3"), "no file name: {text}");
}

#[test]
fn cut_includes_parent_folders_names_only() {
    let mut a = library();
    let (share, _) = cut_for(&mut a, &["Set"]);
    let gigs = list_key(&mut a, "Gigs");
    let regs = read_cut(&share);
    let folder: BTreeSet<&str> = regs
        .iter()
        .filter(|r| r.kind == Kind::Node && r.key == gigs)
        .map(|r| r.group.as_str())
        .collect();
    assert!(
        folder.contains("info") && folder.contains("place"),
        "{folder:?}"
    );
    assert!(
        folder.iter().all(|g| ["@", "info", "place"].contains(g)),
        "name and place only: {folder:?}"
    );
    assert!(!all_text(&share.dir).contains("secret notes"));
}

#[test]
fn a_ticked_folder_brings_what_is_under_it() {
    let mut a = library();
    let (share, report) = cut_for(&mut a, &["Gigs"]);
    assert_eq!(report.lists, 2, "the folder and its playlist");
    let tracks: BTreeSet<String> = read_cut(&share)
        .into_iter()
        .filter(|r| r.kind == Kind::Track)
        .map(|r| r.key)
        .collect();
    assert_eq!(tracks, BTreeSet::from(["u3".to_owned()]));
}

#[test]
fn unticked_list_leaves_cut_with_new_epoch() {
    let mut a = library();
    let (mut share, first) = cut_for(&mut a, &["P1", "P2"]);
    assert!(first.written);
    let nodes = |s: &GuestShare| read_cut(s).iter().filter(|r| r.kind == Kind::Node).count();
    let before = nodes(&share);
    let file = shard::own_dir(&share.dir, A).join("node-0000.jsonl");
    let epoch = |p: &PathBuf| {
        fs::read_to_string(p)
            .expect("file")
            .lines()
            .next()
            .expect("header")
            .to_owned()
    };
    let old_header = epoch(&file);
    // Nothing changed: nothing rewritten.
    let again = share_export::export(&mut a.lib, A, &share).expect("again");
    assert!(!again.written);
    assert_eq!(epoch(&file), old_header);
    // P2 is unticked.
    share.lists.retain(|l| l.key == list_key(&mut a, "P1"));
    let next = share_export::export(&mut a.lib, A, &share).expect("shrunk");
    assert!(next.written);
    assert!(nodes(&share) < before);
    assert_ne!(
        epoch(&file),
        old_header,
        "a new generation: readers start over"
    );
    let text = all_text(&share.dir);
    assert!(!text.contains("P2") && !text.contains("u3"), "{text}");
    // Nothing ticked: a cut with no list at all.
    share.lists.clear();
    share_export::export(&mut a.lib, A, &share).expect("empty");
    assert_eq!(read_cut(&share).len(), 0);
}

#[test]
fn an_edit_of_a_shared_list_reaches_the_cut_and_one_elsewhere_does_not() {
    let mut a = library();
    let (share, _) = cut_for(&mut a, &["P1"]);
    a.set_title("u1", "One (edit)");
    a.set_title("u4", "Four (edit)");
    a.export();
    let report = share_export::export(&mut a.lib, A, &share).expect("cut");
    assert!(report.written);
    let text = all_text(&share.dir);
    assert!(text.contains("One (edit)"));
    assert!(!text.contains("Four"));
    // An edit outside the shared lists changes nothing in the cut.
    a.set_title("u4", "Four (again)");
    a.export();
    assert!(
        !share_export::export(&mut a.lib, A, &share)
            .expect("cut")
            .written
    );
}

#[test]
fn the_guest_gets_the_playlist_through_a_bare_receive() {
    let mut a = library();
    let (share, _) = cut_for(&mut a, &["P1"]);
    let mut g = Dev::new(G);
    sql(
        &mut g,
        "INSERT INTO tracks (path, title, uid) VALUES ('/g/own.mp3', 'Mine', 'g1')",
    );
    let backups = g.root().join("backups");
    let outcome = Importer::new(G, &share.dir)
        .run(
            &mut g.lib,
            &ImportOptions {
                backup_dir: Some(backups),
                confirmed: true,
                device_name: G.to_owned(),
            },
            &CancelToken::new(),
        )
        .expect("import");
    assert!(matches!(outcome, ImportOutcome::Applied(_)));
    let names: Vec<String> = {
        let conn = g.lib.sync_connection();
        let mut stmt = conn
            .prepare("SELECT name FROM nodes ORDER BY name")
            .expect("q");
        stmt.query_map([], |r| r.get(0))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("names")
    };
    assert_eq!(names, ["P1"]);
    let uids: Vec<String> = {
        let conn = g.lib.sync_connection();
        let mut stmt = conn
            .prepare("SELECT uid FROM tracks WHERE uid IS NOT NULL ORDER BY uid")
            .expect("q");
        stmt.query_map([], |r| r.get(0))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("uids")
    };
    assert_eq!(
        uids,
        ["g1", "u1", "u2"],
        "his own track and the shared ones only"
    );
}

#[test]
fn a_list_that_is_gone_or_smart_shares_nothing() {
    let mut a = library();
    a.export();
    let mut share = share_of(&a);
    share.lists = vec![ShareList {
        key: "no-such-list".to_owned(),
        access: "read".to_owned(),
        since: 0,
    }];
    let report = share_export::export(&mut a.lib, A, &share).expect("cut");
    assert_eq!(report.registers, 0);
    assert!(report.missing.contains("no-such-list"));
}
