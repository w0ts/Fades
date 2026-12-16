//! Read and write (`share_back`, `share_intake`): a host (`DEV-A`) with a
//! second own device (`DEV-A2`) and Sam (`DEV-G`), and a Sam who sends what
//! he is not allowed to.

use std::fs;
use std::path::PathBuf;

use fades_library::sound;
use serde_json::{Value, json};

use super::*;
use crate::clock::Clock;
use crate::record::{Kind, Register, exists_value};
use crate::scope_db;
use crate::share_back::{self, BackOut};
use crate::share_export::{self, GuestShare, ShareList};
use crate::share_in::Gate;
use crate::share_intake::{self, Intake, IntakeReport, awaited, kept_from};

const A: &str = "DEV-A";
const A2: &str = "DEV-A2";
const G: &str = "DEV-G";
const NEW: &str = "0123456789abcdef0123456789abcdef";
const EXTENSIONS: &[&str] = &["mp3"];

fn key_of(d: &mut Dev, name: &str) -> String {
    scope_db::catalog(&mut d.lib)
        .expect("catalog")
        .lists
        .into_values()
        .find(|l| l.name == name)
        .map(|l| l.key)
        .expect("list")
}

/// The key of the shared playlist, whatever it is called by now.
fn shared_key(a: &mut Dev) -> String {
    let renamed = a
        .lib
        .nodes()
        .expect("nodes")
        .iter()
        .any(|n| n.name == "Friday");
    key_of(a, if renamed { "Friday" } else { "P1" })
}

