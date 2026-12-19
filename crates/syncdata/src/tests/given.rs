//! The device that shares decides: each device publishes what it gives each
//! other one, and the one that receives takes exactly that, records and
//! audio. What was chosen on a device by an earlier version counts only for
//! a device that does not say what it gives.

use std::collections::BTreeSet;

use fades_bep::CancelToken;

use super::*;
use crate::exporter::{ExportOptions, Exporter};
use crate::given::{Given, Gives};
use crate::scope::{Catalog, CollectionInfo, Parts, Scope};
use crate::scope_db;
use crate::scope_file::{self, Local, Published, Take, Takes};
use crate::settings::Switches;

const MAC: &str = "DEV-MAC";
const PAD: &str = "DEV-PAD";
const PHONE: &str = "DEV-PHONE";

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

/// One device: its library, what it chose for the others before (an
/// earlier version's choice), what it gives them (`None`: not said, an
/// earlier version), and its collections (name, identity, members).
struct Side {
    dev: Dev,
    before: Takes,
    gives: Option<Gives>,
    collections: Vec<(&'static str, &'static str, BTreeSet<String>)>,
    /// Each collection's tracks by its name, whoever added them.
    holds: Vec<(&'static str, BTreeSet<String>)>,
}

impl Side {
    fn catalog(&mut self) -> Catalog {
        let mut cat = scope_db::catalog(&mut self.dev.lib).expect("catalog");
        for (name, id, members) in &self.collections {
            cat.collections.insert((*name).to_owned(), members.clone());
            cat.collection_info.push(CollectionInfo {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                ..CollectionInfo::default()
            });
        }
        // Every collection here has its tracks on all the devices.
        let uids = self.uids();
        let members = self
            .holds
            .iter()
            .map(|(name, m)| ((*name).to_owned(), m & &uids))
            .collect();
        cat.with_brought(&members)
    }

    /// Exports; gives the lines written.
    fn export(&mut self) -> usize {
        let catalog = self.catalog();
        let root = self.dev.root().to_owned();
        // An earlier version publishes what was chosen on it.
        let agreed = if self.gives.is_some() {
            scope_file::agreed(&root, &self.dev.id, &self.before)
        } else {
            self.before.clone()
        };
        let published = Published {
            catalog,
            takes: scope_file::takes_for(&root, &agreed),
            gives: self.gives.clone(),
        };
        Exporter::new(&self.dev.id, &root)
            .with_scope(published)
            .run(
                &mut self.dev.lib,
                ExportOptions {
                    identify: false,
                    compact: false,
                },
                &CancelToken::new(),
            )
            .expect("export")
            .lines_written
    }

    /// Imports; gives the registers changed.
    fn import(&mut self) -> usize {
        let opts = ImportOptions {
            backup_dir: Some(self.dev.root().join("backups")),
            confirmed: true,
            device_name: self.dev.id.clone(),
        };
        match Importer::new(&self.dev.id, self.dev.root())
            .with_takes(self.before.clone())
            .run(&mut self.dev.lib, &opts, &CancelToken::new())
            .expect("import")
        {
            ImportOutcome::Applied(r) => r.registers_changed,
            ImportOutcome::NeedsConfirm(p) => panic!("needs confirm: {p:?}"),
        }
    }

    fn uids(&mut self) -> BTreeSet<String> {
        let conn = self.dev.lib.sync_connection();
        let mut stmt = conn
            .prepare("SELECT uid FROM tracks WHERE uid IS NOT NULL")
            .expect("q");
        stmt.query_map([], |r| r.get(0))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("uids")
    }

