//! The sample decks, the loop recorder and the drum machine switched off
//! (or not built in): no way into them is left in the window, and what
//! they share with the deck stays.

use eframe::egui::{self, DragAndDrop, PointerButton, Pos2};
use fades_engine::{Command, DeckCommand};

use super::Harness;
use super::cues::{card, click, frame_with, loaded, text_at, texts};
use crate::features::Feature;
use crate::sample_view::{DeckKind, LoopDrag};
use crate::status::DeckType;

fn switch(h: &mut Harness, feature: Feature, on: bool) {
    let features = h.app.settings.features.with(feature, on);
    h.app.settings.features = features;
    h.frame();
}

/// A track on deck A with a loop playing.
fn looping(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.big_view_in_decks();
    // No offer of the stem model over the deck.
    h.app.settings.realtime_stems = false;
    loaded(&mut h);
    start_loop(&mut h);
    h
}

fn start_loop(h: &mut Harness) {
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::AutoLoop { beats: 4.0 }));
    h.app.flush();
    h.until_engine("the loop is on", |s| s.decks[0].loop_active);
    h.frame();
}

/// The deck's loop button and its loop on the zoomed waveform.
fn handles(h: &mut Harness) -> [Pos2; 2] {
    let shapes = frame_with(h, Vec::new());
    let card = card(h);
    // The switch stands right after OUT.
    let out = text_at(&shapes, "OUT", card)[0];
    let button = text_at(&shapes, crate::theme::RESET, card)
        .into_iter()
        .filter(|r| r.left() > out.right() && (r.center().y - out.center().y).abs() < 4.0)
        .min_by(|a, b| a.left().total_cmp(&b.left()));
    let state = h.app.engine_state().decks[0];
    let wave = h.app.decks[0].wave_drawn.expect("the zoomed waveform");
    assert!(state.loop_active);
    let in_loop = wave.center() + egui::vec2(6.0, 0.0);
    [button.expect("the loop button").center(), in_loop]
}

fn offers_to_save(h: &mut Harness, at: Pos2) -> bool {
    click(h, at, PointerButton::Secondary);
    let shapes = frame_with(h, Vec::new());
    let offered = texts(&shapes).iter().any(|(t, _)| t == "Save as Loop");
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame_with(h, vec![escape]);
    frame_with(h, Vec::new());
    offered
}

fn drags_the_loop(h: &mut Harness, at: Pos2) -> bool {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let to = at + egui::vec2(0.0, 30.0);
    frame_with(h, vec![egui::Event::PointerMoved(at)]);
    frame_with(h, vec![button(at, true)]);
    frame_with(h, vec![egui::Event::PointerMoved(to)]);
    frame_with(h, vec![egui::Event::PointerMoved(to)]);
    let carried = DragAndDrop::has_payload_of_type::<LoopDrag>(&h.ctx);
    frame_with(h, vec![button(to, false)]);
    frame_with(h, Vec::new());
    carried
}

#[test]
fn a_decks_loop_is_saved_and_dragged_only_where_a_feature_on_takes_it() {
    for (recorder, samples) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut h = looping(&format!("off-loop-{recorder}-{samples}"));
        switch(&mut h, Feature::LoopRecorder, recorder);
        switch(&mut h, Feature::SampleDecks, samples);
        for (i, name) in ["button", "waveform"].into_iter().enumerate() {
            let what = format!("{name}: recorder {recorder}, sample decks {samples}");
            let at = handles(&mut h)[i];
            assert_eq!(offers_to_save(&mut h, at), recorder, "{what}");
            let at = handles(&mut h)[i];
            assert_eq!(drags_the_loop(&mut h, at), recorder || samples, "{what}");
        }
    }
}

#[test]
fn the_loop_button_still_switches_the_loop_with_both_features_off() {
    let mut h = looping("off-loop-button");
    switch(&mut h, Feature::LoopRecorder, false);
    switch(&mut h, Feature::SampleDecks, false);
    let [button, _] = handles(&mut h);
    click(&mut h, button, PointerButton::Primary);
    h.app.flush();
    h.until_engine("the loop is off", |s| !s.decks[0].loop_active);
    click(&mut h, button, PointerButton::Primary);
    h.app.flush();
    h.until_engine("the loop is on again", |s| s.decks[0].loop_active);
}

#[test]
fn loops_are_saved_only_with_the_loop_recorder_and_those_saved_stay() {
    let mut h = looping("off-loop-save");
    h.app.save_loop_from(LoopDrag::Deck(0));
    h.app.finish_loop_saves();
    let saved = h.app.browser.loop_tracks();
    assert_eq!(saved.len(), 1);
    switch(&mut h, Feature::LoopRecorder, false);
    h.app.save_loop_from(LoopDrag::Deck(0));
    h.app.save_loop_from(LoopDrag::Recorder);
    h.app.finish_loop_saves();
    assert_eq!(h.app.browser.loop_tracks(), saved, "none added, none lost");
}

#[test]
fn no_deck_becomes_a_sample_deck_while_they_are_off() {
    let mut h = Harness::new("off-sample-decks");
    let state = h.app.engine_state();
    h.app.set_deck_type(2, DeckType::Sample, &state);
    assert_eq!(h.app.deck_kind(2), DeckKind::SampleDeck);
    // As a settings file saved with the sample deck opens.
    h.app.settings.status = h.app.current_status(&state);
    h.app.set_deck_kind(2, DeckKind::Track);
    switch(&mut h, Feature::SampleDecks, false);
    h.app.restore_status();
    assert_eq!(h.app.deck_kind(2), DeckKind::Track);
    h.app.set_deck_type(2, DeckType::Sample, &state);
    assert_eq!(h.app.deck_kind(2), DeckKind::Track);
}

#[test]
fn a_cell_captures_from_the_loop_recorder_only_while_it_is_on() {
    const RECORDER: usize = 4;
    let mut h = Harness::new("off-capture-source");
    let state = h.app.engine_state();
    h.app.set_deck_type(2, DeckType::Sample, &state);
    let source = |h: &Harness| {
        let deck = h.app.decks[2].sample_deck.as_ref();
        deck.expect("a sample deck").capture_source
    };
    let rotated = |h: &mut Harness| -> Vec<usize> {
        (0..5)
            .map(|_| {
                h.app
                    .handle_sample_event(2, &crate::sample_view::SampleEvent::RotateCaptureSource);
                source(h)
            })
            .collect()
    };
    assert!(rotated(&mut h).contains(&RECORDER));
    h.app.decks[2].sample_deck.as_mut().unwrap().capture_source = RECORDER;
    switch(&mut h, Feature::LoopRecorder, false);
    h.app.validate_capture_sources();
    assert_ne!(source(&h), RECORDER, "the source chosen before is left");
    assert!(!rotated(&mut h).contains(&RECORDER));
}