fn node(d: &mut Dev, name: &str) -> i64 {
    let nodes = d.lib.nodes().expect("nodes");
    nodes
        .iter()
        .find(|n| n.name == name)
        .map_or_else(|| panic!("no {name}: {nodes:?}"), |n| n.id)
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

fn count(d: &mut Dev, query: &str) -> i64 {
    d.lib
        .sync_connection()
        .query_row(query, [], |r| r.get(0))
        .expect("count")
}

/// The host: P1 (u1, u2) which is shared, and Secret (u3) which is not.
fn host() -> Dev {
    let mut a = Dev::new(A);
    for (uid, title) in [("u1", "One"), ("u2", "Two"), ("u3", "Hidden")] {
        a.add_track(uid, title);
    }
    for (name, uids) in [("P1", &["u1", "u2"][..]), ("Secret", &["u3"])] {
        let list = a.playlist(name);
        let ids: Vec<i64> = uids.iter().filter_map(|u| a.track_id(u)).collect();
        a.lib.add_to_playlist(list, &ids).expect("add");
    }
    a
}

fn cut(a: &mut Dev, access: &str) -> GuestShare {
    a.export();
    let share = GuestShare {
        guest: G.to_owned(),
        host_name: "Ana".to_owned(),
        folder: "f".to_owned(),
        dir: a.root().join("share-out"),
        lists: vec![ShareList {
            key: shared_key(a),
            access: access.to_owned(),
            since: 0,
        }],
    };
    share_export::export(&mut a.lib, A, &share).expect("cut");
    share
}

fn receive(g: &mut Dev, share: &GuestShare) {
    let gate = Gate {
        host: A.to_owned(),
        mine: [G.to_owned()].into(),
        accepted: share.lists.iter().map(|l| l.key.clone()).collect(),
    };
    let options = ImportOptions {
        backup_dir: Some(g.root().join("backups")),
        confirmed: true,
        device_name: G.to_owned(),
    };
    Importer::new(G, &share.dir)
        .with_gate(gate)
        .run(&mut g.lib, &options, &CancelToken::new())
        .expect("receive");
}

fn back_of(g: &Dev, share: &GuestShare) -> BackOut {
    BackOut {
        host: A.to_owned(),
        received: share.dir.clone(),
        dir: g.root().join("share-back"),
        folder: "b".to_owned(),
    }
}

fn send_back(g: &mut Dev, share: &GuestShare) -> PathBuf {
    g.export();
    let back = back_of(g, share);
    share_back::export(&mut g.lib, G, &back).expect("back");
    back.dir
}

fn intake_of(dir: PathBuf, share: &GuestShare) -> Intake {
    Intake {
        guest: G.to_owned(),
        dir,
        audio: None,
        lists: share.lists.clone(),
        extensions: EXTENSIONS,
        confirmed: true,
    }
}

fn take(a: &mut Dev, intake: &Intake) -> IntakeReport {
    let backups = a.root().join("backups");
    share_intake::run(&mut a.lib, A, intake, Some(&backups), "Ana").expect("intake")
}

fn sam(a: &mut Dev) -> (Dev, GuestShare) {
    let share = cut(a, "read_write");
    let mut g = Dev::new(G);
    g.export();
    receive(&mut g, &share);
    (g, share)
}

/// Sam renames P1, writes a note, adds a track of his own and takes "One"
/// out.
fn edit(g: &mut Dev) {
    let p1 = node(g, "P1");
    g.lib.rename_node(p1, "Friday").expect("rename");
    g.lib.set_playlist_note(p1, "open with Mine").expect("note");
    g.add_track(NEW, "Mine");
    g.set_rating(NEW, 4);
    let mine = g.track_id(NEW).expect("new");
    g.lib.add_to_playlist(p1, &[mine]).expect("add");
    g.lib.remove_from_playlist(p1, 0).expect("remove");
}

fn vector_of(d: &mut Dev, uid: &str) -> Option<String> {
    let id = d.track_id(uid).expect("track");
    let conn = d.lib.sync_connection();
    let vector = sound::stored(conn, id, sound::MODEL).expect("read")?;
    sound::pack(&vector)
}

/// Sam brings a track with its vector to a host that knows the group, and to
/// one that does not (an earlier version, or a vector of another model): the
/// track comes either way.
#[test]
fn sound_vectors_go_both_ways_and_a_group_not_known_is_left_out_alone() {
    let vector = |x: f32| {
        let mut v = vec![0.01; sound::LEN];
        v[3] = x;
        v
    };
    for (group, dropped) in [(crate::track_map::SOUND, 0), ("sound:unknown", 1)] {
        let mut a = host();
        let one = a.track_id("u1").expect("u1");
        a.lib
            .save_sound(one, sound::MODEL, &vector(0.5))
            .expect("save");
        let (mut g, share) = sam(&mut a);
        assert_eq!(vector_of(&mut g, "u1"), sound::pack(&vector(0.5)));
        edit(&mut g);
        let mine = g.track_id(NEW).expect("new");
        g.lib
            .save_sound(mine, sound::MODEL, &vector(0.7))
            .expect("save");
        let dir = send_back(&mut g, &share);
        let file = crate::shard::own_dir(&dir, G).join("track-0000.jsonl");
        let text = fs::read_to_string(&file).expect("records");
        assert!(text.contains(crate::track_map::SOUND));
        fs::write(&file, text.replace(crate::track_map::SOUND, group)).expect("write");
        let report = take(&mut a, &intake_of(dir, &share));
        assert_eq!((report.tracks, report.dropped), (1, dropped), "{group}");
        let here = sound::pack(&vector(0.7)).filter(|_| dropped == 0);
        assert_eq!(vector_of(&mut a, NEW), here, "{group}");
    }
}

#[test]
fn read_and_write_comes_back_to_the_host_and_reaches_its_other_device() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    edit(&mut g);
    let dir = send_back(&mut g, &share);
    let report = take(&mut a, &intake_of(dir.clone(), &share));
    assert_eq!((report.tracks, report.removed, report.dropped), (1, 1, 0));
    assert!(report.backup.as_ref().is_some_and(|p| p.is_file()));
    assert_eq!(titles(&mut a, "Friday"), ["Two", "Mine"]);
    let list = node(&mut a, "Friday");
    assert_eq!(a.lib.playlist_note(list).expect("note"), "open with Mine");
    assert!(a.track_id("u1").is_some(), "only the entry went");
    let mine = a.track_id(NEW).expect("brought");
    let row = a.lib.track(mine).expect("row").expect("track");
    assert_eq!(row.rating, 4, "with its data");
    assert_eq!(row.path, format!("fades-sync:{NEW}"), "waiting for audio");
    assert_eq!(
        awaited(a.lib.sync_connection(), G).expect("awaited"),
        [NEW.to_owned()].into()
    );

    let again = take(&mut a, &intake_of(dir, &share));
    assert_eq!((again.changes, again.dropped), (0, 0), "nothing twice");

    // The host's other device gets it as the host's own.
    a.export();
    let mut a2 = Dev::new(A2);
    deliver(&a, &a2);
    a2.import();
    assert_eq!(titles(&mut a2, "Friday"), ["Two", "Mine"]);

    // Sam's next cut says the same, without sending him his own track.
    let share = cut(&mut a, "read_write");
    let theirs = crate::share_in::whole_cut(&share.dir, A);
    assert!(!theirs.iter().any(|r| r.kind == Kind::Track && r.key == NEW));
    receive(&mut g, &share);
    assert_eq!(titles(&mut g, "Friday"), ["Two", "Mine"]);
    assert_eq!(count(&mut g, "SELECT COUNT(*) FROM playlist_entries"), 2);
}

