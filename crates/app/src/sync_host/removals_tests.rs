use fades_syncdata::leaving::Shared;

use super::*;
use crate::sync_host::Config;
use crate::sync_host::leaving::Done;

const DEVICE: &str = "PAD";

fn host(dir: &Path) -> SyncHost {
    SyncHost::new(Config {
        dir: Some(dir.to_owned()),
        ..Config::offline()
    })
}

/// 50 of 60 tracks of the collection "c" gone, as a round wrote it down.
fn kept_by_a_round(dir: &Path) -> Removal {
    let removal = Removal {
        at: 7,
        tracks: (0..50).map(|n| format!("u{n}")).collect(),
        of: 60,
    };
    let state = Leaving {
        collections: [(
            "c".to_owned(),
            Shared {
                asks: Some(removal.clone()),
                ..Shared::default()
            },
        )]
        .into(),
        ..Leaving::default()
    };
    state.write(&state_file(dir)).expect("written");
    removal
}

/// A round that looked and found `removals` of the collection "c".
fn looked(removals: &[Removal]) -> Done {
    let asks = removals.iter().map(|r| ("c".to_owned(), r.clone()));
    Done {
        asks: asks.collect(),
        looked: true,
        ..Done::default()
    }
}

fn shared() -> (SyncDevice, Collections) {
    let on = SyncSettings {
        devices: vec![SyncDevice {
            id: DEVICE.to_owned(),
            ..SyncDevice::default()
        }],
        ..SyncSettings::default()
    };
    let on = on.with_ticked(DEVICE, &pair::collection_item("c"), true, "MAC");
    let collections = Collections::default()
        .adopted("c", "Ingrid", 1, PathBuf::from("/m/Ingrid"))
        .expect("added");
    (on.devices[0].clone(), collections)
}

#[test]
fn the_question_is_asked_after_a_restart_and_so_is_its_answer_kept() {
    let dir = tempfile::tempdir().expect("folder");
    let removal = kept_by_a_round(dir.path());
    let (device, collections) = shared();
    let mut first = host(dir.path());
    let asked = first.removals_with(&device, &collections);
    let q = asked.first().expect("asked").clone();
    assert_eq!((q.name.as_str(), q.gone, q.of), ("Ingrid", 50, 60));
    assert!(first.asks_removal(&device));
    assert!(
        first.removal_replies().is_empty(),
        "no answer, nothing done"
    );
    first.reply_removal(&q, Reply::Remove);
    assert_eq!(first.removals_with(&device, &collections), []);
    assert!(!first.asks_removal(&device));
    drop(first);
    // The app starts again before any round ran.
    let mut again = host(dir.path());
    assert_eq!(again.removals_with(&device, &collections), []);
    let want = Replied {
        at: 7,
        reply: Reply::Remove,
    };
    assert_eq!(again.removal_replies().get("c"), Some(&want));
    assert_eq!(again.apart().aside, removal.tracks, "not fetched meanwhile");
    // A round that did not look leaves it; one that went by it ends it.
    again.removals_looked(&Done::default());
    assert_eq!(again.removal_replies().len(), 1);
    again.removals_looked(&looked(&[]));
    assert!(again.removal_replies().is_empty() && again.apart() == Apart::default());
    assert!(host(dir.path()).removal_replies().is_empty(), "for good");
}

#[test]
fn an_answer_is_not_one_to_a_later_removal() {
    let dir = tempfile::tempdir().expect("folder");
    let removal = kept_by_a_round(dir.path());
    let (device, collections) = shared();
    let mut h = host(dir.path());
    let q = h.removals_with(&device, &collections).remove(0);
    h.reply_removal(&q, Reply::Keep);
    let later = Removal { at: 9, ..removal };
    h.removals_looked(&looked(&[later]));
    assert_eq!(h.removals_with(&device, &collections)[0].at, 9);
    assert!(h.removal_replies().is_empty());
}

#[test]
fn only_the_devices_it_is_shared_with_are_asked_about() {
    let dir = tempfile::tempdir().expect("folder");
    kept_by_a_round(dir.path());
    let (_, collections) = shared();
    let other = SyncDevice {
        id: "PHONE".to_owned(),
        ..SyncDevice::default()
    };
    let mut h = host(dir.path());
    assert_eq!(h.removals_with(&other, &collections), []);
    assert!(!h.asks_removal(&other));
}

#[test]
fn unreadable_answers_are_none() {
    let dir = tempfile::tempdir().expect("folder");
    kept_by_a_round(dir.path());
    std::fs::write(replies_file(dir.path()), "broken").expect("file");
    let (device, collections) = shared();
    let mut h = host(dir.path());
    assert_eq!(h.removals_with(&device, &collections).len(), 1);
}
