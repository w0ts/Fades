//! Received music through the app: the Collection menu's mark for
//! receiving, the one question about someone else's music, and a
//! collection renamed here carrying its people along.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fades_bep::DeviceId;
use fades_library::Library;

use super::Harness;
use crate::collections::{CollectionAction, Collections, FIRST};
use crate::deck_view::LoadRequest;
use crate::received::answer::Answer;
use crate::received::sweep::Need;
use crate::sync_host::guests::Guest;
use crate::sync_host::moving::MoveView;
use crate::sync_host::settings::SyncDevice;
use crate::sync_host::{Config, LibrarySource, SyncHost};

fn two_folders(h: &mut Harness) -> (PathBuf, PathBuf) {
    let (a, b) = (h.dir.join("A"), h.dir.join("B"));
    h.app.settings.collections = Collections::from_folders(vec![a.clone(), b.clone()])
        .with_identities()
        .expect("given");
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
fn an_answer_saves_the_collection_someones_music_goes_into() {
    let mut h = Harness::new("received-answer");
    two_folders(&mut h);
    h.app.settings.fades_sync.guests.push(Guest {
        id: "SAM".to_owned(),
        ..Guest::default()
    });
    let person = Need::Person {
        id: "SAM".to_owned(),
        name: "Sam".to_owned(),
    };
    h.app
        .answer_received(&person, &Answer::Collection(FIRST.to_owned()));
    assert_eq!(h.app.settings.fades_sync.guests[0].collection, FIRST);
}

#[test]
fn renaming_a_collection_here_carries_its_people_and_keeps_its_identity() {
    let mut h = Harness::new("received-rename");
    two_folders(&mut h);
    let id = h.app.settings.collections.list()[0].id.clone();
    h.app.settings.fades_sync.guests.push(Guest {
        id: "SAM".to_owned(),
        collection: FIRST.to_owned(),
        ..Guest::default()
    });
    h.app
        .apply_collection_action(CollectionAction::Rename(0, "Club".to_owned()));
    let sync = &h.app.settings.fades_sync;
    assert_eq!(sync.guests[0].collection, "Club");
    let c = &h.app.settings.collections.list()[0];
    assert_eq!((c.id.as_str(), c.name.as_str()), (id.as_str(), "Club"));
    assert!(c.named > 0, "the newest name wins between devices");
}

/// Mac's track kept the earlier way, in `Imported/Fades Sync`; Mac's
/// collection Techno has the identity of the one collection here (folder
/// `Music`).
fn received_before(h: &mut Harness) -> (Arc<Mutex<Library>>, i64, PathBuf) {
    received_in(h, false)
}

/// The same, with Mac's track just arrived in staging (`staged`) instead.
fn received_in(h: &mut Harness, staged: bool) -> (Arc<Mutex<Library>>, i64, PathBuf) {
    let lib = Arc::new(Mutex::new(Library::open_in_memory().expect("library")));
    let dir = h.dir.join("sync");
    let legacy = h.dir.join("Imported").join("Fades Sync");
    *h.app.sync.borrow_mut() = SyncHost::new(Config {
        dir: Some(dir.clone()),
        library: LibrarySource::Shared(Arc::clone(&lib)),
        legacy_audio_dir: Some(legacy.clone()),
        audio_dir: Some(h.dir.join("incoming")),
        ..Config::offline()
    });
    let mac = DeviceId::from_bytes([2; 32]);
    h.app.settings.fades_sync.devices.push(SyncDevice {
        id: mac.to_string(),
        name: "Mac".to_owned(),
        ..SyncDevice::default()
    });
    let music = h.dir.join("Music");
    std::fs::create_dir_all(&music).expect("music");
    h.app.settings.collections = Collections::from_folders(vec![music])
        .with_identities()
        .expect("given");
    let mut published = fades_syncdata::scope_file::Published::default();
    published
        .catalog
        .collections
        .insert("Techno".to_owned(), ["u1".to_owned()].into());
    published
        .catalog
        .collection_info
        .push(fades_syncdata::CollectionInfo {
            id: h.app.settings.collections.list()[0].id.clone(),
            name: "Techno".to_owned(),
            ..fades_syncdata::CollectionInfo::default()
        });
    fades_syncdata::scope_file::write(
        &crate::sync_host::library_root(&dir),
        &mac.to_string(),
        &published,
    )
    .expect("catalog");
    // Mac says where it keeps the track (a file just arrived waits for it).
    let records = fades_syncdata::places::records_dir(
        &crate::sync_host::library_root(&dir),
        &mac.to_string(),
    );
    let places = [("u1".to_owned(), "One.wav".to_owned())].into();
    fades_syncdata::places::write_at(&records, &places).expect("places");
    let base = if staged {
        h.dir.join("incoming")
    } else {
        legacy
    };
    let folder = base.join(mac.short_text()).join("u1");
    std::fs::create_dir_all(&folder).expect("dir");
    let file = super::silent_wav(&folder, "One");
    let row = {
        let mut l = lib.lock().expect("lock");
        l.sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES (?1, 'One', 'u1')",
                [file.to_string_lossy()],
            )
            .expect("row");
        l.sync_connection().last_insert_rowid()
    };
    (lib, row, file)
}

