//! Received music through the app: the Collection menu's mark for
//! receiving, the answers to the questions about received music, and a
//! collection renamed here carrying its pairings and people along.

use std::path::PathBuf;

use super::Harness;
use crate::collections::{CollectionAction, Collections, FIRST};
use crate::received::answer::Answer;
use crate::received::sweep::Need;
use crate::sync_host::guests::Guest;
use crate::sync_host::settings::{Paired, SyncDevice};

fn two_folders(h: &mut Harness) -> (PathBuf, PathBuf) {
    let (a, b) = (h.dir.join("A"), h.dir.join("B"));
    h.app.settings.collections = Collections::from_folders(vec![a.clone(), b.clone()]);
    (a, b)
}

#[test]
fn the_collection_menu_marks_where_received_music_goes() {
    let mut h = Harness::new("received-mark");
    let (_, b) = two_folders(&mut h);
    let folder = b.join("Synced");
    h.app
        .apply_collection_action(CollectionAction::Receive(0, Some(folder.clone())));
    assert_eq!(h.app.settings.collections.list()[0].receive, Some(folder));
    h.app
        .apply_collection_action(CollectionAction::Receive(0, None));
    assert_eq!(h.app.settings.collections.list()[0].receive, None);
}

#[test]
fn an_answer_saves_the_folder_or_the_pairing() {
    let mut h = Harness::new("received-answer");
    let (a, _) = two_folders(&mut h);
    h.app.settings.fades_sync.devices.push(SyncDevice {
        id: "MAC".to_owned(),
        ..SyncDevice::default()
    });
    let destination = Need::Destination {
        collection: FIRST.to_owned(),
        own: true,
    };
    h.app
        .answer_received(&destination, &Answer::Folder(a.join("Synced")));
    assert_eq!(
        h.app.settings.collections.list()[0].receive,
        Some(a.join("Synced"))
    );
    let pairing = Need::Pairing {
        device: "MAC".to_owned(),
        name: "Mac".to_owned(),
        theirs: "Techno".to_owned(),
    };
    h.app
        .answer_received(&pairing, &Answer::NewCollection("Techno".to_owned()));
    assert!(h.app.settings.collections.index_of("Techno").is_some());
    assert_eq!(
        h.app
            .settings
            .fades_sync
            .paired_with("MAC", "Techno")
            .as_deref(),
        Some("Techno")
    );
}

#[test]
fn renaming_a_collection_here_carries_its_pairings_and_people() {
    let mut h = Harness::new("received-rename");
    two_folders(&mut h);
    h.app.settings.fades_sync.devices.push(SyncDevice {
        id: "MAC".to_owned(),
        collections: vec![Paired {
            theirs: "Techno".to_owned(),
            ours: FIRST.to_owned(),
        }],
        ..SyncDevice::default()
    });
    h.app.settings.fades_sync.guests.push(Guest {
        id: "SAM".to_owned(),
        collection: FIRST.to_owned(),
        ..Guest::default()
    });
    h.app
        .apply_collection_action(CollectionAction::Rename(0, "Club".to_owned()));
    let sync = &h.app.settings.fades_sync;
    assert_eq!(sync.paired_with("MAC", "Techno").as_deref(), Some("Club"));
    assert_eq!(sync.guests[0].collection, "Club");
}