#[test]
fn the_audio_of_a_brought_track_joins_it_only_from_its_own_folder() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    edit(&mut g);
    let dir = send_back(&mut g, &share);
    let audio = a.root().join("from-sam");
    let mut intake = intake_of(dir, &share);
    intake.audio = Some(audio.clone());
    assert_eq!(take(&mut a, &intake).linked, 0, "nothing arrived yet");
    fs::create_dir_all(audio.join(NEW)).expect("dir");
    fs::write(audio.join(NEW).join("notes.txt"), "no").expect("text");
    assert_eq!(take(&mut a, &intake).linked, 0, "not an audio file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            a.root().join("elsewhere.mp3"),
            audio.join(NEW).join("a.mp3"),
        )
        .expect("link");
        assert_eq!(take(&mut a, &intake).linked, 0, "a link is not followed");
    }
    fs::write(audio.join(NEW).join("b.mp3"), "sound").expect("audio");
    assert_eq!(take(&mut a, &intake).linked, 1);
    let mine = a.track_id(NEW).expect("brought");
    let path = a.lib.track(mine).expect("row").expect("track").path;
    assert!(path.ends_with("b.mp3"), "{path}");
    assert!(
        awaited(a.lib.sync_connection(), G)
            .expect("awaited")
            .is_empty()
    );
}

#[test]
fn the_friends_edits_of_the_hosts_tracks_stay_with_the_friend() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    g.set_title("u2", "Two (Sam)");
    g.set_rating("u2", 5);
    let dir = send_back(&mut g, &share);
    let before = a.snap();
    assert_eq!(take(&mut a, &intake_of(dir, &share)).changes, 0);
    assert_eq!(a.snap(), before);
}

#[test]
fn a_share_that_is_read_only_or_unticked_is_not_read() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    edit(&mut g);
    let dir = send_back(&mut g, &share);
    let before = a.snap();
    let mut lowered = intake_of(dir.clone(), &share);
    lowered.lists[0].access = "read".to_owned();
    assert_eq!(
        take(&mut a, &lowered),
        IntakeReport {
            guest: G.to_owned(),
            ..IntakeReport::default()
        }
    );
    let mut unticked = intake_of(dir, &share);
    unticked.lists.clear();
    assert_eq!(take(&mut a, &unticked).changes, 0);
    assert_eq!(a.snap(), before);
}

#[test]
fn lowering_the_level_undoes_what_never_reached_the_host() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    edit(&mut g);
    g.export();
    let share_now = cut(&mut a, "read");
    receive(&mut g, &share_now);
    assert_eq!(titles(&mut g, "P1"), ["One", "Two"]);
    assert!(g.track_id(NEW).is_some(), "his track stays his");
    let p1 = node(&mut g, "P1");
    assert!(g.lib.rename_node(p1, "again").is_err(), "locked");
    // And nothing of it goes back any more.
    let dir = send_back(&mut g, &share_now);
    let before = a.snap();
    assert_eq!(take(&mut a, &intake_of(dir, &share)).changes, 0);
    assert_eq!(a.snap(), before);
}

