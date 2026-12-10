//! The reason realtime stems did not start on a deck is said once per load.

use super::Harness;

/// The reason now, as the update loop sees it, and whether it was said.
fn said(h: &mut Harness) -> (Option<String>, bool) {
    let start = h.app.separation(0, h.app.decks[0].track_id(), true);
    let reason = h.app.live_stems_reason(0, start, false, false);
    let new = h.app.note_live_stems(0, reason.clone());
    (reason, new)
}

#[test]
fn the_reason_is_said_once_per_load_and_again_after_a_new_load() {
    let mut h = Harness::new("live stems note");
    let ids = h.tracks(&["one"]);
    h.app.load_from_library(0, ids[0]);
    h.until("loaded", |a| a.decks[0].plain_audio().is_some());
    let (reason, first) = said(&mut h);
    assert_eq!(
        reason.as_deref(),
        Some("cannot separate (no model, or not supported)")
    );
    assert!(first, "said on the first frame");
    for _ in 0..3 {
        assert!(!said(&mut h).1, "not again for the same load");
    }
    let before = h.app.decks[0].plain_audio().map(std::sync::Arc::as_ptr);
    h.app.load_from_library(0, ids[0]);
    h.until("loaded again", |a| {
        a.decks[0].plain_audio().map(std::sync::Arc::as_ptr) != before
    });
    h.until("the new load is noted", |a| {
        a.decks[0].plain_audio().is_some()
    });
    h.frame();
    assert!(
        !said(&mut h).1,
        "the update loop said the new load's reason already"
    );
}

#[test]
fn a_start_says_nothing() {
    let mut h = Harness::new("live stems note start");
    assert!(!h.app.note_live_stems(0, None));
}
