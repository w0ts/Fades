//! What is shared with an own device, in its open card: the kinds of
//! settings, the collections and playlists of both devices, and the
//! question about two of one name (the rules are `sync_host::given`, tested
//! there).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fades_library::{Library, NodeKind};
use fades_syncdata::leaving::Reply;
use fades_syncdata::pair::{Pair, collection_item};
use fades_syncdata::scope_file::SummaryCollection;

use super::*;
use crate::features::Feature;
use crate::sync_host::LibrarySource;

const PAD: egui::Vec2 = egui::vec2(820.0, 4000.0);

/// A library with a folder of two playlists and one beside it.
fn library() -> Library {
    let mut library = Library::open_in_memory().expect("library");
    let folder = library
        .create_node(None, NodeKind::Folder, "Summer", None)
        .expect("folder");
    let mut list = |parent, name: &str, n: usize| {
        let list = library
            .create_node(parent, NodeKind::Playlist, name, None)
            .expect("playlist");
        for i in 0..n {
            let uid = format!("{name}-{i}");
            library
                .sync_connection()
                .execute(
                    "INSERT INTO tracks (path, title, uid) VALUES ('/m/' || ?1, ?1, ?1)",
                    [&uid],
                )
                .expect("track");
            let track = library.track_by_uid(&uid).expect("q").expect("row");
            library.add_to_playlist(list, &[track]).expect("add");
        }
    };
    list(Some(folder), "Beach", 2);
    list(Some(folder), "Terrace", 1);
    list(None, "Road mix", 3);
    library
}

/// The page with that library, the collection Tracks, and the device iPad
/// with its card open.
fn opened(size: egui::Vec2, name: &str) -> (Page, String) {
    let base = Config {
        library: LibrarySource::Shared(Arc::new(Mutex::new(library()))),
        ..Config::offline()
    };
    let mut p = Page::with(size, name, base);
    let own = p.own().to_string();
    let counted = Summary {
        collections: vec![SummaryCollection {
            id: "t".to_owned(),
            name: "Tracks".to_owned(),
            tracks: 2_414,
            bytes: 9_000_000_000,
            ..SummaryCollection::default()
        }],
        ..Summary::default()
    };
    p.handle.borrow_mut().hear_catalog(&own, &counted);
    p.s.collections =
        p.s.collections
            .adopted("t", "Tracks", 1, PathBuf::from("/d/Tracks"))
            .expect("added");
    let id = p.add_device(9);
    p.s.fades_sync = p.s.fades_sync.with_name(&id, "iPad");
    p.frames(2);
    p.click("iPad");
    (p, id)
}

impl Page {
    /// What is shared with the `i`th device listed.
    fn pair(&self, i: usize) -> &Pair {
        &self.s.fades_sync.devices[i].pair
    }

    /// Device `id` has one collection, `name`, of 12 tracks.
    fn hears(&mut self, id: &str, name: &str, key: &str) {
        let theirs = Summary {
            collections: vec![SummaryCollection {
                id: key.to_owned(),
                name: name.to_owned(),
                tracks: 12,
                bytes: 90_000_000,
                ..SummaryCollection::default()
            }],
            ..Summary::default()
        };
        self.handle.borrow_mut().hear_catalog(id, &theirs);
        self.frames(2);
    }
}

fn ticked(p: &Page, text: &str) -> Option<bool> {
    p.node(text).and_then(|n| n.on)
}

#[test]
fn the_card_has_one_list_for_both_devices() {
    for size in [PHONE, PAD, FULL] {
        let (mut p, _) = opened(size, "share");
        p.s.fades_sync = p.s.fades_sync.with_music(Music::NoAudio);
        p.frames(2);
        assert!(p.node("SHARED WITH IPAD").is_some(), "{:?}", p.texts());
        assert!(p.shows("Nothing is ticked yet."), "{:?}", p.texts());
        assert!(p.shows("Nothing shared yet"), "{:?}", p.texts());
        // Nothing is chosen for the person: no Everything any more.
        assert!(p.node("Everything").is_none() && p.node("Some").is_none());
        assert!(p.shows("2 414 tracks · ") || p.shows("2,414 tracks · "));
        p.click("Tracks (collection)");
        assert!(p.pair(0).on(&collection_item("t")));
        p.click("Road mix");
        assert_eq!(p.pair(0).ticked().count(), 2);
        // The list stays until Done, then only what is ticked is on show.
        assert!(p.node("Summer (folder)").is_some(), "{:?}", p.texts());
        p.click("Done");
        assert!(p.node("Summer (folder)").is_none(), "{:?}", p.texts());
        p.click("Choose…");
        p.click("Summer (folder)");
        let beach = p.node("Beach").expect("listed");
        assert!(beach.disabled && beach.on == Some(true), "goes along");
        p.click("Done");
        for node in &p.nodes {
            assert!(node.rect.max.x <= size.x, "{node:?} at {size:?}");
        }
    }
}

