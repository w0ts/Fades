//! Live stems held in memory when memory runs short: they move to flash
//! and the deck keeps them (the engine plays the file from then on, the
//! memory goes); only stems that cannot go to flash are given back, by a
//! deck that does not play.

use std::path::PathBuf;
use std::sync::Arc;

use fades_engine::{Command, DeckCommand, GrowingStems, StemBlock};

use super::{Harness, click_wav};
use crate::stem_jobs::LiveRequest;
use crate::streaming::Setup;

/// Memory left that the move rule is handed (under the line).
const SHORT: Option<u64> = Some(300 << 20);

/// Deck A with a plain track whose live stems grow in memory, the first
/// blocks separated, playing in the engine (no separator runs: the test
/// is the worker).
pub(super) fn deck_with_live_stems(h: &mut Harness) -> Arc<GrowingStems> {
    h.app.settings.auto_analyze_on_load = false;
    h.app.settings.realtime_stems = false;
    let file = click_wav(&h.dir, "click", 120, 5);
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    h.frame();
    h.app.load_from_library(0, id);
    h.until("deck A has the plain track", |a| {
        a.decks[0].plain_audio().is_some() && !a.decks[0].is_busy()
    });
    let mix = Arc::clone(h.app.decks[0].plain_audio().unwrap());
    let request = LiveRequest {
        deck: 0,
        track: id,
        file,
        mix,
        targets: Vec::new(),
        trim: None,
        stream: None,
    };
    let growing = h
        .app
        .browser
        .stem_jobs()
        .start_live_unattended(request)
        .unwrap();
    for b in 0..2 {
        let len = 2 * growing.block_frames(b).len();
        let block = StemBlock::new(std::array::from_fn(|s| {
            vec![0.1 * (s + 1) as f32; len].into_boxed_slice()
        }));
        assert!(growing.publish(b, Arc::new(block)));
    }
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::Grow(Arc::clone(&growing))));
    assert!(h.app.decks[0].attach_growing(Arc::clone(&growing), &mut h.app.outbox));
    h.until_engine("deck A plays the growing stems", |s| s.decks[0].stems);
    growing
}

fn flash(h: &mut Harness, dir: PathBuf) {
    h.app.streaming = Some(Setup {
        dir,
        forced: false,
        live_stems: false,
        separator_to_load: false,
    });
}

#[test]
fn short_memory_moves_a_decks_live_stems_to_flash_and_the_deck_keeps_them() {
    let mut h = Harness::new("live-stems-move");
    let dir = h.dir.join("stream");
    flash(&mut h, dir.clone());
    let growing = deck_with_live_stems(&mut h);
    let in_memory = Arc::downgrade(&growing);
    drop(growing);
    let state = h.app.engine_state();
    h.app.relieve_memory(&state, SHORT);
    let jobs = h.app.browser.stem_jobs();
    assert!(jobs.live_moving(), "deck A's stems are on their way");
    jobs.move_live_now();
    h.until("deck A shows its stems from flash", |a| {
        a.decks[0].growing().is_some_and(|g| g.streams().is_some())
    });
    let jobs = h.app.browser.stem_jobs();
    assert!(!jobs.live_moving());
    let now = jobs.live_growing(0).expect("still separated for deck A");
    assert!(now.streams().is_some() && now.is_ready(0) && now.is_ready(1));
    assert!(
        h.app.decks[0]
            .growing()
            .is_some_and(|g| Arc::ptr_eq(g, &now)),
        "the deck and the separation fill the same file"
    );
    let raw = std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(raw, 1, "the stems' raw file");
    h.until("the stems in memory went", |_| {
        in_memory.upgrade().is_none()
    });
    assert!(h.app.engine_state().decks[0].stems, "deck A plays stems on");
    let state = h.app.engine_state();
    h.app.relieve_memory(&state, SHORT);
    assert!(
        !h.app.browser.stem_jobs().live_moving(),
        "stems on flash already: nothing more to move"
    );
}

#[test]
fn without_flash_a_quiet_deck_gives_its_stems_back_and_a_playing_one_keeps_them() {
    let mut h = Harness::new("live-stems-give-back");
    // A file where the folder for the raw files should be: none can be made.
    let blocked = h.dir.join("stream");
    std::fs::write(&blocked, b"not a folder").unwrap();
    flash(&mut h, blocked);
    let growing = deck_with_live_stems(&mut h);
    let mut playing = h.app.engine_state();
    playing.decks[0].playing = true;
    h.app.relieve_memory(&playing, SHORT);
    assert!(
        h.app.decks[0]
            .growing()
            .is_some_and(|g| Arc::ptr_eq(g, &growing)),
        "a playing deck keeps its stems in memory"
    );
    let state = h.app.engine_state();
    assert!(!state.decks[0].playing);
    h.app.relieve_memory(&state, SHORT);
    assert!(h.app.decks[0].growing().is_none(), "given back");
    assert!(h.app.browser.stem_jobs().live_growing(0).is_none());
    h.until_engine("deck A plays the plain track", |s| !s.decks[0].stems);
}
