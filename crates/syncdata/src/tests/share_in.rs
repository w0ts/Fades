//! The receiving side of a share (`share_in`, `share_lock`, `share_answer`):
//! a host (`DEV-A`) shares with Sam (`DEV-G`), whose other own device is
//! `DEV-G2`.

use std::collections::BTreeSet;
use std::fs;

use super::*;
use crate::record::{Kind, Register, exists_value};
use crate::scope_db;
use crate::share_answer::{self, Withdrawn};
use crate::share_export::{self, GuestShare, MANIFEST, ShareList};
use crate::share_in::{self, Gate};
use crate::share_lock::FOLDER_NAME;

const A: &str = "DEV-A";
const G: &str = "DEV-G";
const G2: &str = "DEV-G2";

fn sql(d: &mut Dev, text: &str) {
    d.lib.sync_connection().execute_batch(text).expect("sql");
}

fn texts(d: &mut Dev, query: &str) -> Vec<String> {
    let conn = d.lib.sync_connection();
    let mut stmt = conn.prepare(query).expect("query");
    stmt.query_map([], |r| r.get(0))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("texts")
}

fn node(d: &mut Dev, path: &str) -> i64 {
    let nodes = d.lib.nodes().expect("nodes");
    let mut parent = None;
    for name in path.split('/') {
        parent = nodes
            .iter()
            .find(|n| n.parent == parent && n.name == name)
            .map(|n| n.id);
        assert!(parent.is_some(), "no {path}: {nodes:?}");
    }
    parent.expect("node")
}

/// Every list as its path, sorted.
fn paths(d: &mut Dev) -> Vec<String> {
    let nodes = d.lib.nodes().expect("nodes");
    let mut out: Vec<String> = nodes
        .iter()
        .map(|n| {
            let mut path = n.name.clone();
            let mut at = n.parent;
            while let Some(p) = at.and_then(|id| nodes.iter().find(|n| n.id == id)) {
                path = format!("{}/{path}", p.name);
                at = p.parent;
            }
            path
        })
        .collect();
    out.sort();
    out
}