#[test]
fn what_is_only_on_the_other_device_can_be_ticked_here() {
    let (mut p, id) = opened(PHONE, "share-theirs");
    p.hears(&id, "Field notes", "theirs");
    assert!(p.shows("12 tracks · "), "{:?}", p.texts());
    assert!(p.shows("on iPad"), "{:?}", p.texts());
    p.click("Field notes (collection)");
    assert!(p.pair(0).on(&collection_item("theirs")));
    p.click("Field notes (collection)");
    assert!(!p.pair(0).on(&collection_item("theirs")), "unticked again");
}

#[test]
fn the_kinds_of_settings_are_per_pair_and_start_off() {
    let (mut p, _) = opened(PHONE, "share-kinds");
    let other = p.add_device(8);
    assert_eq!(ticked(&p, "Preferences"), Some(false), "nothing to begin");
    p.click("Preferences");
    assert_eq!(ticked(&p, "Preferences"), Some(true));
    let kinds = p.pair(0).kinds();
    assert!(kinds.prefs && !kinds.mappings && !kinds.kits);
    let s = &p.s.fades_sync;
    let same = s.devices.iter().find(|d| d.id == other).expect("listed");
    assert!(same.pair.is_empty(), "the other pair keeps its own");
}

#[test]
fn the_kits_are_offered_only_with_the_drum_machine() {
    let (mut p, _) = opened(PHONE, "share-kits");
    p.click("Kits");
    p.s.features = p.s.features.with(Feature::DrumMachine, false);
    p.frames(2);
    assert!(p.node("Kits").is_none(), "{:?}", p.texts());
    p.click("Preferences");
    assert!(p.pair(0).kinds().kits, "the choice is kept");
}

/// Both have a collection "Tracks", the one here ticked.
fn same_name(test: &str) -> (Page, String) {
    let (mut p, id) = opened(PHONE, test);
    p.s.fades_sync = p.s.fades_sync.with_music(Music::NoAudio);
    p.hears(&id, "tracks", "theirs");
    p.click("Tracks (collection)");
    (p, id)
}

#[test]
fn two_of_one_name_ask_in_a_dialog_and_later_leaves_it_on_the_card() {
    let (mut p, _) = same_name("share-conflict");
    assert!(p.shows("Same name on both devices"), "{:?}", p.texts());
    assert!(p.shows("Needs your answer"), "{:?}", p.texts());
    // Escape is Later.
    p.key(egui::Key::Escape);
    assert!(!p.shows("Same name on both devices"), "{:?}", p.texts());
    assert!(p.shows("Needs your answer"), "still on the card");
    p.click("Merge into one collection");
    assert!(!p.shows("Needs your answer"), "{:?}", p.texts());
    assert_eq!(p.pair(0).merges().len(), 1);
}

/// 50 of the 60 tracks of "Tracks", shared with the iPad, went here.
fn most_gone(size: egui::Vec2, test: &str) -> (Page, String) {
    let (mut p, id) = opened(size, test);
    p.s.fades_sync = p.s.fades_sync.with_music(Music::NoAudio);
    p.frames(2);
    p.click("Tracks (collection)");
    gone_at(&p, 7);
    p.frames(2);
    (p, id)
}

fn gone_at(p: &Page, at: u64) {
    let removal = fades_syncdata::leaving::Removal {
        at,
        tracks: (0..50).map(|n| format!("u{n}")).collect(),
        of: 60,
    };
    p.handle.borrow_mut().hear_removal("t", removal);
}

const ASKED: &str = "Remove on the other device too?";

