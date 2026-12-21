//! Only a track deck and a DVS deck take a track: carried over an
//! Overbridge, sample or live input deck, a track shows the forbidden sign
//! and why, and a drop there or a controller's load does nothing. A deck
//! switched to one of those types lets go of the track it held: nothing of
//! it shows in the deck or its strip above the decks.

use eframe::egui;
use fades_control::Action;

use super::Harness;
use crate::browser::TrackDrag;
use crate::deck_informer::Key;
use crate::dn2::Runtime;
use crate::features::Feature;
use crate::status::DeckType;

/// A harness with a box plugged in (no real one) and deck B of `deck_type`.
fn with_deck_b(name: &str, deck_type: DeckType) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    h.app.settings.features = h
        .app
        .settings
        .features
        .with(Feature::SampleDecks, true)
        .with(Feature::Timecode, true);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, deck_type, &state);
    h.frame();
    h.frame();
    assert_eq!(h.app.deck_type(1), deck_type);
    h
}

/// Carries track `id` over deck `deck`'s card, near its top (over the
/// header, not a sample deck's cell), and lets it go there: the texts
/// painted while it hovered.
fn drop_track(h: &mut Harness, id: i64, deck: usize) -> Vec<String> {
    let card = h.app.decks[deck].card_rect().expect("the deck was drawn");
    let at = egui::pos2(card.center().x, card.top() + 6.0);
    super::cues::frame_with(h, vec![egui::Event::PointerMoved(at)]);
    egui::DragAndDrop::set_payload(&h.ctx, TrackDrag::single(id, "Carried".into()));
    let shapes = super::cues::frame_with(h, vec![egui::Event::PointerMoved(at)]);
    let texts = super::cues::texts(&shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    super::cues::frame_with(h, vec![super::tree_order::press(at, false)]);
    h.frame();
    texts
}

#[test]
fn a_track_dropped_on_an_overbridge_sample_or_live_deck_does_nothing_and_says_why() {
    for (deck_type, why) in [
        (DeckType::Overbridge, "An Overbridge deck plays its box"),
        (DeckType::Sample, "A sample deck plays its samples"),
        (DeckType::LiveInput, "A live input deck plays its input"),
    ] {
        let mut h = with_deck_b("drop-refused", deck_type);
        let id = h.tracks(&["Refused"])[0];
        h.frame();
        let texts = drop_track(&mut h, id, 1);
        assert!(
            texts.iter().any(|t| t == why),
            "{deck_type:?}: the forbidden sign says why: {texts:?}"
        );
        for _ in 0..5 {
            h.frame();
        }
        assert_eq!(h.app.decks[1].track_id(), None, "{deck_type:?}: no load");
        assert!(!h.app.engine_state().decks[1].loaded, "{deck_type:?}");
        assert!(
            !egui::DragAndDrop::has_any_payload(&h.ctx),
            "{deck_type:?}: the drag is over"
        );
    }
}

#[test]
fn a_track_dropped_on_a_track_or_dvs_deck_loads() {
    for deck_type in [DeckType::Track, DeckType::Timecode] {
        let mut h = with_deck_b("drop-taken", deck_type);
        let id = h.tracks(&["Taken"])[0];
        h.frame();
        let texts = drop_track(&mut h, id, 1);
        assert!(
            !texts.iter().any(|t| t.ends_with("plays its box")),
            "{deck_type:?}: {texts:?}"
        );
        h.until("deck B loads the track", |app| {
            app.decks[1].track_id() == Some(id)
        });
    }
}

#[test]
fn a_controller_s_load_onto_an_overbridge_deck_does_nothing_but_say_why() {
    let mut h = with_deck_b("load-overbridge", DeckType::Overbridge);
    h.tracks(&["A", "B"]);
    h.frame();
    h.app.browser.step_selection(1);
    h.press(Action::LoadNext { deck: 1 });
    for _ in 0..5 {
        h.frame();
    }
    assert_eq!(h.app.decks[1].track_id(), None);
    assert!(!h.app.engine_state().decks[1].loaded);
    assert_eq!(
        h.app.decks[1].notice_of(Key::DeckType),
        Some("An Overbridge deck plays its box")
    );
}

#[test]
fn a_deck_switched_from_a_track_to_overbridge_lets_go_of_the_track() {
    for deck_type in [DeckType::Overbridge, DeckType::LiveInput, DeckType::Sample] {
        let mut h = with_deck_b("switch-lets-go", DeckType::Track);
        let id = h.tracks(&["Held"])[0];
        h.app.load_from_library(1, id);
        h.until("deck B holds the track", |app| {
            app.decks[1].cues().is_some()
        });
        h.until_engine("the engine has it", |s| s.decks[1].loaded);
        let state = h.app.engine_state();
        h.app.set_deck_type(1, deck_type, &state);
        h.frame();
        h.until_engine("the engine let it go", |s| !s.decks[1].loaded);
        assert_eq!(h.app.decks[1].track_id(), None, "{deck_type:?}");
        assert!(
            h.app.decks[1].cues().is_none(),
            "{deck_type:?}: no cue or section of it is left to draw"
        );
    }
}