fn titles(d: &mut Dev, list: &str) -> Vec<String> {
    let id = node(d, list);
    d.lib
        .node_tracks(id)
        .expect("tracks")
        .into_iter()
        .map(|t| d.lib.track(t).expect("row").expect("track").title)
        .collect()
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

/// The host: tracks u1..u3, playlists P1 (u1, u2) and P2 (u3), a folder Gigs
/// with the playlists Set (u3) and Late (u2).
fn host() -> Dev {
    let mut a = Dev::new(A);
    for (uid, title) in [("u1", "One"), ("u2", "Two"), ("u3", "Three")] {
        a.add_track(uid, title);
    }
    let gigs = a
        .lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .expect("folder");
    for (parent, name, uids) in [
        (None, "P1", &["u1", "u2"][..]),
        (None, "P2", &["u3"]),
        (Some(gigs), "Set", &["u3"]),
        (Some(gigs), "Late", &["u2"]),
    ] {
        let list = a
            .lib
            .create_node(parent, NodeKind::Playlist, name, None)
            .expect("playlist");
        let ids: Vec<i64> = uids.iter().filter_map(|u| a.track_id(u)).collect();
        a.lib.add_to_playlist(list, &ids).expect("add");
    }
    a
}

/// Writes the host's cut of `names` (with this access) and gives its place.
fn cut(a: &mut Dev, names: &[&str], access: &str) -> GuestShare {
    a.export();
    let lists = names
        .iter()
        .map(|n| ShareList {
            key: list_key(a, n),
            access: access.to_owned(),
            since: 0,
        })
        .collect();
    let share = GuestShare {
        guest: G.to_owned(),
        host_name: "Ana".to_owned(),
        folder: "f".to_owned(),
        dir: a.root().join("share-out"),
        lists,
    };
    share_export::export(&mut a.lib, A, &share).expect("cut");
    share
}

/// Takes the share in with every list in it accepted.
fn receive(g: &mut Dev, share: &GuestShare) -> ImportReport {
    let all = share.lists.iter().map(|l| l.key.clone()).collect();
    receive_accepting(g, share, all)
}

fn receive_accepting(g: &mut Dev, share: &GuestShare, accepted: BTreeSet<String>) -> ImportReport {
    let gate = Gate {
        accepted,
        host: A.to_owned(),
        mine: [G, G2].map(str::to_owned).into(),
    };
    let options = ImportOptions {
        backup_dir: Some(g.root().join("backups")),
        confirmed: true,
        device_name: G.to_owned(),
    };
    match Importer::new(G, &share.dir)
        .with_gate(gate)
        .run(&mut g.lib, &options, &CancelToken::new())
        .expect("receive")
    {
        ImportOutcome::Applied(r) => r,
        ImportOutcome::NeedsConfirm(p) => panic!("needs confirm: {p:?}"),
    }
}

/// Sam, with a track and a playlist of his own, after receiving `names`.
fn sam_with(a: &mut Dev, names: &[&str]) -> (Dev, GuestShare) {
    let share = cut(a, names, "read");
    let mut g = Dev::new(G);
    g.add_track("g1", "Mine");
    let mine = g.playlist("Own");
    let id = g.track_id("g1").expect("g1");
    g.lib.add_to_playlist(mine, &[id]).expect("add");
    g.export();
    receive(&mut g, &share);
    (g, share)
}

fn question(g: &mut Dev) -> Vec<Withdrawn> {
    share_answer::withdrawn(g.lib.sync_connection()).expect("questions")
}

#[test]
fn a_shared_list_shows_under_shared_with_me_and_is_noted_as_the_hosts() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["P1"]);
    assert_eq!(
        paths(&mut g),
        ["Own", FOLDER_NAME, &format!("{FOLDER_NAME}/P1")]
    );
    assert_eq!(titles(&mut g, &format!("{FOLDER_NAME}/P1")), ["One", "Two"]);
    let marks = share_in::marks(g.lib.sync_connection()).expect("marks");
    let p1 = node(&mut g, &format!("{FOLDER_NAME}/P1"));
    assert_eq!(marks.lists.len(), 1);
    assert_eq!(marks.lists[0].node, p1);
    assert_eq!(marks.lists[0].host_name, "Ana", "the name it came with");
    assert_eq!(marks.lists[0].access, "read");
    assert!(!marks.lists[0].withdrawn);
    assert_eq!(marks.folders, [node(&mut g, FOLDER_NAME)]);
}

#[test]
fn a_track_sam_already_has_keeps_his_data_and_a_new_one_follows_the_host() {
    let mut a = host();
    a.set_rating("u1", 2);
    let share = cut(&mut a, &["P1"], "read");
    let mut g = Dev::new(G);
    g.add_track("u1", "My One");
    g.set_rating("u1", 5);
    g.export();
    receive(&mut g, &share);
    assert_eq!(
        titles(&mut g, &format!("{FOLDER_NAME}/P1")),
        ["My One", "Two"]
    );
    a.set_title("u1", "One (host edit)");
    a.set_title("u2", "Two (host edit)");
    let share = cut(&mut a, &["P1"], "read");
    receive(&mut g, &share);
    assert_eq!(
        titles(&mut g, &format!("{FOLDER_NAME}/P1")),
        ["My One", "Two (host edit)"]
    );
    let u1 = g.track_id("u1").expect("u1");
    assert_eq!(g.lib.track(u1).expect("row").expect("track").rating, 5);
}

