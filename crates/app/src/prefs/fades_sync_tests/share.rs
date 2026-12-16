//! What is shared with an own device, in its open card: the music, what is
//! ticked under Some, the kinds of settings, and what the device shares with
//! this one (the rules are `sync_host::given`, tested there).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fades_library::{Library, NodeKind};
use fades_syncdata::scope_file::SummaryCollection;

use super::*;
use crate::features::Feature;
use crate::sync_host::LibrarySource;
use crate::sync_host::given::MusicKind;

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

fn ticked(p: &Page, text: &str) -> Option<bool> {
    p.node(text).and_then(|n| n.on)
}

#[test]
fn the_card_says_what_is_shared_with_the_device() {
    for size in [PHONE, PAD, FULL] {
        let (mut p, id) = opened(size, "share");
        assert!(p.node("SHARE WITH IPAD").is_some(), "{:?}", p.texts());
        assert!(p.node("Tracks (collection)").is_none(), "Nothing yet");
        p.click("Some");
        assert!(p.shows("Nothing is ticked yet."), "{:?}", p.texts());
        assert!(p.shows("2 414 tracks · ") || p.shows("2,414 tracks · "));
        p.click("Tracks (collection)");
        let i = p.s.collections.index_of_id("t").expect("there");
        assert!(p.s.collections.list()[i].shared_with(&id));
        p.click("Road mix");
        let shared = p.s.fades_sync.devices[0].shared.clone();
        assert_eq!(shared.music, Some(MusicKind::Some));
        assert_eq!(shared.playlists.len(), 1);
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
        p.click("Everything");
        assert!(p.node("Road mix").is_none(), "{:?}", p.texts());
        p.click("Some");
        assert_eq!(ticked(&p, "Road mix"), Some(true), "the ticks are kept");
    }
}

#[test]
fn a_collection_the_device_takes_in_part_says_how_much() {
    let (mut p, id) = opened(PHONE, "share-part");
    p.share("t2", "Warm-up", &id);
    p.takes((9, &id), "t2", 751);
    assert!(p.shows("751 taken there"), "{:?}", p.texts());
    p.takes((9, &id), "t2", 2_414);
    assert!(!p.shows("taken there"), "all of it: {:?}", p.texts());
}

#[test]
fn unticking_the_collection_stops_sharing_it() {
    let (mut p, id) = opened(PHONE, "share-off");
    p.share("o", "Warm-up", &id);
    assert_eq!(ticked(&p, "Warm-up (collection)"), Some(true));
    p.click("Warm-up (collection)");
    let i = p.s.collections.index_of_id("o").expect("still here");
    assert!(!p.s.collections.list()[i].shared_with(&id));
}

#[test]
fn the_kinds_of_settings_are_per_device() {
    let (mut p, _) = opened(PHONE, "share-kinds");
    let other = p.add_device(8);
    assert_eq!(ticked(&p, "Preferences"), Some(true), "as before");
    p.click("Preferences");
    assert_eq!(ticked(&p, "Preferences"), Some(false));
    let s = &p.s.fades_sync;
    let kinds = s.devices[0].shared.kinds.expect("chosen");
    assert!(!kinds.prefs && kinds.mappings && kinds.kits);
    let same = s.devices.iter().find(|d| d.id == other).expect("listed");
    assert_eq!(same.shared.kinds, None, "the other device keeps its own");
}

#[test]
fn the_kits_are_offered_only_with_the_drum_machine() {
    let (mut p, _) = opened(PHONE, "share-kits");
    assert_eq!(ticked(&p, "Kits"), Some(true));
    p.s.features = p.s.features.with(Feature::DrumMachine, false);
    p.frames(2);
    assert!(p.node("Kits").is_none(), "{:?}", p.texts());
    p.click("Preferences");
    let kinds = p.s.fades_sync.devices[0].shared.kinds.expect("chosen");
    assert!(kinds.kits, "the choice is kept");
}

#[test]
fn a_share_from_the_device_is_said_and_one_left_out_can_be_added() {
    let (mut p, id) = opened(PHONE, "share-theirs");
    let own = p.own().to_string();
    let theirs = Summary {
        collections: vec![SummaryCollection {
            id: "theirs".to_owned(),
            name: "Field notes".to_owned(),
            tracks: 12,
            bytes: 90_000_000,
            to: vec![own],
            ..SummaryCollection::default()
        }],
        ..Summary::default()
    };
    p.s.fades_sync.ignored = vec!["theirs".to_owned()];
    p.handle.borrow_mut().hear_catalog(&id, &theirs);
    p.frames(2);
    assert!(
        p.shows("iPad shares with this device: Field notes"),
        "{:?}",
        p.texts()
    );
    p.click("Add");
    assert!(p.s.collections.index_of_id("theirs").is_some());
    assert_eq!(p.s.fades_sync.ignored.len(), 0);
    assert!(p.node("Add").is_none(), "{:?}", p.texts());
}

/// The open card with each choice, on a phone, a tablet and a wide window.
#[test]
#[ignore = "writes pictures; set FADES_SYNC_SHOTS=<dir>"]
fn pictures_of_what_is_shared() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_SYNC_SHOTS").expect("FADES_SYNC_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).expect("folder");
    for state in ["nothing", "everything", "some", "choose"] {
        for (wide, size) in [
            ("phone", egui::vec2(390.0, 844.0)),
            ("pad", egui::vec2(820.0, 900.0)),
            ("mac", egui::vec2(1200.0, 900.0)),
        ] {
            let (mut p, id) = opened(size, "share-pictures");
            p.textures = Some(crate::test_pictures::Textures::default());
            p.ctx.set_pixels_per_point(2.0);
            p.ctx.set_fonts(crate::theme::fonts());
            crate::theme::apply(&p.ctx);
            p.s.fades_sync = p.s.fades_sync.with_music(Music::NoAudio);
            p.connect(9);
            p.frames(2);
            match state {
                "everything" => p.click("Everything"),
                "some" | "choose" => {
                    p.share("t2", "Warm-up", &id);
                    p.click("Choose…");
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
