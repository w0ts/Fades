//! Per-device choices, made by the receiver: B takes only some parts of A;
//! A takes the whole of B. With some parts, only the picked lists, their
//! tracks and the picked collections' members come; history only with the
//! whole library. A device not chosen yet gives nothing.

use std::collections::{BTreeMap, BTreeSet};

use fades_bep::CancelToken;
use fades_library::NodeKind;

use super::*;
use crate::exporter::{ExportOptions, Exporter};
use crate::scope::{Catalog, Parts, Scope};
use crate::scope_db;
use crate::scope_file::{self, Local, Published, Summary, Take, Takes};

const A: &str = "DEV-A";
const B: &str = "DEV-B";

fn keys(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

/// A device's catalog, with `extra` filling in what the app would (smart
/// matches, collections).
fn catalog_of(d: &mut Dev, extra: &dyn Fn(&mut Catalog)) -> Catalog {
    let mut cat = scope_db::catalog(&mut d.lib).expect("catalog");
    extra(&mut cat);
    cat
}

fn key_of(d: &mut Dev, name: &str) -> String {
    scope_db::catalog(&mut d.lib)
        .expect("catalog")
        .lists
        .into_values()
        .find(|l| l.name == name)
        .map(|l| l.key)
        .expect("list")
}

fn parts_of(d: &mut Dev, names: &[&str]) -> Scope {
    let playlists = names.iter().map(|n| key_of(d, n)).collect();
    Scope::Parts(Parts {
        playlists,
        ..Parts::default()
    })
}

/// What one device chose for the other.
#[derive(Clone)]
struct Choice {
    scope: Scope,
    remove: BTreeSet<String>,
    held: bool,
}

impl Choice {
    fn whole() -> Self {
        Self {
            scope: Scope::Whole,
            remove: BTreeSet::new(),
            held: false,
        }
    }

    fn parts(scope: Scope) -> Self {
        Self {
            scope,
            ..Self::whole()
        }
    }

    fn held() -> Self {
        Self {
            held: true,
            ..Self::whole()
        }
    }

    fn takes(&self, other: &str) -> Takes {
        [(
            other.to_owned(),
            Local {
                scope: self.scope.clone(),
                remove: self.remove.clone(),
                held: self.held,
                ..Local::default()
            },
        )]
        .into()
    }
}

/// Exports with the device's catalog (`extra` fills in what the app would)
/// and what it takes from `other`.
fn export_taking(d: &mut Dev, other: &str, choice: &Choice, extra: &dyn Fn(&mut Catalog)) {
    let catalog = catalog_of(d, extra);
    let takes = scope_file::takes_for(d.root(), &choice.takes(other));
    Exporter::new(&d.id, d.root())
        .with_scope(Published {
            catalog,
            takes,
            gives: None,
        })
        .run(
            &mut d.lib,
            ExportOptions {
                identify: false,
                compact: false,
            },
            &CancelToken::new(),
        )
        .expect("export");
}

fn import_taking(d: &mut Dev, other: &str, choice: &Choice) -> crate::importer::ImportReport {
    let opts = ImportOptions {
        backup_dir: Some(d.root().join("backups")),
        confirmed: true,
        device_name: d.id.clone(),
    };
    match Importer::new(&d.id, d.root())
        .with_takes(choice.takes(other))
        .run(&mut d.lib, &opts, &CancelToken::new())
        .expect("import")
    {
        ImportOutcome::Applied(r) => r,
        ImportOutcome::NeedsConfirm(p) => panic!("needs confirm: {p:?}"),
    }
}

/// The choices of both devices, and what A's app fills in its catalog.
struct Pair<'a> {
    a_takes: Choice,
    b_takes: Choice,
    a_extra: &'a dyn Fn(&mut Catalog),
}

impl Pair<'_> {
    fn of(b_takes: Choice) -> Self {
        Self {
            a_takes: Choice::whole(),
            b_takes,
            a_extra: &|_| {},
        }
    }
}

