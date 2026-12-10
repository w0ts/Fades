//! Decks that play from flash (`streaming`): a load streams when the rule
//! says so (forced here), keeps no whole track, cuts samples and loops from
//! its file, and its file goes when the deck loads something else.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{Harness, click_wav};
use crate::streaming::Setup;

/// Every deck of `h` streams into a folder of the test's own.
fn forced(h: &mut Harness) -> PathBuf {
    let dir = h.dir.join("stream");
    h.app.streaming = Some(Setup {
        dir: dir.clone(),
        forced: true,
        live_stems: false,
        separator_to_load: false,
    });
    dir
}

/// The raw files in `dir`.
fn raw_files(dir: &Path) -> BTreeSet<PathBuf> {
    std::fs::read_dir(dir).map_or_else(
        |_| BTreeSet::new(),
        |entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "raw"))
                .collect()
        },
    )
}

#[test]
fn a_forced_deck_plays_from_flash_and_its_file_goes_with_the_next_load() {
    let mut h = Harness::new("stream-decks");
    h.app.settings.auto_analyze_on_load = false;
    h.app.settings.realtime_stems = false;
    let dir = forced(&mut h);
    let first = click_wav(&h.dir, "first", 120, 6);
    let second = click_wav(&h.dir, "second", 124, 4);
    let ids = h.app.browser.add_files(&[first.clone(), second]);
    h.frame();
    h.app.load_from_library(0, ids[0]);
    h.until_engine("deck A is loaded", |s| s.decks[0].loaded);
    h.until("deck A is free", |app| !app.decks[0].is_busy());

    let deck = &h.app.decks[0];
    assert!(deck.audio().is_none(), "no whole track in memory");
    assert!(deck.streamed_bytes().is_some_and(|b| b > 0));
    assert!(deck.has_audio());
    let track = fades_decode::decode_file(&first).unwrap();
    let (cut, name) = deck.audio_between(1.0, 2.5).expect("cut from the file");
    assert_eq!(cut, crate::sample_capture::cut(&track, 1.0, 2.5));
    assert_eq!(name, "first");
    let (tail, _) = deck.audio_between(5.5, 7.0).unwrap();
    assert_eq!(
        tail,
        crate::sample_capture::cut(&track, 5.5, 7.0),
        "silence past the end"
    );
    let state = h.app.engine_state().decks[0];
    assert!((state.duration_s - track.duration_s()).abs() < 1e-9);
    let before = raw_files(&dir);
    assert_eq!(before.len(), 1, "the mix's file");

    h.app.load_from_library(0, ids[1]);
    h.until("deck A has the second track", |app| {
        app.decks[0].track_id() == Some(ids[1]) && !app.decks[0].is_busy()
    });
    h.until("the first file went", |_| {
        raw_files(&dir).is_disjoint(&before)
    });
    assert_eq!(raw_files(&dir).len(), 1, "only the second track's");
}

#[test]
fn without_a_setup_no_deck_streams() {
    let mut h = Harness::new("stream-decks-none");
    h.app.settings.auto_analyze_on_load = false;
    assert!(h.app.streaming.is_none(), "the tests' app never streams");
    let file = click_wav(&h.dir, "plain", 120, 4);
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    h.frame();
    h.app.load_from_library(0, id);
    h.until("deck A is free", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    assert!(h.app.decks[0].audio().is_some());
    assert!(h.app.decks[0].streamed_bytes().is_none());
}
