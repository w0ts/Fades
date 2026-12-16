use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use super::super::Collections;
use super::{CollectionInfo, Picked};

/// Collection (/Music, the first: loose tracks too), USB (/Volumes/USB)
/// and Vinyl (/Vinyl), USB alone on.
fn three() -> Collections {
    Collections::from_folders(vec![PathBuf::from("/Music")])
        .created("USB")
        .unwrap()
        .with_folder(1, PathBuf::from("/Volumes/USB"))
        .unwrap()
        .created("Vinyl")
        .unwrap()
        .with_folder(2, PathBuf::from("/Vinyl"))
        .unwrap()
        .with_identities()
        .unwrap()
        .toggled(0)
        .unwrap()
        .toggled(2)
        .unwrap()
}

const TRACKS: [(i64, &str); 6] = [
    (1, "/Music/a.mp3"),
    (2, "/Volumes/USB/b.mp3"),
    (3, "/Vinyl/c.mp3"),
    (4, "/Downloads/d.mp3"),
    (5, "/Arrived/e.mp3"),
    (6, "/Arrived/f.mp3"),
];

/// "MP3" (5) and "Vinyl" (6), as other devices sent them.
fn sent() -> BTreeMap<String, BTreeSet<i64>> {
    [
        ("MP3".to_owned(), [5].into()),
        ("Vinyl".to_owned(), [6].into()),
    ]
    .into()
}

fn sorted(set: Option<HashSet<i64>>) -> Option<Vec<i64>> {
    set.map(|s| {
        let mut ids: Vec<i64> = s.into_iter().collect();
        ids.sort_unstable();
        ids
    })
}

fn ids(c: &Collections, names: &[&str]) -> Vec<String> {
    c.infos(&[])
        .into_iter()
        .filter(|i| names.contains(&i.name.as_str()))
        .map(|i| i.id)
        .collect()
}

#[test]
fn collections_a_set_of_two_holds_their_folders_together() {
    let c = three();
    let picked = c.picked(&ids(&c, &["USB", "Vinyl"]), &[]);
    assert_eq!(
        picked,
        Picked {
            own: vec![1, 2],
            synced: Vec::new()
        }
    );
    let got = c.members_of(
        &picked,
        &BTreeMap::new(),
        &BTreeSet::new(),
        TRACKS.into_iter(),
    );
    assert_eq!(sorted(got), Some(vec![2, 3]), "no loose track: no first");
    let with_first = c.picked(&ids(&c, &["Collection", "USB"]), &[]);
    let got = c.members_of(
        &with_first,
        &BTreeMap::new(),
        &BTreeSet::new(),
        TRACKS.into_iter(),
    );
    assert_eq!(sorted(got), Some(vec![1, 2, 4, 5, 6]), "the loose ones too");
}

#[test]
fn collections_a_set_holds_its_folders_and_the_synced_ones_with_it() {
    let c = three();
    let sent = sent();
    let names: Vec<String> = sent.keys().cloned().collect();
    let vinyl = c.picked(&ids(&c, &["Vinyl"]), &names);
    assert_eq!(vinyl.synced, ["Vinyl"], "the namesake another device sent");
    let got = c.members_of(&vinyl, &sent, &BTreeSet::new(), TRACKS.into_iter());
    assert_eq!(sorted(got), Some(vec![3, 6]));
    let first = c.picked(&ids(&c, &["Collection"]), &names);
    let got = c.members_of(&first, &sent, &BTreeSet::new(), TRACKS.into_iter());
    assert_eq!(
        sorted(got),
        Some(vec![1, 4]),
        "the first does not take in what a synced collection holds"
    );
    let mp3 = c.picked(&["synced:MP3".to_owned()], &names);
    let got = c.members_of(&mp3, &sent, &BTreeSet::new(), TRACKS.into_iter());
    assert_eq!(sorted(got), Some(vec![5]));
}

#[test]
fn collections_the_active_set_is_what_the_collection_list_shows() {
    let c = three();
    let sent = sent();
    let names: Vec<String> = sent.keys().cloned().collect();
    let active = c.active_picked(&names);
    assert_eq!(active.own, [1]);
    let got = c.members_of(&active, &sent, &BTreeSet::new(), TRACKS.into_iter());
    assert_eq!(sorted(got), Some(vec![2, 5, 6]), "USB and every synced one");
    let one = Collections::from_folders(vec![PathBuf::from("/Music")]);
    let all = one.members_of(
        &one.active_picked(&[]),
        &BTreeMap::new(),
        &BTreeSet::new(),
        TRACKS.into_iter(),
    );
    assert_eq!(all, None, "one collection holds every track");
}

#[test]
fn collections_infos_list_this_devices_then_those_only_sent() {
    let c = three();
    let names = vec!["MP3".to_owned(), "vinyl".to_owned()];
    let infos = c.infos(&names);
    let shown: Vec<(&str, bool)> = infos.iter().map(|i| (i.name.as_str(), i.active)).collect();
    assert_eq!(
        shown,
        [
            ("Collection", false),
            ("USB", true),
            ("Vinyl", false),
            ("MP3", true)
        ]
    );
    assert_eq!(
        infos[3],
        CollectionInfo {
            id: "synced:MP3".into(),
            name: "MP3".into(),
            active: true
        }
    );
    assert!(infos[..3].iter().all(|i| !i.id.is_empty()));
}

#[test]
fn collections_unknown_ids_and_guest_drives_count_for_nothing() {
    let c = three();
    let picked = c.picked(&["KEY".to_owned(), "synced:Gone".to_owned()], &[]);
    assert_eq!(picked, Picked::default());
    let got = c.members_of(
        &picked,
        &BTreeMap::new(),
        &BTreeSet::new(),
        TRACKS.into_iter(),
    );
    assert_eq!(sorted(got), Some(Vec::new()));
}

#[test]
fn a_track_that_arrived_is_no_loose_track_of_the_first_collection() {
    let one = Collections::from_folders(vec![PathBuf::from("/Music")])
        .created("Other")
        .expect("created");
    let first = Picked {
        own: vec![0],
        ..Picked::default()
    };
    let tracks = [(1, "/Music/a.mp3"), (2, "/else/b.mp3"), (3, "/else/c.mp3")];
    let got = one.members_of(&first, &BTreeMap::new(), &[3].into(), tracks.into_iter());
    assert_eq!(sorted(got), Some(vec![1, 2]));
}