#[test]
fn most_of_a_collection_gone_asks_and_each_answer_is_kept() {
    for (button, reply) in [
        ("Remove there too", Reply::Remove),
        ("Keep them", Reply::Keep),
    ] {
        let (mut p, _) = most_gone(FULL, "share-gone");
        assert!(p.shows(ASKED), "{:?}", p.texts());
        assert!(
            p.shows("50 of 60 tracks of \"Tracks\" are gone from this device. Remove them on iPad"),
            "{:?}",
            p.texts()
        );
        assert!(p.shows("Needs your answer"), "{:?}", p.texts());
        // Enter is no answer; Escape is Later: the card keeps asking.
        p.key(egui::Key::Enter);
        assert!(p.shows(ASKED), "{:?}", p.texts());
        p.key(egui::Key::Escape);
        assert!(!p.shows(ASKED), "{:?}", p.texts());
        assert_eq!(p.handle.borrow_mut().reply_of("t"), None);
        assert!(p.shows("Needs your answer"), "still on the card");
        p.click(button);
        assert_eq!(p.handle.borrow_mut().reply_of("t"), Some(reply));
        assert!(!p.shows("Needs your answer"), "{:?}", p.texts());
        assert!(p.node(button).is_none(), "{:?}", p.texts());
        // A later one is another question.
        gone_at(&p, 9);
        p.frames(2);
        assert!(p.shows(ASKED), "{:?}", p.texts());
    }
}

#[test]
fn the_other_devices_card_says_where_the_answer_is_waited_for() {
    let (mut p, id) = opened(PHONE, "share-gone-there");
    p.s.fades_sync = p.s.fades_sync.with_music(Music::NoAudio);
    p.frames(2);
    p.click("Tracks (collection)");
    let theirs = Summary {
        asks: [("t".to_owned(), 50)].into(),
        ..Summary::default()
    };
    p.handle.borrow_mut().hear_catalog(&id, &theirs);
    p.frames(2);
    assert!(
        p.shows("Waiting for your answer on iPad"),
        "{:?}",
        p.texts()
    );
    assert!(!p.shows(ASKED) && p.node("Keep them").is_none());
}

#[test]
fn renaming_the_one_here_settles_it() {
    let (mut p, _) = same_name("share-rename");
    p.key(egui::Key::Escape);
    p.click("Rename the one here…");
    p.frame(vec![egui::Event::Text(" at home".to_owned())]);
    p.frames(2);
    p.key(egui::Key::Enter);
    let i = p.s.collections.index_of_id("t").expect("still here");
    assert_eq!(p.s.collections.list()[i].name, "Tracks at home");
    assert!(!p.shows("Needs your answer"), "{:?}", p.texts());
    assert!(p.pair(0).merges().is_empty(), "nothing is merged");
}

/// The open card with each choice, on a phone, a tablet and a wide window.
#[test]
#[ignore = "writes pictures; set FADES_SYNC_SHOTS=<dir>"]
fn pictures_of_what_is_shared() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_SYNC_SHOTS").expect("FADES_SYNC_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).expect("folder");
    for state in ["nothing", "some", "choose", "conflict", "gone", "gone-card"] {
        for (wide, size) in [
            ("phone", egui::vec2(390.0, 844.0)),
            ("pad", egui::vec2(820.0, 900.0)),
            ("mac", egui::vec2(1200.0, 900.0)),
        ] {
            let (mut p, id) = if state.starts_with("gone") {
                most_gone(size, "share-pictures")
            } else {
                opened(size, "share-pictures")
            };
            p.textures = Some(crate::test_pictures::Textures::default());
            p.ctx.set_pixels_per_point(2.0);
            p.ctx.set_fonts(crate::theme::fonts());
            crate::theme::apply(&p.ctx);
            p.s.fades_sync = p.s.fades_sync.with_music(Music::NoAudio);
            p.connect(9);
            p.frames(2);
            match state {
                "conflict" => {
                    p.hears(&id, "tracks", "theirs");
                    p.click("Tracks (collection)");
                    p.key(egui::Key::Escape);
                }
                "gone-card" => p.key(egui::Key::Escape),
                "some" | "choose" => {
                    p.hears(&id, "Field notes", "theirs");
                    p.click("Tracks (collection)");
                    p.click("Road mix");
                    if state == "some" {
                        p.click("Done");
                    }
                }
                _ => {}
            }
            p.picture()
                .save(dir.join(format!("share-{state}-{wide}.png")))
                .expect("saved");
        }
    }
}
