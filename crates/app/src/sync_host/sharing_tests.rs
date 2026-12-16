use std::path::PathBuf;

use fades_syncdata::scope_file::SummaryCollection;
use fades_syncdata::{Local, Parts, Scope};

use super::*;

const ME: &str = "ME";

fn shared(id: &str, name: &str, named: u64, to: &[&str]) -> SummaryCollection {
    SummaryCollection {
        id: id.to_owned(),
        name: name.to_owned(),
        named,
        to: to.iter().map(|t| (*t).to_owned()).collect(),
        tracks: 3,
        bytes: 30,
    }
}

fn peer(id: &str, collections: Vec<SummaryCollection>) -> Peer {
    Peer {
        id: id.to_owned(),
        name: format!("{id} name"),
        collections: Some(collections),
    }
}

fn mac() -> Peer {
    peer(
        "MAC",
        vec![
            shared("t", "Tracks", 5, &[ME]),
            shared("c", "Compos", 5, &[]),
            shared("o", "Other", 5, &["PAD"]),
        ],
    )
}

fn here() -> Collections {
    Collections::from_folders(vec![PathBuf::from("/m")])
}

#[test]
fn what_is_shared_with_this_device_is_offered_until_added_or_ignored() {
    let offered = offers(&[mac()], ME, &here(), &[], &BTreeMap::new());
    let ids: Vec<&str> = offered.iter().map(|o| o.info.id.as_str()).collect();
    assert_eq!(ids, ["t"], "only what is ticked for this device");
    assert_eq!(
        (offered[0].tracks, offered[0].from.as_str()),
        (3, "MAC name")
    );
    let added = here()
        .adopted("t", "Tracks", 5, PathBuf::from("/d/Tracks"))
        .expect("added");
    assert!(offers_of(&added, &[]).is_empty(), "added");
    assert!(offers_of(&here(), &["t".to_owned()]).is_empty(), "ignored");
    let came: BTreeMap<String, BTreeMap<String, CollectionInfo>> = [(
        "MAC".to_owned(),
        [(
            "c".to_owned(),
            CollectionInfo {
                id: "c".to_owned(),
                name: "Compos".to_owned(),
                ..CollectionInfo::default()
            },
        )]
        .into(),
    )]
    .into();
    let with_music = offers(&[mac()], ME, &here(), &[], &came);
    assert_eq!(with_music.len(), 2, "its music came anyway");
}

fn offers_of(collections: &Collections, ignored: &[String]) -> Vec<Offer> {
    offers(&[mac()], ME, collections, ignored, &BTreeMap::new())
}

#[test]
fn an_own_devices_offers_are_added_by_themselves_unless_switched_off() {
    let mut settings = SyncSettings::default();
    settings.devices.push(SyncDevice {
        id: "MAC".to_owned(),
        ..SyncDevice::default()
    });
    let offers = offers_of(&here(), &[]);
    let root = PathBuf::from("/d");
    let added = auto_added(&here(), &offers, &settings, &root).expect("added");
    let i = added.index_of_id("t").expect("same identity");
    let c = &added.list()[i];
    assert_eq!(c.name, "Tracks");
    assert_eq!(c.folders, [PathBuf::from("/d/Tracks")]);
    assert!(added.is_active(i));
    assert!(auto_added(&added, &[], &settings, &root).is_none());
    settings.devices[0].add_offers = Some(false);
    assert!(auto_added(&here(), &offers, &settings, &root).is_none());
}

#[test]
fn the_newest_name_wins_and_an_older_fades_is_told() {
    let added = here()
        .adopted("t", "Tracks", 5, PathBuf::from("/d/Tracks"))
        .expect("added");
    let renamed = peer("MAC", vec![shared("t", "Tracks 2025", 9, &[ME])]);
    let next = added
        .with_names_followed(&their_names(&[renamed]))
        .expect("followed");
    assert_eq!(next.list()[1].name, "Tracks 2025");
    let older = peer("MAC", vec![shared("t", "Old name", 1, &[ME])]);
    assert!(next.with_names_followed(&their_names(&[older])).is_none());
    let old = peer("OLD", vec![shared("", "Music", 0, &[])]);
    assert_eq!(too_old(&[mac(), old]), ["OLD name"]);
}

#[test]
fn the_shares_added_here_are_taken_beside_the_music_choice() {
    let added = here()
        .adopted("t", "Tracks", 5, PathBuf::from("/d/Tracks"))
        .expect("added");
    let shares = taken_shares(&[mac()], ME, &added);
    assert_eq!(shares["MAC"], BTreeSet::from(["t".to_owned()]));
    let none = Local {
        scope: Scope::Parts(Parts::default()),
        no_audio: true,
        ..Local::default()
    };
    let whole = Local::default();
    let held = Local {
        held: true,
        ..none.clone()
    };
    let takes: Takes = [("MAC".to_owned(), none)].into();
    let got = with_shares(takes, &shares);
    let Scope::Parts(p) = &got["MAC"].scope else {
        panic!("parts")
    };
    assert_eq!(p.collection_ids, BTreeSet::from(["t".to_owned()]));
    assert!(!got["MAC"].no_audio, "the share's audio comes");
    let takes: Takes = [("MAC".to_owned(), whole.clone())].into();
    assert_eq!(with_shares(takes, &shares)["MAC"], whole);
    let takes: Takes = [("MAC".to_owned(), held.clone())].into();
    assert_eq!(with_shares(takes, &shares)["MAC"], held, "not chosen yet");
}