#[test]
fn a_read_only_list_cannot_be_changed_below_any_screen() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["P1"]);
    let before = g.snap();
    let p1 = node(&mut g, &format!("{FOLDER_NAME}/P1"));
    let folder = node(&mut g, FOLDER_NAME);
    let own = node(&mut g, "Own");
    let g1 = g.track_id("g1").expect("g1");
    let refused = [
        ("add", g.lib.add_to_playlist(p1, &[g1])),
        ("remove one", g.lib.remove_from_playlist(p1, 0)),
        ("remove", g.lib.remove_entries(p1, &[0])),
        ("reorder", g.lib.move_playlist_entries(p1, &[1], 0)),
        ("comment", g.lib.set_entry_comment(p1, 0, "x")),
        ("notes", g.lib.set_playlist_note(p1, "x")),
        ("rename", g.lib.rename_node(p1, "Mine now")),
        ("delete", g.lib.delete_node(p1)),
        ("move out", g.lib.move_node(p1, None)),
        ("move in", g.lib.move_node(own, Some(folder))),
        ("delete the folder", g.lib.delete_node(folder)),
        ("rename the folder", g.lib.rename_node(folder, "x")),
        (
            "new list in it",
            g.lib
                .create_node(Some(folder), NodeKind::Playlist, "x", None)
                .map(drop),
        ),
    ];
    for (what, result) in refused {
        assert!(result.is_err(), "{what} must be refused");
    }
    assert_eq!(g.snap(), before, "nothing changed");
    // His own lists are as free as ever.
    g.lib.add_to_playlist(own, &[g1]).expect("own add");
    g.lib.rename_node(own, "Still mine").expect("own rename");
    // His collection is his: deleting a shared track takes it out.
    let u1 = g.track_id("u1").expect("u1");
    g.lib.delete_tracks(&[u1]).expect("delete from collection");
    assert_eq!(titles(&mut g, &format!("{FOLDER_NAME}/P1")), ["Two"]);
}

#[test]
fn a_track_put_back_returns_to_a_read_only_list() {
    let mut a = host();
    let (mut g, share) = sam_with(&mut a, &["P1"]);
    let p1 = format!("{FOLDER_NAME}/P1");
    let u1 = g.track_id("u1").expect("u1");
    let kept = g.lib.keep_track(u1).expect("keep").expect("track");
    g.lib.delete_tracks(&[u1]).expect("delete");
    g.lib
        .bring_back(&kept, Path::new("/music/u1.mp3"))
        .expect("back");
    assert_eq!(titles(&mut g, &p1), ["One", "Two"]);
    let list = node(&mut g, &p1);
    let g1 = g.track_id("g1").expect("g1");
    assert!(
        g.lib.add_to_playlist(list, &[g1]).is_err(),
        "still locked after"
    );
    receive(&mut g, &share);
    assert_eq!(titles(&mut g, &p1), ["One", "Two"], "once");
}

#[test]
fn the_lock_on_the_entries_follows_the_access() {
    let mut a = host();
    let share = cut(&mut a, &["P1"], "read_write");
    let mut g = Dev::new(G);
    g.add_track("g1", "Mine");
    g.export();
    receive(&mut g, &share);
    let p1 = node(&mut g, &format!("{FOLDER_NAME}/P1"));
    let g1 = g.track_id("g1").expect("g1");
    g.lib.add_to_playlist(p1, &[g1]).expect("may add");
    g.lib.set_playlist_note(p1, "mine too").expect("may note");
    assert!(
        g.lib.delete_node(p1).is_err(),
        "the list itself is the host's"
    );
    // Back to Read only at the next cut.
    let share = cut(&mut a, &["P1"], "read");
    receive(&mut g, &share);
    assert!(g.lib.add_to_playlist(p1, &[g1]).is_err());
    assert!(g.lib.rename_node(p1, "x").is_err());
    // An access a later version knows reads as Read only.
    let share = cut(&mut a, &["P1"], "owner_later");
    receive(&mut g, &share);
    assert!(g.lib.add_to_playlist(p1, &[g1]).is_err());
}