/// One round: each exports, gets the other's files and imports.
fn round(devs: &mut [Dev; 2], pair: &Pair<'_>) {
    export_taking(&mut devs[0], B, &pair.a_takes, pair.a_extra);
    export_taking(&mut devs[1], A, &pair.b_takes, &|_| {});
    deliver(&devs[0], &devs[1]);
    deliver(&devs[1], &devs[0]);
    import_taking(&mut devs[0], B, &pair.a_takes);
    import_taking(&mut devs[1], A, &pair.b_takes);
}

fn rounds(devs: &mut [Dev; 2], pair: &Pair<'_>) {
    for _ in 0..3 {
        round(devs, pair);
    }
}

fn list_names(d: &mut Dev) -> Vec<String> {
    let conn = d.lib.sync_connection();
    let mut stmt = conn
        .prepare("SELECT name FROM nodes ORDER BY name")
        .expect("q");
    stmt.query_map([], |r| r.get(0))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("names")
}

fn entries(d: &mut Dev, name: &str) -> Vec<String> {
    let conn = d.lib.sync_connection();
    let mut stmt = conn
        .prepare(
            "SELECT t.uid FROM playlist_entries e JOIN nodes n ON n.id = e.node_id \
             JOIN tracks t ON t.id = e.track_id WHERE n.name = ?1 ORDER BY e.position",
        )
        .expect("q");
    stmt.query_map([name], |r| r.get(0))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("uids")
}

fn track_uids(d: &mut Dev) -> Vec<String> {
    let conn = d.lib.sync_connection();
    let mut stmt = conn
        .prepare("SELECT uid FROM tracks WHERE uid IS NOT NULL ORDER BY uid")
        .expect("q");
    stmt.query_map([], |r| r.get(0))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("uids")
}

/// A with tracks u1..u4, playlists P1 (u1, u2) and P2 (u2, u3), P3 (u4).
fn setup() -> [Dev; 2] {
    let mut devs = [Dev::new(A), Dev::new(B)];
    let a = &mut devs[0];
    for (uid, title) in [
        ("u1", "One"),
        ("u2", "Two"),
        ("u3", "Three"),
        ("u4", "Four"),
    ] {
        a.add_track(uid, title);
    }
    for (name, uids) in [
        ("P1", &["u1", "u2"][..]),
        ("P2", &["u2", "u3"]),
        ("P3", &["u4"]),
    ] {
        let list = a.playlist(name);
        let ids: Vec<i64> = uids.iter().filter_map(|u| a.track_id(u)).collect();
        a.lib.add_to_playlist(list, &ids).expect("add");
    }
    devs
}

fn add(d: &mut Dev, list: &str, uid: &str) {
    let id = d.track_id(uid).expect("track");
    let node: i64 = d
        .lib
        .sync_connection()
        .query_row("SELECT id FROM nodes WHERE name = ?1", [list], |r| r.get(0))
        .expect("list");
    d.lib.add_to_playlist(node, &[id]).expect("add");
}

#[test]
fn the_receiver_takes_parts_and_the_other_direction_stays_whole() {
    // B (an iPad) takes P1 and P2 of A (a Mac); A takes the whole of B.
    let mut devs = setup();
    let pair = Pair::of(Choice::parts(parts_of(&mut devs[0], &["P1", "P2"])));
    rounds(&mut devs, &pair);
    assert_eq!(
        track_uids(&mut devs[1]),
        ["u1", "u2", "u3"],
        "the picked tracks only"
    );
    assert_eq!(list_names(&mut devs[1]), ["P1", "P2"]);
    assert_eq!(entries(&mut devs[1], "P1"), ["u1", "u2"]);
    // A track in two picked playlists is in both.
    assert_eq!(entries(&mut devs[1], "P2"), ["u2", "u3"]);
    // What B makes comes home whole: A took everything of B.
    let mine = devs[1].playlist("Made on B");
    let id = devs[1].track_id("u1").expect("u1");
    devs[1].lib.add_to_playlist(mine, &[id]).expect("add");
    add(&mut devs[1], "P1", "u3");
    rounds(&mut devs, &pair);
    assert_eq!(list_names(&mut devs[0]), ["Made on B", "P1", "P2", "P3"]);
    assert_eq!(entries(&mut devs[0], "P1"), ["u1", "u2", "u3"]);
    assert_eq!(entries(&mut devs[1], "P1"), ["u1", "u2", "u3"]);
    // Edits of a picked track travel; a track left out stays out.
    devs[0].set_title("u1", "One (edit)");
    devs[0].set_title("u4", "Four (edit)");
    rounds(&mut devs, &pair);
    let row = devs[1].lib.track_by_uid("u1").expect("q").expect("row");
    assert_eq!(
        devs[1].lib.track(row).expect("q").expect("t").title,
        "One (edit)"
    );
    assert!(devs[1].track_id("u4").is_none());
}