#[test]
fn deleting_a_track_from_his_collection_removes_nothing_at_the_host() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    let one = g.track_id("u1").expect("u1");
    g.lib.delete_tracks(&[one]).expect("delete");
    // Also not with a later edit of the same list.
    g.add_track(NEW, "Mine");
    let (p1, mine) = (node(&mut g, "P1"), g.track_id(NEW).expect("new"));
    g.lib.add_to_playlist(p1, &[mine]).expect("add");
    let dir = send_back(&mut g, &share);
    take(&mut a, &intake_of(dir, &share));
    assert_eq!(titles(&mut a, "P1"), ["One", "Two", "Mine"]);
}

#[test]
fn a_track_put_back_adds_nothing_at_the_host() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    let one = g.track_id("u1").expect("u1");
    let kept = g.lib.keep_track(one).expect("keep").expect("track");
    g.lib.delete_tracks(&[one]).expect("delete");
    g.lib
        .bring_back(&kept, Path::new("/music/u1.mp3"))
        .expect("back");
    assert_eq!(titles(&mut g, "P1"), ["One", "Two"]);
    // Also not with a later edit of the same list.
    g.add_track(NEW, "Mine");
    let (p1, mine) = (node(&mut g, "P1"), g.track_id(NEW).expect("new"));
    g.lib.add_to_playlist(p1, &[mine]).expect("add");
    let dir = send_back(&mut g, &share);
    take(&mut a, &intake_of(dir, &share));
    assert_eq!(titles(&mut a, "P1"), ["One", "Two", "Mine"]);
}

#[test]
fn what_a_friend_changes_in_a_shared_list_never_reaches_his_own_devices() {
    let mut a = host();
    let (mut g, share) = sam(&mut a);
    edit(&mut g);
    send_back(&mut g, &share);
    let mut g2 = Dev::new("DEV-G2");
    deliver(&g, &g2);
    g2.import();
    assert_eq!(count(&mut g2, "SELECT COUNT(*) FROM nodes"), 0);
}

#[test]
fn a_large_removal_waits_for_a_yes() {
    let mut a = host();
    let list = node(&mut a, "P1");
    for i in 0..10 {
        let uid = format!("bulk{i}");
        a.add_track(&uid, "Bulk");
        let id = a.track_id(&uid).expect("bulk");
        a.lib.add_to_playlist(list, &[id]).expect("add");
    }
    let (mut g, share) = sam(&mut a);
    let p1 = node(&mut g, "P1");
    let all: Vec<_> = (0..12).collect();
    g.lib.remove_entries(p1, &all).expect("remove");
    let dir = send_back(&mut g, &share);
    let before = a.snap();
    let mut intake = intake_of(dir, &share);
    intake.confirmed = false;
    let report = take(&mut a, &intake);
    let plan = report.needs.expect("asks");
    assert_eq!(plan.friend.as_deref(), Some(G));
    assert_eq!(plan.would_remove.entries_removed, 12);
    assert_eq!(a.snap(), before, "nothing applied");
    intake.confirmed = true;
    let report = take(&mut a, &intake);
    assert!(report.backup.is_some());
    assert_eq!(titles(&mut a, "P1"), Vec::<String>::new());
    assert_eq!(count(&mut a, "SELECT COUNT(*) FROM tracks"), 13);
}

// --- a friend who sends what he may not ---------------------------------

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

fn reg(kind: Kind, key: &str, group: &str, value: Value) -> Register {
    Register {
        kind,
        key: key.to_owned(),
        group: group.to_owned(),
        clock: Clock::new(now_ms() + 1_000, 0, G),
        value,
    }
}

/// Writes these as Sam's record files, whatever they say.
fn forge(dir: &std::path::Path, registers: &[Register]) {
    let own = shard::own_dir(dir, G);
    for kind in Kind::ALL {
        let of_kind: Vec<Register> = registers
            .iter()
            .filter(|r| r.kind == kind)
            .cloned()
            .collect();
        shard::rewrite(&own, G, kind, &of_kind).expect("forge");
    }
}

fn entry(list: &str, uid: &str) -> [Register; 2] {
    let key = format!("{list}/u:{uid}/0");
    [
        reg(Kind::Entry, &key, "@", exists_value(true)),
        reg(Kind::Entry, &key, "pos", json!({ "order": "z" })),
    ]
}