#[test]
fn sam_never_writes_or_offers_a_shared_list_as_his_own() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["P1"]);
    let own = node(&mut g, "Own");
    // Edits around the shared folder make capture look at the top level.
    g.lib.rename_node(own, "Own 2").expect("rename");
    g.playlist("Another");
    g.export();
    let mut text = String::new();
    for e in fs::read_dir(shard::own_dir(g.root(), G))
        .expect("records")
        .flatten()
    {
        let path = e.path();
        if !path.file_name().is_some_and(|n| {
            let n = n.to_string_lossy();
            n.starts_with("node-") || n.starts_with("entry-")
        }) {
            continue;
        }
        text.push_str(&fs::read_to_string(path).expect("text"));
    }
    assert!(text.contains("Own 2"));
    assert!(
        !text.contains("P1") && !text.contains(FOLDER_NAME),
        "{text}"
    );
    let catalog = scope_db::catalog(&mut g.lib).expect("catalog");
    let names: BTreeSet<&str> = catalog.lists.values().map(|l| l.name.as_str()).collect();
    assert_eq!(names, BTreeSet::from(["Own 2", "Another"]));
    // His other own device gets his lists and nothing of the share.
    let mut g2 = Dev::new(G2);
    deliver(&g, &g2);
    g2.import();
    assert_eq!(paths(&mut g2), ["Another", "Own 2"]);
}