#[test]
fn a_device_not_chosen_yet_gives_nothing_and_its_list_is_there_to_pick_from() {
    // B is empty and has accepted A but not chosen: nothing of A comes, only
    // A's list of playlists and collections (names and counts).
    let mut devs = setup();
    let a = &mut devs[0];
    a.add_track("u5", "Five");
    a.lib
        .create_node(
            None,
            NodeKind::Smartlist,
            "Gig",
            Some(r#"$COLLECTION == "Home""#),
        )
        .expect("smart");
    a.lib
        .create_node(None, NodeKind::Folder, "Sets", None)
        .expect("folder");
    let fill = |c: &mut Catalog| {
        c.collections.insert("Home".to_owned(), keys(&["u3", "u4"]));
        c.collections.insert("Crates".to_owned(), keys(&["u5"]));
        if let Some(l) = c.lists.values_mut().find(|l| l.name == "Gig") {
            l.tracks = keys(&["u3", "u4"]);
        }
    };
    let mut pair = Pair::of(Choice::held());
    pair.a_extra = &fill;
    rounds(&mut devs, &pair);
    assert!(
        track_uids(&mut devs[1]).is_empty(),
        "no track record before the choice"
    );
    assert_eq!(list_names(&mut devs[1]), Vec::<String>::new());
    // A's summary: what B's picker lists.
    let cat = catalog_of(&mut devs[0], &fill);
    let sizes: BTreeMap<String, u64> = cat.tracks.iter().map(|u| (u.clone(), 1000)).collect();
    let summary = Summary::of(&cat, &sizes);
    let catalog_dir = devs[1].root().join("catalog");
    scope_file::write_summary(&catalog_dir, A, &summary).expect("summary");
    let read = scope_file::read_summary(&catalog_dir, A)
        .expect("read")
        .expect("there");
    let names: Vec<&str> = read.lists.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        names.len(),
        5,
        "3 playlists, a smart list, a folder: {names:?}"
    );
    assert_eq!(read.collections.len(), 2);
    assert_eq!(read.tracks, 5);
    let p1 = read.lists.iter().find(|l| l.name == "P1").expect("P1");
    assert_eq!((p1.tracks, p1.bytes), (2, 2000));
    let text = fs::read_to_string(catalog_dir.join(format!("{}.json", shard::device_dir(A))))
        .expect("text");
    assert!(
        !text.contains("u1") && !text.contains("/music/"),
        "no identities, no paths"
    );
    // B picks two lists: only those, their tracks; nothing else.
    let mut pair = Pair::of(Choice::parts(parts_of(&mut devs[0], &["P1", "Gig"])));
    pair.a_extra = &fill;
    rounds(&mut devs, &pair);
    assert_eq!(list_names(&mut devs[1]), ["Gig", "P1"]);
    assert_eq!(track_uids(&mut devs[1]), ["u1", "u2", "u3", "u4"]);
    // What B publishes it takes: the tracks whose audio A offers it.
    let published = scope_file::read(devs[0].root(), &shard::device_dir(B))
        .expect("read")
        .expect("there");
    assert_eq!(
        published.take_of(&shard::device_dir(A)),
        Take::Tracks(keys(&["u1", "u2", "u3", "u4"]))
    );
}

