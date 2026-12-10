//! A stem's row: a square in the stem's colour turns the stem on and off;
//! the filter and the send have no on / off buttons, they switch with
//! their knobs.

use eframe::egui::PointerButton;
use fades_control::{Action, StemPart};

use super::Harness;
use super::cues::click;
use super::learn_mode::{controls, learning, target};
use crate::deck_view::{BigView, DeckSize, StemPlace, WaveAbove};

/// Deck A with stems, the lanes above the decks with their controls there,
/// learn mode on (it names every control where it is drawn).
fn deck_with_lanes_above(name: &str) -> Harness {
    let mut h = learning(name, Vec::new());
    let ids = h.tracks(&["a"]);
    h.app.load_from_library(0, ids[0]);
    h.until("the deck loaded", |app| app.decks[0].track_id().is_some());
    let parts = h.app.decks[0]
        .parts()
        .with_big_view(BigView::StemLanes)
        .with_stem_place(StemPlace::OnBigView)
        .with_position(WaveAbove::Big);
    h.app.decks[0].set_layout(DeckSize::Full, parts);
    h.app.decks[0].give_stems();
    h.frame();
    h.frame();
    h
}

fn part(stem: usize, part: StemPart) -> Action {
    Action::Stem {
        deck: 0,
        stem,
        part,
    }
}

#[test]
fn the_colour_square_turns_its_stem_off_and_on() {
    let mut h = deck_with_lanes_above("stem-square-click");
    let square = target(&h, part(1, StemPart::Mute));
    assert!((square.width() - square.height()).abs() < 1e-3, "square");
    // Learn mode takes the clicks: out of it, the square is a button.
    controls(&mut h).set_learning(false);
    h.frame();
    h.frame();
    assert!(!h.app.decks[0].stem_controls[1].mute);
    click(&mut h, square.center(), PointerButton::Primary);
    h.frame();
    assert!(h.app.decks[0].stem_controls[1].mute, "clicked: off");
    assert!(
        !h.app.decks[0].stem_controls[0].mute,
        "the other stems play on"
    );
    click(&mut h, square.center(), PointerButton::Primary);
    h.frame();
    assert!(!h.app.decks[0].stem_controls[1].mute, "clicked again: on");
}

#[test]
fn the_row_has_no_on_buttons_for_the_filter_and_the_send() {
    let h = deck_with_lanes_above("stem-square-gone");
    for stem in 0..fades_engine::STEMS {
        for gone in [StemPart::FilterOn, StemPart::FxOn] {
            assert!(
                !h.app
                    .learn_view
                    .targets
                    .iter()
                    .any(|t| t.action == part(stem, gone)),
                "stem {stem}: {gone:?}"
            );
        }
        for kept in StemPart::ASSIGNABLE {
            let _ = target(&h, part(stem, kept));
        }
    }
}

#[test]
fn the_knobs_switch_the_filter_and_the_send_from_a_mapping() {
    let mut h = deck_with_lanes_above("stem-square-knobs");
    let state = h.app.engine_state();
    let set = |h: &mut Harness, p, v| {
        h.app
            .execute(part(2, p), fades_control::Trigger::Set(v), &state);
        h.app.flush();
        h.app.decks[0].stem_controls[2]
    };
    assert!(!set(&mut h, StemPart::Filter, 0.5).filter_active());
    assert!(set(&mut h, StemPart::Filter, 0.9).filter_active());
    assert!(!set(&mut h, StemPart::Filter, 0.5).filter_active());
    assert!(!set(&mut h, StemPart::FxAmount, 0.0).fx_active());
    assert!(set(&mut h, StemPart::FxAmount, 0.2).fx_active());
    // A mapping saved with the older on / off buttons does nothing.
    let before = h.app.decks[0].stem_controls[2];
    for old in [StemPart::FilterOn, StemPart::FxOn] {
        assert_eq!(set(&mut h, old, 1.0), before, "{old:?}");
        assert_eq!(set(&mut h, old, 0.0), before, "{old:?}");
    }
}