#[test]
fn syncing_ones_own_devices_is_as_it_was() {
    let mut devs = [Dev::new(G), Dev::new(G2)];
    devs[0].add_track("u1", "One");
    devs[0].add_track("u2", "Two");
    let list = devs[0].playlist("Set");
    let ids: Vec<i64> = ["u1", "u2"]
        .iter()
        .filter_map(|u| devs[0].track_id(u))
        .collect();
    devs[0].lib.add_to_playlist(list, &ids).expect("add");
    sync_all(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    // Every kind of edit the lock refuses elsewhere goes through and travels.
    let theirs = node(&mut devs[1], "Set");
    devs[1]
        .lib
        .move_playlist_entries(theirs, &[1], 0)
        .expect("reorder");
    devs[1].lib.rename_node(theirs, "Saturday").expect("rename");
    devs[1].lib.set_playlist_note(theirs, "note").expect("note");
    sync_all(&mut devs);
    assert_eq!(devs[0].snap(), devs[1].snap());
    assert_eq!(titles(&mut devs[0], "Saturday"), ["Two", "One"]);
    let id = node(&mut devs[0], "Saturday");
    devs[0].lib.delete_node(id).expect("delete");
    sync_all(&mut devs);
    assert_eq!(devs[1].lib.nodes().expect("nodes").len(), 0);
    for d in &mut devs {
        let marks = share_in::marks(d.lib.sync_connection()).expect("marks");
        assert_eq!(marks, share_in::Marks::default(), "nothing is noted");
    }
}

#[test]
fn a_hosts_records_cannot_touch_what_is_sams_or_anything_but_the_cut() {
    let mut a = host();
    let share = cut(&mut a, &["P1"], "read");
    let mut g = Dev::new(G);
    g.add_track("g1", "Mine");
    let own = g.playlist("Own");
    g.export();
    let own_key = list_key(&mut g, "Own");
    // A host that writes more than its cut: Sam's list, Sam's track, a
    // history session.
    let later = crate::clock::Clock::new(u64::MAX / 4, 0, A);
    let register = |kind, key: &str, group: &str, value| Register {
        kind,
        key: key.to_owned(),
        group: group.to_owned(),
        clock: later.clone(),
        value,
    };
    let dir = shard::own_dir(&share.dir, A);
    let bad = [
        register(
            Kind::Node,
            &own_key,
            "info",
            serde_json::json!({"name": "Taken", "kind": "playlist", "query": null}),
        ),
        register(Kind::Track, "g1", "@", exists_value(false)),
        register(Kind::Session, "forged", "@", exists_value(true)),
    ];
    for r in &bad {
        let name = dir.join(format!("{}-0001.jsonl", r.kind.as_str()));
        let one = tempfile::tempdir().expect("dir");
        shard::rewrite(one.path(), A, r.kind, std::slice::from_ref(r)).expect("write");
        fs::copy(
            one.path().join(format!("{}-0000.jsonl", r.kind.as_str())),
            name,
        )
        .expect("copy");
    }
    // Records of another device in the share folder are not read at all.
    shard::rewrite(
        &shard::own_dir(&share.dir, "DEV-X"),
        "DEV-X",
        Kind::Node,
        &[register(
            Kind::Node,
            "x",
            "info",
            serde_json::json!({"name": "Relayed", "kind": "playlist", "query": null}),
        )],
    )
    .expect("relayed");
    receive(&mut g, &share);
    assert_eq!(node(&mut g, "Own"), own, "his list keeps its name");
    assert!(g.track_id("g1").is_some(), "his track stays");
    assert!(!paths(&mut g).iter().any(|p| p.contains("Relayed")));
    assert_eq!(
        texts(&mut g, "SELECT name FROM history_sessions"),
        Vec::<String>::new()
    );
}

#[test]
fn nothing_changes_without_a_manifest_or_while_the_cut_is_still_arriving() {
    let mut a = host();
    let (mut g, mut share) = sam_with(&mut a, &["P1"]);
    let before = paths(&mut g);
    let manifest = fs::read_to_string(share.dir.join(MANIFEST)).expect("manifest");
    fs::remove_file(share.dir.join(MANIFEST)).expect("remove");
    receive(&mut g, &share);
    fs::write(share.dir.join(MANIFEST), "{ not json").expect("write");
    receive(&mut g, &share);
    // A manifest naming a list whose records are not here yet.
    let ahead = manifest.replace(&list_key(&mut a, "P1"), "not-arrived");
    fs::write(share.dir.join(MANIFEST), ahead).expect("write");
    receive(&mut g, &share);
    assert_eq!(paths(&mut g), before);
    assert_eq!(question(&mut g), []);
    // Taking in a share leaves a Fades without one alone.
    share.dir = a.root().join("nowhere");
    receive(&mut g, &share);
    assert_eq!(paths(&mut g), before);
}

#[test]
fn an_unticked_list_is_asked_about_once_and_kept_as_sams_own() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["P1", "P2"]);
    let share = cut(&mut a, &["P2"], "read");
    assert!(receive(&mut g, &share).shares_changed);
    let asked = question(&mut g);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].host, A);
    assert_eq!(asked[0].host_name, "Ana");
    assert_eq!(asked[0].names, ["P1"]);
    // Still locked until he answers, and the same question after a round.
    let p1 = node(&mut g, &format!("{FOLDER_NAME}/P1"));
    assert!(g.lib.rename_node(p1, "x").is_err());
    receive(&mut g, &share);
    assert_eq!(question(&mut g), asked);
    share_answer::keep(&mut g.lib, A).expect("keep");
    assert_eq!(question(&mut g), []);
    assert_eq!(
        paths(&mut g),
        [
            "Own".to_owned(),
            "P1".to_owned(),
            FOLDER_NAME.to_owned(),
            format!("{FOLDER_NAME}/P2")
        ]
    );
    let kept = node(&mut g, "P1");
    g.lib.rename_node(kept, "From Ana").expect("his now");
    g.lib.remove_entries(kept, &[0]).expect("his now");
    // It travels to his other device as his, with its tracks.
    g.export();
    let mut g2 = Dev::new(G2);
    deliver(&g, &g2);
    g2.import();
    assert_eq!(titles(&mut g2, "From Ana"), ["Two"]);
    // Never asked again, and sharing it again brings the host's beside it.
    let share = cut(&mut a, &["P1", "P2"], "read");
    receive(&mut g, &share);
    assert_eq!(question(&mut g), []);
    assert_eq!(titles(&mut g, "From Ana"), ["Two"]);
    assert_eq!(titles(&mut g, &format!("{FOLDER_NAME}/P1")), ["One", "Two"]);
}