#[test]
fn a_wiped_device_meeting_a_full_one_removes_nothing() {
    // A and B were in sync; B's library is wiped (a new, empty one under
    // the same device ID would be refused: a fresh install is a new ID).
    let mut devs = setup();
    rounds(&mut devs, &Pair::of(Choice::whole()));
    assert_eq!(track_uids(&mut devs[1]).len(), 4);
    let fresh = Dev::new("DEV-B2");
    let mut devs = [std::mem::replace(&mut devs[0], Dev::new("unused")), fresh];
    let before = devs[0].snap();
    // Before the choice and after it: nothing removed on A.
    for choice in [Choice::held(), Choice::whole()] {
        let pair = Pair {
            a_takes: Choice::whole(),
            b_takes: choice,
            a_extra: &|_| {},
        };
        for _ in 0..3 {
            export_taking(&mut devs[0], "DEV-B2", &pair.a_takes, &|_| {});
            export_taking(&mut devs[1], A, &pair.b_takes, &|_| {});
            deliver(&devs[0], &devs[1]);
            deliver(&devs[1], &devs[0]);
            let r = import_taking(&mut devs[0], "DEV-B2", &pair.a_takes);
            assert_eq!(
                r.effects,
                crate::project::Effects::default(),
                "nothing on A"
            );
            import_taking(&mut devs[1], A, &pair.b_takes);
        }
        assert_eq!(devs[0].snap(), before);
    }
    assert_eq!(track_uids(&mut devs[1]).len(), 4, "the whole of A came");
}

#[test]
fn a_choice_that_grows_brings_the_lists_and_their_later_edits() {
    let mut devs = setup();
    let small = Pair::of(Choice::parts(parts_of(&mut devs[0], &["P1"])));
    rounds(&mut devs, &small);
    assert_eq!(list_names(&mut devs[1]), ["P1"]);
    // P2 changes while left out on B.
    add(&mut devs[0], "P2", "u4");
    rounds(&mut devs, &small);
    assert_eq!(list_names(&mut devs[1]), ["P1"]);
    let big = Pair::of(Choice::parts(parts_of(&mut devs[0], &["P1", "P2"])));
    rounds(&mut devs, &big);
    assert_eq!(list_names(&mut devs[1]), ["P1", "P2"]);
    assert_eq!(entries(&mut devs[1], "P2"), ["u2", "u3", "u4"]);
    rounds(&mut devs, &Pair::of(Choice::whole()));
    assert_eq!(devs[0].snap(), devs[1].snap(), "whole again: identical");
}

#[test]
fn a_smaller_choice_kept_leaves_the_lists_there_and_stops_their_sync() {
    let mut devs = setup();
    rounds(&mut devs, &Pair::of(Choice::whole()));
    assert_eq!(list_names(&mut devs[1]), ["P1", "P2", "P3"]);
    let small = Pair::of(Choice::parts(parts_of(&mut devs[0], &["P1"])));
    add(&mut devs[0], "P2", "u4");
    rounds(&mut devs, &small);
    assert_eq!(list_names(&mut devs[1]), ["P1", "P2", "P3"], "kept");
    assert_eq!(
        entries(&mut devs[1], "P2"),
        ["u2", "u3"],
        "no longer synced"
    );
    // A deletes P3: B keeps its copy.
    let p3: i64 = devs[0]
        .lib
        .sync_connection()
        .query_row("SELECT id FROM nodes WHERE name = 'P3'", [], |r| r.get(0))
        .expect("p3");
    devs[0].lib.delete_node(p3).expect("delete");
    rounds(&mut devs, &small);
    assert_eq!(list_names(&mut devs[1]), ["P1", "P2", "P3"]);
    assert_eq!(list_names(&mut devs[0]), ["P1", "P2"]);
}

