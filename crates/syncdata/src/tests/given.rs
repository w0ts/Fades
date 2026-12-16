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
        cat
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
        },
        Side {
            dev: pad,
            before: none_before(&[MAC, PHONE]),
            gives: Some(nothing.clone()),
            collections: Vec::new(),
        },
        Side {
            dev: phone,
            before: none_before(&[MAC, PAD]),
            gives: Some(nothing),
            collections: Vec::new(),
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