#[test]
fn everything_unticked_can_be_deleted_and_arrived_audio_stays() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["P1"]);
    // The audio of u1 arrived; u2 is still a stand-in.
    sql(
        &mut g,
        "UPDATE tracks SET path = '/g/u1.mp3' WHERE uid = 'u1'",
    );
    let share = cut(&mut a, &[], "read");
    receive(&mut g, &share);
    assert_eq!(question(&mut g)[0].names, ["P1"]);
    share_answer::delete(&mut g.lib, A).expect("delete");
    assert_eq!(question(&mut g), []);
    assert_eq!(paths(&mut g), ["Own"], "the folder goes with the last one");
    assert!(g.track_id("u1").is_some(), "he has its audio");
    assert!(g.track_id("u2").is_none(), "a stand-in with no audio goes");
    assert!(g.track_id("g1").is_some());
    receive(&mut g, &share);
    assert_eq!(paths(&mut g), ["Own"], "it does not come back");
}

#[test]
fn a_list_shared_again_before_the_answer_stays_shared() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["P1"]);
    let share = cut(&mut a, &[], "read");
    receive(&mut g, &share);
    assert_eq!(question(&mut g).len(), 1);
    let share = cut(&mut a, &["P1"], "read");
    receive(&mut g, &share);
    assert_eq!(question(&mut g), []);
}

#[test]
fn a_shared_folder_follows_the_host_inside_and_a_list_in_one_goes_with_its_folder() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["Gigs"]);
    assert!(paths(&mut g).contains(&format!("{FOLDER_NAME}/Gigs/Late")));
    // The host removes a playlist inside the shared folder: no question.
    let late = node(&mut a, "Gigs/Late");
    a.lib.delete_node(late).expect("delete");
    let share = cut(&mut a, &["Gigs"], "read");
    receive(&mut g, &share);
    assert_eq!(question(&mut g), []);
    assert!(!paths(&mut g).iter().any(|p| p.contains("Late")));
    assert!(paths(&mut g).contains(&format!("{FOLDER_NAME}/Gigs/Set")));
    // One playlist of a folder, then unticked: the folder it came in goes
    // with it.
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["Set"]);
    let share = cut(&mut a, &[], "read");
    receive(&mut g, &share);
    assert_eq!(question(&mut g)[0].names, ["Set"]);
    share_answer::delete(&mut g.lib, A).expect("delete");
    assert_eq!(paths(&mut g), ["Own"]);
}

#[test]
fn removing_the_host_turns_its_lists_into_ones_own() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["P1"]);
    share_answer::release(&mut g.lib, A).expect("release");
    assert_eq!(paths(&mut g), ["Own", "P1"]);
    assert_eq!(question(&mut g), []);
    let p1 = node(&mut g, "P1");
    g.lib.rename_node(p1, "Mine").expect("his");
}

#[test]
fn a_folder_of_sams_with_the_same_name_as_a_shared_one_stays_his() {
    let mut a = host();
    let share = cut(&mut a, &["Gigs"], "read");
    // One folder "Gigs" before the share arrives, and one made after it.
    for before in [true, false] {
        let mut g = Dev::new(G);
        let make = |g: &mut Dev| {
            g.lib
                .create_node(None, NodeKind::Folder, "Gigs", None)
                .expect("folder")
        };
        let early = before.then(|| make(&mut g));
        g.export();
        receive(&mut g, &share);
        let own = early.unwrap_or_else(|| make(&mut g));
        g.export();
        receive(&mut g, &share);
        let list = g
            .lib
            .create_node(Some(own), NodeKind::Playlist, "Mine", None)
            .expect("his folder takes a list");
        g.lib.rename_node(own, "My gigs").expect("his to rename");
        g.export();
        receive(&mut g, &share);
        assert_eq!(node(&mut g, "My gigs/Mine"), list);
        assert!(paths(&mut g).contains(&format!("{FOLDER_NAME}/Gigs/Set")));
        let mut g2 = Dev::new(G2);
        deliver(&g, &g2);
        g2.import();
        assert_eq!(paths(&mut g2), ["My gigs", "My gigs/Mine"]);
    }
}

#[test]
fn a_library_that_never_synced_has_nothing_shared() {
    let mut lib = Library::open_in_memory().expect("library");
    let conn = lib.sync_connection();
    assert_eq!(
        share_in::marks(conn).expect("marks"),
        share_in::Marks::default()
    );
    assert_eq!(share_answer::withdrawn(conn).expect("questions"), []);
}