#[test]
fn a_smaller_choice_with_remove_removes_here_only_and_comes_back_when_it_grows() {
    let mut devs = setup();
    rounds(&mut devs, &Pair::of(Choice::whole()));
    let gone = keys(&[&key_of(&mut devs[0], "P2"), &key_of(&mut devs[0], "P3")]);
    let small = Pair::of(Choice {
        remove: gone,
        ..Choice::parts(parts_of(&mut devs[0], &["P1"]))
    });
    rounds(&mut devs, &small);
    assert_eq!(list_names(&mut devs[1]), ["P1"], "removed on B");
    assert_eq!(list_names(&mut devs[0]), ["P1", "P2", "P3"], "never on A");
    assert_eq!(track_uids(&mut devs[1]).len(), 4, "tracks stay");
    // Edits on A to a removed list do not bring it back...
    add(&mut devs[0], "P2", "u1");
    rounds(&mut devs, &small);
    assert_eq!(list_names(&mut devs[1]), ["P1"]);
    // ...a larger choice does, with what changed meanwhile.
    let big = Pair::of(Choice {
        remove: keys(&[&key_of(&mut devs[0], "P3")]),
        ..Choice::parts(parts_of(&mut devs[0], &["P1", "P2"]))
    });
    rounds(&mut devs, &big);
    assert_eq!(list_names(&mut devs[1]), ["P1", "P2"]);
    assert_eq!(entries(&mut devs[1], "P2"), ["u2", "u3", "u1"]);
    rounds(&mut devs, &Pair::of(Choice::whole()));
    assert_eq!(devs[0].snap(), devs[1].snap());
}

