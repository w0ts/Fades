use std::path::PathBuf;

use fades_syncdata::{SummaryCollection, SummaryList};

use super::*;

const PAD: &str = "PAD";
const MAC: &str = "MAC";

fn collections() -> Collections {
    Collections::from_folders(vec![PathBuf::from("/m")])
        .adopted("t", "Tracks", 1, PathBuf::from("/t"))
        .expect("added")
}

/// Settings as yesterday's version wrote them: Everything given to the
/// iPad, a playlist ticked, the kinds chosen.
fn yesterday() -> SyncSettings {
    serde_json::from_str(
        r#"{"devices":[{"id":"PAD","name":"iPad","scope":{"kind":"whole"},
            "shared":{"music":"everything","playlists":["p1"],
            "kinds":{"mappings":true,"kits":true,"prefs":true}}}],
            "settings":{"mappings":true,"kits":false,"prefs":true},
            "music":{"kind":"all"}}"#,
    )
    .expect("read")
}

fn some(ids: &[&str], lists: &[&str]) -> Scope {
    let set = |of: &[&str]| of.iter().map(|s| (*s).to_owned()).collect();
    Scope::Parts(Parts {
        collection_ids: set(ids),
        playlists: set(lists),
        ..Parts::default()
    })
}

/// Collections, but the lists `without` do not come along.
fn but(ids: &[&str], without: &[&str]) -> Scope {
    let set = |of: &[&str]| of.iter().map(|s| (*s).to_owned()).collect();
    Scope::Parts(Parts {
        collection_ids: set(ids),
        without: set(without),
        ..Parts::default()
    })
}

#[test]
fn yesterdays_choices_read_and_the_pair_starts_empty() {
    let s = yesterday();
    let d = &s.devices[0];
    assert!(d.pair.is_empty(), "nothing carried over");
    let none = BTreeSet::new();
    let now = given(d, Some(&none));
    assert_eq!(now.scope, some(&[], &[]), "not Everything");
    assert_eq!(now.kinds, Switches::NONE);
    let text = serde_json::to_string(&s).expect("written");
    assert!(!text.contains("\"shared\""), "no longer written");
    assert_eq!(
        serde_json::from_str::<SyncSettings>(&text).expect("read"),
        s
    );
}

#[test]
fn both_devices_give_the_pairs_ticks_and_a_held_item_is_left_out() {
    let s = yesterday()
        .with_ticked(PAD, "c:t", true, MAC)
        .with_ticked(PAD, "l:p1", true, MAC)
        .with_kind_ticked(PAD, pair::PREFS, true, MAC);
    let d = &s.devices[0];
    let none = BTreeSet::new();
    assert_eq!(given(d, Some(&none)).scope, some(&["t"], &["p1"]));
    assert!(given(d, Some(&none)).kinds.prefs);
    let held: BTreeSet<String> = ["l:p1".to_owned()].into();
    assert_eq!(given(d, Some(&held)).scope, but(&["t"], &["p1"]));
    assert_eq!(
        given(d, None).scope,
        some(&[], &[]),
        "summaries not here yet"
    );
    assert!(given(d, None).kinds.prefs, "settings do not wait");
    let all: Held = [(PAD.to_owned(), none)].into();
    assert_eq!(gives(&s, &all)["PAD"].scope, some(&["t"], &["p1"]));
    assert_eq!(shared_collections(&s, &all)["t"], [PAD]);
    let waits: Held = [(PAD.to_owned(), ["c:t".to_owned()].into())].into();
    assert!(shared_collections(&s, &waits).is_empty(), "held back");
    assert!(
        shared_collections(&s, &Held::new()).is_empty(),
        "not known yet"
    );
    assert_eq!(ticked_collections(&s)["t"], [PAD], "marked all the same");
    let off = s.with_ticked(PAD, "l:p1", false, MAC);
    assert_eq!(
        given(&off.devices[0], Some(&BTreeSet::new())).scope,
        but(&["t"], &["p1"])
    );
}