#[test]
fn nothing_outside_the_shared_playlists_can_be_changed() {
    let mut a = host();
    let share = cut(&mut a, "read_write");
    let p1 = key_of(&mut a, "P1");
    let secret = key_of(&mut a, "Secret");
    let dir = a.root().join("forged");
    let name = json!({ "name": "Gone", "kind": "folder", "query": null });
    let tags = json!({ "title": "x" });
    let mut bad = vec![
        // The unshared list: its name, its existence, its entries.
        reg(Kind::Node, &secret, "info", name.clone()),
        reg(Kind::Node, &secret, "@", exists_value(false)),
        reg(
            Kind::Entry,
            &format!("{secret}/u:u3/0"),
            "@",
            exists_value(false),
        ),
        // The shared one: deleted, moved, or a made-up list.
        reg(Kind::Node, &p1, "@", exists_value(false)),
        reg(
            Kind::Node,
            &p1,
            "place",
            json!({ "parent": secret, "order": "a" }),
        ),
        reg(Kind::Node, "new-list", "info", name),
        // Tracks the host has: data, deletion; one nobody added.
        reg(Kind::Track, "u1", "tags", tags.clone()),
        reg(Kind::Track, "u3", "@", exists_value(false)),
        reg(Kind::Track, NEW, "tags", tags),
        // History.
        reg(Kind::Session, "s", "@", exists_value(true)),
        reg(Kind::Play, "s/1", "@", exists_value(true)),
        // An entry by path, and one into the unshared list.
        reg(
            Kind::Entry,
            &format!("{p1}/k:Macintosh HD/:x.mp3/0"),
            "@",
            exists_value(true),
        ),
    ];
    bad.extend(entry(&secret, "u1"));
    // Under another device's clock, and from the far future.
    let mut other = entry(&p1, "u3");
    for r in &mut other {
        r.clock = Clock::new(now_ms(), 0, A);
    }
    bad.extend(other);
    let mut future = reg(Kind::Node, &p1, "notes", json!({ "notes": "x" }));
    future.clock = Clock::new(now_ms() + 3_600_000, 0, G);
    bad.push(future);
    forge(&dir, &bad);
    // Records pretending to be the host's own, in the same folder.
    let host_dir = shard::own_dir(&dir, A);
    shard::rewrite(
        &host_dir,
        A,
        Kind::Node,
        &[reg(Kind::Node, &p1, "@", exists_value(false))],
    )
    .expect("forge");
    let before = a.snap();
    let report = take(&mut a, &intake_of(dir, &share));
    assert_eq!((report.changes, report.tracks), (0, 0));
    assert!(report.dropped > 0);
    assert_eq!(a.snap(), before, "not a row changed");
}

#[test]
fn a_track_he_cannot_see_is_never_sent_to_him_by_adding_it() {
    let mut a = host();
    let share = cut(&mut a, "read_write");
    let p1 = key_of(&mut a, "P1");
    let dir = a.root().join("forged");
    forge(&dir, &entry(&p1, "u3"));
    take(&mut a, &intake_of(dir, &share));
    assert_eq!(titles(&mut a, "P1").len(), 3);
    assert!(
        kept_from(a.lib.sync_connection(), G)
            .expect("kept")
            .contains("u3")
    );
    assert!(
        awaited(a.lib.sync_connection(), G)
            .expect("awaited")
            .is_empty()
    );
    let share = cut(&mut a, "read_write");
    let sent = crate::share_in::whole_cut(&share.dir, A);
    assert!(!sent.iter().any(|r| r.kind == Kind::Track && r.key == "u3"));
}

#[test]
fn a_new_track_with_data_of_the_wrong_shape_is_not_brought() {
    let mut a = host();
    let share = cut(&mut a, "read_write");
    let p1 = key_of(&mut a, "P1");
    let dir = a.root().join("forged");
    let mut sent = entry(&p1, NEW).to_vec();
    sent.push(reg(Kind::Track, NEW, "tags", json!({ "title": 7 })));
    sent.push(reg(
        Kind::Track,
        NEW,
        "file",
        json!({ "path": "/etc/hosts" }),
    ));
    forge(&dir, &sent);
    let before = a.snap();
    let report = take(&mut a, &intake_of(dir, &share));
    assert_eq!(report.tracks, 0);
    assert_eq!(a.snap(), before);
}