#[test]
fn a_picked_smart_list_brings_the_collections_its_rules_name() {
    let mut devs = setup();
    devs[0]
        .lib
        .create_node(
            None,
            NodeKind::Smartlist,
            "Gig picks",
            Some(r#"$COLLECTION == "Gig""#),
        )
        .expect("smart");
    let scope = parts_of(&mut devs[0], &["Gig picks"]);
    // What the app fills in: the collection's members and the matches.
    let fill = |c: &mut Catalog| {
        c.collections.insert("Gig".to_owned(), keys(&["u3", "u4"]));
        if let Some(l) = c.lists.values_mut().find(|l| l.name == "Gig picks") {
            l.tracks = keys(&["u3", "u4"]);
        }
    };
    let r = catalog_of(&mut devs[0], &fill).resolve(&scope);
    assert_eq!(r.tracks, keys(&["u3", "u4"]));
    let mut pair = Pair::of(Choice::parts(scope));
    pair.a_extra = &fill;
    rounds(&mut devs, &pair);
    assert_eq!(list_names(&mut devs[1]), ["Gig picks"]);
    assert_eq!(track_uids(&mut devs[1]), ["u3", "u4"]);
    let query: String = devs[1]
        .lib
        .sync_connection()
        .query_row(
            "SELECT query FROM nodes WHERE name = 'Gig picks'",
            [],
            |r| r.get(0),
        )
        .expect("query");
    assert_eq!(query, r#"$COLLECTION == "Gig""#);
    let synced = scope_db::synced_collections(devs[1].lib.sync_connection()).expect("synced");
    let want: BTreeSet<i64> = ["u3", "u4"]
        .iter()
        .filter_map(|u| devs[1].track_id(u))
        .collect();
    assert_eq!(synced, BTreeMap::from([("Gig".to_owned(), want)]));
}

#[test]
fn records_before_the_catalog_bring_nothing_until_it_arrives() {
    let mut devs = setup();
    let choice = Choice::parts(parts_of(&mut devs[0], &["P1"]));
    export_taking(&mut devs[0], B, &Choice::whole(), &|_| {});
    deliver(&devs[0], &devs[1]);
    let catalog = scope_file::file_of(devs[1].root(), &shard::device_dir(A));
    fs::remove_file(&catalog).expect("not yet arrived");
    // Held until its catalog says what it gives: nothing of its files is
    // read yet, so all of them are read once it is here.
    let report = import_taking(&mut devs[1], A, &choice);
    assert_eq!(track_uids(&mut devs[1]), Vec::<String>::new());
    assert_eq!(list_names(&mut devs[1]), Vec::<String>::new());
    assert_eq!(report.registers_changed, 0);
    deliver(&devs[0], &devs[1]);
    import_taking(&mut devs[1], A, &choice);
    assert_eq!(list_names(&mut devs[1]), ["P1"]);
    assert_eq!(track_uids(&mut devs[1]), ["u1", "u2"]);
}

#[test]
fn random_edits_converge_on_what_the_choice_holds() {
    // The lists B holds converge exactly; B's whole library comes back to A.
    let mut devs = setup();
    let pair = Pair::of(Choice::parts(parts_of(&mut devs[0], &["P1", "P2"])));
    rounds(&mut devs, &pair);
    for step in 0..12 {
        let (who, list) = (step % 2, ["P1", "P2"][step / 2 % 2]);
        let uid = ["u1", "u2", "u3"][step % 3];
        add(&mut devs[who], list, uid);
        if step % 3 == 0 {
            round(&mut devs, &pair);
        }
    }
    rounds(&mut devs, &pair);
    for list in ["P1", "P2"] {
        assert_eq!(
            entries(&mut devs[0], list),
            entries(&mut devs[1], list),
            "{list}"
        );
    }
    assert_eq!(list_names(&mut devs[1]), ["P1", "P2"]);
}

fn synced_uids(d: &mut Dev) -> BTreeMap<String, BTreeSet<String>> {
    let synced = scope_db::synced_collections(d.lib.sync_connection()).expect("synced");
    let uids = scope_db::track_uids(d.lib.sync_connection()).expect("uids");
    synced
        .into_iter()
        .map(|(n, ids)| (n, ids.iter().filter_map(|i| uids.get(i).cloned()).collect()))
        .collect()
}

fn mp3(c: &mut Catalog) {
    c.collections.insert("MP3".to_owned(), keys(&["u1", "u3"]));
}

#[test]
fn a_receiver_taking_the_whole_library_keeps_the_senders_collections() {
    let mut devs = setup();
    let mut pair = Pair::of(Choice::whole());
    pair.a_extra = &mp3;
    rounds(&mut devs, &pair);
    let want = BTreeMap::from([("MP3".to_owned(), keys(&["u1", "u3"]))]);
    assert_eq!(synced_uids(&mut devs[1]), want);
}

#[test]
fn a_receiver_taking_parts_keeps_the_collections_of_the_tracks_it_took() {
    let mut devs = setup();
    let scope = parts_of(&mut devs[0], &["P2"]);
    let mut pair = Pair::of(Choice::parts(scope));
    pair.a_extra = &mp3;
    rounds(&mut devs, &pair);
    assert_eq!(track_uids(&mut devs[1]), ["u2", "u3"]);
    // u1 is not taken: only u3 is listed under MP3.
    let want = BTreeMap::from([("MP3".to_owned(), keys(&["u3"]))]);
    assert_eq!(synced_uids(&mut devs[1]), want);
}

#[test]
fn collections_published_after_the_tracks_came_are_filled_in_later() {
    let mut devs = setup();
    let mut pair = Pair::of(Choice::whole());
    rounds(&mut devs, &pair);
    assert!(synced_uids(&mut devs[1]).is_empty());
    pair.a_extra = &mp3;
    round(&mut devs, &pair);
    let want = BTreeMap::from([("MP3".to_owned(), keys(&["u1", "u3"]))]);
    assert_eq!(synced_uids(&mut devs[1]), want);
}

/// The places come with the records; a round that brings nothing else says
/// that they changed, once.
#[test]
fn the_places_of_the_other_devices_files_are_taken_in() {
    let mut devs = setup();
    let pair = Pair::of(Choice::whole());
    rounds(&mut devs, &pair);
    let at = crate::places::records_dir(devs[0].root(), A);
    let places = [("u1".to_owned(), "(ingrid)/One.mp3".to_owned())].into();
    crate::places::write_at(&at, &places).expect("written");
    deliver(&devs[0], &devs[1]);
    assert!(import_taking(&mut devs[1], A, &pair.b_takes).places_changed);
    let id = devs[1].track_id("u1").expect("track");
    let conn = devs[1].lib.sync_connection();
    let found = crate::place_db::elsewhere(conn, None).expect("read");
    assert_eq!(found[&id], ["(ingrid)/One.mp3"]);
    assert!(!import_taking(&mut devs[1], A, &pair.b_takes).places_changed);
}

fn shared_mp3(devs: &mut [Dev; 2]) -> Pair<'static> {
    let mut pair = Pair::of(Choice::whole());
    pair.a_extra = &mp3;
    rounds(devs, &pair);
    let want = BTreeMap::from([("MP3".to_owned(), keys(&["u1", "u3"]))]);
    assert_eq!(synced_uids(&mut devs[1]), want);
    pair
}

fn collection_rows(d: &mut Dev) -> i64 {
    d.lib
        .sync_connection()
        .query_row("SELECT COUNT(*) FROM sync_collections", [], |r| r.get(0))
        .expect("count")
}

#[test]
fn a_device_that_stops_sharing_collections_leaves_none_behind() {
    let mut devs = setup();
    let mut pair = shared_mp3(&mut devs);
    pair.a_extra = &|_| {};
    round(&mut devs, &pair);
    assert!(synced_uids(&mut devs[1]).is_empty());
    assert_eq!(collection_rows(&mut devs[1]), 0);
}

#[test]
fn a_device_that_is_gone_or_held_leaves_no_collections() {
    let mut devs = setup();
    let pair = shared_mp3(&mut devs);
    // Held: nothing is taken from it, so its collections go too.
    import_taking(&mut devs[1], A, &Choice::held());
    assert_eq!(collection_rows(&mut devs[1]), 0);
    // Gone: its records folder is not there any more.
    let again = shared_mp3_again(&mut devs, &pair);
    let dir = devs[1]
        .root()
        .join(shard::RECORDS_DIR)
        .join(shard::device_dir(A));
    fs::remove_dir_all(dir).expect("gone");
    import_taking(&mut devs[1], A, &again.b_takes);
    assert_eq!(collection_rows(&mut devs[1]), 0);
}

fn shared_mp3_again<'a>(devs: &mut [Dev; 2], pair: &Pair<'a>) -> Pair<'a> {
    let next = Pair {
        a_takes: pair.a_takes.clone(),
        b_takes: pair.b_takes.clone(),
        a_extra: pair.a_extra,
    };
    rounds(devs, &next);
    assert_eq!(collection_rows(&mut devs[1]), 2);
    next
}

#[test]
fn a_row_an_earlier_version_left_for_an_unknown_device_is_cleaned_and_other_devices_stay() {
    let mut devs = setup();
    let pair = shared_mp3(&mut devs);
    let uid = "u2";
    devs[1]
        .lib
        .sync_connection()
        .execute(
            "INSERT INTO sync_collections (source, name, uid) VALUES ('OLD', 'Collection', ?1)",
            [uid],
        )
        .expect("old row");
    let id = devs[1].track_id(uid).expect("track");
    let listed: BTreeSet<String> = [shard::device_dir(A)].into();
    let seen =
        scope_db::synced_collections_of(devs[1].lib.sync_connection(), &listed).expect("synced");
    assert!(!seen.contains_key("Collection"), "ignored at read: {id}");
    assert!(
        scope_db::synced_collections(devs[1].lib.sync_connection())
            .expect("all")
            .contains_key("Collection")
    );
    round(&mut devs, &pair);
    assert_eq!(collection_rows(&mut devs[1]), 2, "only A's two rows stay");
    let want = BTreeMap::from([("MP3".to_owned(), keys(&["u1", "u3"]))]);
    assert_eq!(synced_uids(&mut devs[1]), want);
}