fn keys(a: &mut Dev, names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| list_key(a, n)).collect()
}

fn sam() -> Dev {
    let mut g = Dev::new(G);
    g.export();
    g
}

#[test]
fn nothing_comes_in_before_a_yes() {
    let mut a = host();
    let share = cut(&mut a, &["P1"], "read");
    let mut g = sam();
    receive_accepting(&mut g, &share, BTreeSet::new());
    assert_eq!(paths(&mut g), Vec::<String>::new());
    assert_eq!(
        texts(&mut g, "SELECT title FROM tracks"),
        Vec::<String>::new()
    );
    let offer = share_in::read_offer(&share.dir, A).expect("offer");
    assert_eq!(offer.lists[0].name, "P1");
    assert!(share_in::read_offer(&share.dir, G2).is_none(), "not theirs");
}

#[test]
fn only_what_was_accepted_comes_in_and_the_rest_with_a_later_yes() {
    let mut a = host();
    let share = cut(&mut a, &["P1", "P2"], "read");
    let mut g = sam();
    let p1 = keys(&mut a, &["P1"]);
    receive_accepting(&mut g, &share, p1.clone());
    assert_eq!(paths(&mut g), [FOLDER_NAME, &format!("{FOLDER_NAME}/P1")]);
    assert_eq!(
        texts(&mut g, "SELECT title FROM tracks ORDER BY title"),
        ["One", "Two"],
        "not the track of the list that was not accepted"
    );
    assert_eq!(
        share_in::track_uids(g.lib.sync_connection(), A)
            .expect("uids")
            .len(),
        2
    );
    // The yes comes later, with nothing new from the host.
    receive_accepting(&mut g, &share, keys(&mut a, &["P1", "P2"]));
    assert_eq!(titles(&mut g, &format!("{FOLDER_NAME}/P2")), ["Three"]);
}

#[test]
fn a_list_of_an_accepted_folder_ticked_by_itself_is_held_and_a_new_one_is_not() {
    let mut a = host();
    let (mut g, _) = sam_with(&mut a, &["Gigs"]);
    let asked: Vec<String> = keys(&mut a, &["Set", "P2"]).into_iter().collect();
    let held = share_in::held(g.lib.sync_connection(), A, &asked).expect("held");
    assert_eq!(held, keys(&mut a, &["Set"]));
}

#[test]
fn an_empty_manifest_withdraws_even_when_only_it_arrived() {
    let mut a = host();
    let (mut g, share) = sam_with(&mut a, &["P1"]);
    let manifest = fs::read_to_string(share.dir.join(MANIFEST)).expect("manifest");
    let start = manifest.find("\"lists\":[").expect("lists") + 9;
    let end = start + manifest[start..].find(']').expect("end");
    let empty = format!("{}{}", &manifest[..start], &manifest[end..]);
    fs::write(share.dir.join(MANIFEST), empty).expect("write");
    receive_accepting(&mut g, &share, BTreeSet::new());
    assert_eq!(question(&mut g)[0].names, ["P1"]);
}

/// A cut with its places beside it: the host's next cut keeps them, and
/// the guest takes the share in as before (the file is not a record).
#[test]
fn the_places_beside_a_cut_change_nothing_of_it() {
    let mut a = host();
    let share = cut(&mut a, &["P1"], "read");
    let places = crate::places::Places::from([("u1".to_owned(), "Sets/one.mp3".to_owned())]);
    crate::places::write_at(&share.dir, &places).expect("places");
    a.set_rating("u1", 3);
    let again = cut(&mut a, &["P1", "P2"], "read");
    assert_eq!(crate::places::read_at(&again.dir), places, "kept");
    let mut g = Dev::new(G);
    receive(&mut g, &again);
    assert_eq!(titles(&mut g, &format!("{FOLDER_NAME}/P1")), ["One", "Two"]);
    assert_eq!(titles(&mut g, &format!("{FOLDER_NAME}/P2")), ["Three"]);
}