#[test]
fn a_playlist_that_comes_along_shows_ticked_and_can_be_unticked() {
    let mut own = library(
        &[
            ("inside", ListKind::Playlist, None, 5),
            ("other", ListKind::Playlist, None, 2),
        ],
        &[("t", 7)],
    );
    own.lists[0].brought_by = vec!["t".to_owned()];
    let none = BTreeSet::new();
    let seen = |pair: &Pair| {
        let lines = lines(pair, &none, &collections(), &own, &Summary::default());
        let on = |name: &str| {
            let l = lines.iter().find(|l| l.name == name).expect(name);
            (l.on, l.with)
        };
        (on("inside"), on("other"), total(&lines))
    };
    let pair = Pair::default().with_item("c:t", true, 1, MAC);
    let off = (false, None);
    assert_eq!(
        seen(&pair),
        ((true, Some(With::Collection)), off, (1, 7, 70))
    );
    let out = pair.with_item("l:inside", false, 2, MAC);
    assert_eq!(seen(&out), (off, off, (1, 7, 70)));
}

#[test]
fn the_other_devices_copy_is_folded_in_once() {
    let mac = yesterday().with_ticked(PAD, "c:t", true, MAC);
    let theirs = Pair::default().with_item("l:p1", true, u64::MAX / 2, PAD);
    let followed = mac
        .with_pairs_followed(&[(PAD.to_owned(), theirs.clone())].into())
        .expect("changed");
    let p = &followed.devices[0].pair;
    assert!(p.on("c:t") && p.on("l:p1"));
    assert!(
        followed
            .with_pairs_followed(&[(PAD.to_owned(), theirs)].into())
            .is_none(),
        "nothing new the second time"
    );
}

fn library(lists: &[(&str, ListKind, Option<&str>, usize)], cols: &[(&str, usize)]) -> Summary {
    Summary {
        lists: lists
            .iter()
            .map(|(key, kind, parent, tracks)| SummaryList {
                key: (*key).to_owned(),
                name: (*key).to_owned(),
                kind: Some(*kind),
                parent: parent.map(str::to_owned),
                tracks: *tracks,
                bytes: 10,
                brought_by: Vec::new(),
            })
            .collect(),
        collections: cols
            .iter()
            .map(|(id, tracks)| SummaryCollection {
                id: (*id).to_owned(),
                name: format!("{id} name"),
                tracks: *tracks,
                bytes: 70,
                ..SummaryCollection::default()
            })
            .collect(),
        ..Summary::default()
    }
}

#[test]
fn the_block_lists_both_libraries_once_and_counts_each_side() {
    let own = library(
        &[
            ("a folder", ListKind::Folder, None, 5),
            ("inside", ListKind::Playlist, Some("a folder"), 5),
            ("z", ListKind::Playlist, None, 2),
        ],
        &[("t", 7)],
    );
    let theirs = library(
        &[
            ("z", ListKind::Playlist, None, 3),
            ("pad only", ListKind::Playlist, None, 1),
        ],
        &[("t", 4), ("p", 2)],
    );
    let pair = Pair::default()
        .with_item("l:a folder", true, 1, MAC)
        .with_item("c:t", true, 1, MAC);
    let held: BTreeSet<String> = ["c:t".to_owned()].into();
    let lines = lines(&pair, &held, &collections(), &own, &theirs);
    let seen = |name: &str| {
        let l = lines.iter().find(|l| l.name == name).expect(name);
        (l.on, l.with, l.here, l.there)
    };
    assert_eq!(seen("Tracks"), (true, None, Some((7, 70)), Some((4, 70))));
    assert!(lines.iter().find(|l| l.name == "Tracks").expect("t").held);
    assert_eq!(seen("p name"), (false, None, None, Some((2, 70))));
    assert!(seen("a folder").0);
    assert_eq!(
        seen("inside"),
        (true, Some(With::Folder), Some((5, 10)), None)
    );
    assert_eq!(seen("z"), (false, None, Some((2, 10)), Some((3, 10))));
    assert_eq!(seen("pad only"), (false, None, None, Some((1, 10))));
    assert_eq!(lines.iter().filter(|l| l.name == "z").count(), 1, "once");
    assert_eq!(total(&lines), (2, 12, 80));
}