    fn published(&self, by: &str) -> Published {
        scope_file::read(self.dev.root(), &shard::device_dir(by))
            .expect("readable")
            .expect("here")
    }
}

/// One round: everyone exports, gets everyone's files and imports. Gives
/// the lines written and the registers changed, in all.
fn round(sides: &mut [Side]) -> (usize, usize) {
    let written = sides.iter_mut().map(Side::export).sum();
    for from in 0..sides.len() {
        for to in 0..sides.len() {
            if from != to {
                deliver(&sides[from].dev, &sides[to].dev);
            }
        }
    }
    let changed = sides.iter_mut().map(Side::import).sum();
    (written, changed)
}

/// Everything, chosen on this device by an earlier version ("Music: All").
fn whole_before(others: &[&str]) -> Takes {
    others
        .iter()
        .map(|o| ((*o).to_owned(), Local::default()))
        .collect()
}

/// "Music: None" of an earlier version: the records only.
fn none_before(others: &[&str]) -> Takes {
    others
        .iter()
        .map(|o| {
            let local = Local {
                scope: Scope::Parts(Parts::default()),
                no_audio: true,
                ..Local::default()
            };
            ((*o).to_owned(), local)
        })
        .collect()
}

fn collections(ids: &[&str]) -> Given {
    Given {
        scope: Scope::Parts(Parts {
            collection_ids: set(ids),
            ..Parts::default()
        }),
        kinds: Switches::NONE,
    }
}

fn gives(to: &[(&str, Given)]) -> Gives {
    to.iter()
        .map(|(d, g)| (shard::device_dir(d), g.clone()))
        .collect()
}

/// The person's state when both update: the Mac with "Music: All" chosen
/// before, the collection Tracks ticked for the iPad and the iPhone and
/// Compos for the iPad; the other devices with "Music: None" before and
/// nothing ticked.
fn present_state() -> Vec<Side> {
    let mut mac = Dev::new(MAC);
    for uid in ["t1", "t2", "c1", "rest"] {
        mac.add_track(uid, uid);
    }
    let mut pad = Dev::new(PAD);
    pad.add_track("pad-own", "On the iPad");
    let mut phone = Dev::new(PHONE);
    phone.add_track("phone-own", "On the iPhone");
    let nothing = gives(&[(MAC, Given::nothing())]);
    vec![
        Side {
            dev: mac,
            before: whole_before(&[PAD, PHONE]),
            gives: Some(gives(&[
                (PAD, collections(&["tracks", "compos"])),
                (PHONE, collections(&["tracks"])),
            ])),
            collections: vec![
                ("Tracks", "tracks", set(&["t1", "t2"])),
                ("Compos", "compos", set(&["c1"])),
            ],
            holds: Vec::new(),
        },
        Side {
            dev: pad,
            before: none_before(&[MAC, PHONE]),
            gives: Some(nothing.clone()),
            collections: Vec::new(),
            holds: Vec::new(),
        },
        Side {
            dev: phone,
            before: none_before(&[MAC, PAD]),
            gives: Some(nothing),
            collections: Vec::new(),
            holds: Vec::new(),
        },
    ]
}

#[test]
fn each_device_gets_exactly_what_the_mac_ticked_for_it_and_later_rounds_are_silent() {
    let mut sides = present_state();
    for _ in 0..3 {
        round(&mut sides);
    }
    assert_eq!(sides[0].uids(), set(&["t1", "t2", "c1", "rest"]), "the Mac");
    assert_eq!(sides[1].uids(), set(&["pad-own", "t1", "t2", "c1"]));
    assert_eq!(sides[2].uids(), set(&["phone-own", "t1", "t2"]));
    // The audio: what each takes of the Mac, and what the Mac offers.
    let mac_dir = shard::device_dir(MAC);
    let pad = sides[1].published(PAD);
    assert_eq!(pad.takes[&mac_dir], Take::Tracks(set(&["t1", "t2", "c1"])));
    let phone = sides[2].published(PHONE);
    assert_eq!(phone.takes[&mac_dir], Take::Tracks(set(&["t1", "t2"])));
    let mac = sides[0].published(MAC);
    let nothing = Take::Tracks(BTreeSet::new());
    for dir in [shard::device_dir(PAD), shard::device_dir(PHONE)] {
        assert_eq!(mac.takes.get(&dir), Some(&nothing), "the Mac gets no audio");
    }
    assert_eq!(
        mac.given_tracks(&shard::device_dir(PHONE)),
        Some(set(&["t1", "t2"]))
    );
    assert_eq!(round(&mut sides), (0, 0), "nothing more to say");
    assert_eq!(round(&mut sides), (0, 0));
}

#[test]
fn unticking_sends_nothing_new_and_deletes_nothing() {
    let mut sides = present_state();
    for _ in 0..3 {
        round(&mut sides);
    }
    sides[0].gives = Some(gives(&[(PAD, collections(&["compos"]))]));
    sides[0].dev.set_title("t1", "Renamed after");
    for _ in 0..2 {
        round(&mut sides);
    }
    assert_eq!(sides[1].uids(), set(&["pad-own", "t1", "t2", "c1"]));
    assert_eq!(sides[2].uids(), set(&["phone-own", "t1", "t2"]));
    let title: String = sides[2]
        .dev
        .lib
        .sync_connection()
        .query_row("SELECT title FROM tracks WHERE uid = 't1'", [], |r| {
            r.get(0)
        })
        .expect("title");
    assert_eq!(
        title, "t1",
        "no longer given: it stays, and no longer follows"
    );
    let phone = sides[2].published(PHONE);
    assert_eq!(
        phone.takes[&shard::device_dir(MAC)],
        Take::Tracks(BTreeSet::new())
    );
}

#[test]
fn with_one_device_not_updated_nothing_is_lost_and_rounds_settle() {
    let mut sides = present_state();
    // The iPhone runs an earlier version: it says nothing of what it gives,
    // and takes the whole Mac as chosen on it before.
    sides[2].gives = None;
    sides[2].before = whole_before(&[MAC, PAD]);
    for _ in 0..3 {
        round(&mut sides);
    }
    assert_eq!(
        sides[0].uids(),
        set(&["t1", "t2", "c1", "rest", "phone-own"])
    );
    assert!(
        sides[2]
            .uids()
            .is_superset(&set(&["phone-own", "t1", "t2"]))
    );
    // It asks for everything; the Mac offers it only what it gives it.
    let phone = sides[2].published(PHONE);
    let asked = &phone.takes[&shard::device_dir(MAC)];
    assert_eq!(*asked, Take::Whole);
    let mac = sides[0].published(MAC);
    let given = mac.given_tracks(&shard::device_dir(PHONE));
    assert_eq!(
        crate::given::offered(asked, given.as_ref()),
        Take::Tracks(set(&["t1", "t2"]))
    );
    assert_eq!(round(&mut sides), (0, 0), "nothing more to say");
}

/// Every side's lists settled (both devices know the pair's one list).
fn settle(sides: &mut [Side]) {
    for side in sides {
        for local in side.before.values_mut() {
            local.settled = true;
        }
    }
}

/// The iPad after syncing, with the audio of t1 copied to it.
fn pad_with_audio_of_t1() -> Vec<Side> {
    let mut sides = present_state();
    for _ in 0..3 {
        round(&mut sides);
    }
    let copied = crate::track_map::link_file(&mut sides[1].dev.lib, "t1", "/pad/Tracks/t1.mp3");
    assert!(copied.expect("linked"));
    sides
}

#[test]
fn starting_empty_keeps_all_audio_here_and_lets_only_the_stand_ins_go() {
    let mut sides = pad_with_audio_of_t1();
    settle(&mut sides);
    // Every pair starts empty: the Mac gives nothing any more.
    sides[0].gives = Some(gives(&[(PAD, Given::nothing()), (PHONE, Given::nothing())]));
    for _ in 0..2 {
        round(&mut sides);
    }
    assert_eq!(sides[1].uids(), set(&["pad-own", "t1"]), "t2, c1: no audio");
    assert_eq!(sides[2].uids(), set(&["phone-own"]));
    assert_eq!(sides[0].uids(), set(&["t1", "t2", "c1", "rest"]), "the Mac");
    // Shared again: everything is back, the copied file still t1's.
    sides[0].gives = Some(gives(&[(PAD, collections(&["tracks", "compos"]))]));
    for _ in 0..2 {
        round(&mut sides);
    }
    assert_eq!(sides[1].uids(), set(&["pad-own", "t1", "t2", "c1"]));
    let path: String = sides[1]
        .dev
        .lib
        .sync_connection()
        .query_row("SELECT path FROM tracks WHERE uid = 't1'", [], |r| r.get(0))
        .expect("t1");
    assert_eq!(path, "/pad/Tracks/t1.mp3");
}

#[test]
fn nothing_goes_while_a_list_is_unknown_or_audio_just_came() {
    let all = set(&["pad-own", "t1", "t2", "c1"]);
    let empty = || Some(gives(&[(PAD, Given::nothing())]));
    // The pair is not known the same on both sides yet.
    let mut sides = pad_with_audio_of_t1();
    sides[0].gives = empty();
    round(&mut sides);
    assert_eq!(sides[1].uids(), all, "not settled");
    // The Mac runs an earlier version again: it says nothing.
    let mut sides = pad_with_audio_of_t1();
    settle(&mut sides);
    sides[0].gives = None;
    round(&mut sides);
    assert_eq!(sides[1].uids(), all, "an earlier version");
    // Its catalog is missing, or cannot be read.
    for damaged in [None, Some("not json")] {
        let mut sides = pad_with_audio_of_t1();
        settle(&mut sides);
        let file = scope_file::file_of(sides[1].dev.root(), &shard::device_dir(MAC));
        match damaged {
            None => std::fs::remove_file(&file).expect("removed"),
            Some(text) => std::fs::write(&file, text).expect("damaged"),
        }
        sides[1].import();
        assert_eq!(sides[1].uids(), all, "catalog {damaged:?}");
    }
    // A listed device nothing has come from yet.
    let mut sides = pad_with_audio_of_t1();
    sides[1]
        .before
        .insert("DEV-NEW".to_owned(), Local::default());
    settle(&mut sides);
    sides[0].gives = empty();
    round(&mut sides);
    assert_eq!(sides[1].uids(), all, "a device not heard yet");
    // t2's file came, its row does not know yet.
    let mut sides = pad_with_audio_of_t1();
    settle(&mut sides);
    for local in sides[1].before.values_mut() {
        local.audio_here = set(&["t2"]);
    }
    sides[0].gives = empty();
    round(&mut sides);
    assert_eq!(sides[1].uids(), set(&["pad-own", "t1", "t2"]));
}

/// The tracks of the playlist `name`, in order.
fn listed(side: &mut Side, name: &str) -> Vec<String> {
    let conn = side.dev.lib.sync_connection();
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

fn node(side: &mut Side, name: &str) -> i64 {
    side.dev
        .lib
        .sync_connection()
        .query_row("SELECT id FROM nodes WHERE name = ?1", [name], |r| r.get(0))
        .expect("the list")
}

fn fill(side: &mut Side, name: &str, uids: &[&str]) {
    let list = side.dev.playlist(name);
    let rows: Vec<i64> = uids
        .iter()
        .map(|u| side.dev.track_id(u).expect("track"))
        .collect();
    side.dev.lib.add_to_playlist(list, &rows).expect("add");
}

fn take_first(side: &mut Side, name: &str) {
    let list = node(side, name);
    let lib = &mut side.dev.lib;
    lib.remove_from_playlist(list, 0).expect("removed");
}

/// The Mac's collection Tracks (t1, t2) shared both ways with the iPad,
/// which adds none of its own; x1 is in no shared collection.
fn shared_tracks() -> Vec<Side> {
    let mut mac = Dev::new(MAC);
    for uid in ["t1", "t2", "x1"] {
        mac.add_track(uid, uid);
    }
    let side = |dev, other: &str, own: &[&str]| Side {
        dev,
        before: none_before(&[other]),
        gives: Some(gives(&[(other, collections(&["tracks"]))])),
        collections: vec![("Tracks", "tracks", set(own))],
        holds: vec![("Tracks", set(&["t1", "t2"]))],
    };
    let mut sides = vec![side(mac, PAD, &["t1", "t2"]), side(Dev::new(PAD), MAC, &[])];
    fill(&mut sides[0], "Mixed", &["t1", "x1", "t2"]);
    fill(&mut sides[0], "Single", &["t2"]);
    fill(&mut sides[0], "Elsewhere", &["x1"]);
    rounds(&mut sides);
    sides
}

/// Rounds until nothing changes.
fn rounds(sides: &mut [Side]) {
    for _ in 0..6 {
        if round(sides) == (0, 0) {
            return;
        }
    }
    panic!("the rounds do not settle");
}

#[test]
fn a_shared_collection_brings_its_playlists_without_the_tracks_outside_it() {
    let mut sides = shared_tracks();
    assert_eq!(listed(&mut sides[1], "Mixed"), ["t1", "t2"]);
    assert_eq!(listed(&mut sides[1], "Single"), ["t2"]);
    assert_eq!(sides[1].uids(), set(&["t1", "t2"]));
    let lists = scope_db::catalog(&mut sides[1].dev.lib).expect("catalog");
    assert_eq!(lists.lists.len(), 2, "not Elsewhere");
}

#[test]
fn edits_of_a_playlist_that_came_along_go_both_ways() {
    let mut sides = shared_tracks();
    // On the iPad, which added none of the tracks itself.
    take_first(&mut sides[1], "Mixed");
    fill(&mut sides[1], "From the iPad", &["t1"]);
    rounds(&mut sides);
    assert_eq!(listed(&mut sides[0], "Mixed"), ["x1", "t2"], "x1 stays");
    assert_eq!(listed(&mut sides[0], "From the iPad"), ["t1"]);
    // The last track of the collection taken out, on either device.
    take_first(&mut sides[0], "Single");
    take_first(&mut sides[1], "From the iPad");
    take_first(&mut sides[1], "Mixed");
    rounds(&mut sides);
    for side in &mut sides {
        assert_eq!(listed(side, "Single"), Vec::<String>::new());
        assert_eq!(listed(side, "From the iPad"), Vec::<String>::new());
    }
    assert_eq!(listed(&mut sides[0], "Mixed"), ["x1"]);
}