fn path_of(lib: &Mutex<Library>, row: i64) -> String {
    lib.lock()
        .expect("lock")
        .path_of_row(row)
        .expect("read")
        .expect("row")
}

#[test]
fn music_received_before_moves_into_its_collection_on_request_and_back() {
    let mut h = Harness::new("received-move");
    let (lib, row, file) = received_before(&mut h);
    h.frame();
    assert_eq!(
        h.app.sync.borrow().move_view(),
        MoveView::Idle,
        "nothing on its own"
    );
    let settings = h.app.settings.fades_sync.clone();
    h.app
        .sync
        .borrow_mut()
        .check_move(&settings, BTreeMap::new());
    h.until("checked", |app| {
        matches!(app.sync.borrow().move_view(), MoveView::Checked { .. })
    });
    let MoveView::Checked { tracks, .. } = h.app.sync.borrow().move_view() else {
        unreachable!("checked");
    };
    assert_eq!(tracks, 1);
    assert!(file.is_file(), "the check moves nothing");
    h.app
        .sync
        .borrow_mut()
        .start_move(&settings, BTreeMap::new());
    h.until("moved", |app| {
        matches!(app.sync.borrow().move_view(), MoveView::Done { .. })
    });
    let moved = h.dir.join("Music").join("Mac").join("One.wav");
    assert_eq!(path_of(&lib, row), moved.to_string_lossy());
    assert!(h.app.sync.borrow().can_move_back());
    h.app.sync.borrow_mut().move_back();
    h.until("moved back", |app| {
        matches!(
            app.sync.borrow().move_view(),
            MoveView::Done { back: true, .. }
        )
    });
    assert_eq!(path_of(&lib, row), file.to_string_lossy());
    assert!(file.is_file() && !moved.exists());
}

#[test]
fn a_file_on_a_deck_moves_only_once_the_deck_lets_it_go() {
    let mut h = Harness::new("received-on-deck");
    let (lib, row, file) = received_in(&mut h, true);
    h.app.decks[0].load(LoadRequest::file(file.clone()));
    h.until("loaded", |app| app.decks[0].cues().is_some());
    for _ in 0..50 {
        h.frame();
    }
    assert!(file.is_file(), "not moved while on a deck");
    assert_eq!(path_of(&lib, row), file.to_string_lossy());
    let other = super::silent_wav(&h.dir, "Other");
    h.app.decks[0].load(LoadRequest::file(other));
    let placed = h.dir.join("Music").join("Mac").join("One.wav");
    let wanted = placed.to_string_lossy().into_owned();
    h.until("placed once let go", |_| path_of(&lib, row) == wanted);
    assert!(placed.is_file() && !file.exists());
}
