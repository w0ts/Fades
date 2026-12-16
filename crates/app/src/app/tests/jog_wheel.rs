//! The jog wheel through the app: it moves a stopped deck whatever the
//! audio device or the window does.

use eframe::egui;
use fades_control::{Action, Input, InputEvent, Interaction, Mapping, MappingSet, Trigger};
use fades_engine::{Command, DeckCommand, Engine};

use super::Harness;
use crate::controls::Controls;

const SOURCE: &str = "test-controller";
const WHEEL: &str = "Left.Jog.Turn";
const PLAY: &str = "Left.Play";

/// Deck A loaded and stopped at 5 s, its engine without a device.
fn at_five(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.engine = Ok(Engine::offline_resting(44_100));
    super::cues::loaded(&mut h);
    h.until("the whole track is on the deck", |app| {
        app.decks[0].audio().is_some()
    });
    h.ui_frame();
    h.app.close_audio();
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::Seek { seconds: 5.0 }));
    h.ui_frame();
    h
}

fn position(h: &mut Harness) -> f64 {
    h.app.engine_state().decks[0].position_s
}

#[test]
fn the_first_turn_counts_while_the_audio_device_is_let_go_of() {
    let mut h = at_five("jog-resting");
    let state = h.app.engine_state();
    h.app
        .execute(Action::JogTurn { deck: 0 }, Trigger::Delta(0.5), &state);
    h.app.flush();
    h.app.engine.as_mut().unwrap().serve_while_lost();
    let wanted = 5.0 + 0.5 * h.app.settings.jog_seconds_per_turn;
    let at = position(&mut h);
    assert!((at - wanted).abs() < 0.05, "{at}, not {wanted}");
}

fn row(input: &str, action: Action, interaction: Interaction) -> Mapping {
    Mapping::new(Input::Hid(input.into()), action, interaction)
}

fn hidden(minimized: bool) -> egui::RawInput {
    let mut input = egui::RawInput::default();
    let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    root.minimized = Some(minimized);
    root.occluded = Some(true);
    input
}

#[test]
fn a_controller_plays_the_decks_while_the_window_is_hidden() {
    for minimized in [true, false] {
        let mut h = at_five(&format!("jog-hidden-{minimized}"));
        h.app.controls = Some(Controls::detached_with(MappingSet {
            mappings: vec![
                row(WHEEL, Action::JogTurn { deck: 0 }, Interaction::Relative),
                row(PLAY, Action::PlayPause { deck: 0 }, Interaction::Trigger),
            ],
            ..MappingSet::default()
        }));
        h.ui_frame();
        let before = position(&mut h);
        let controls = h.app.controls.as_ref().unwrap();
        controls.route(
            SOURCE,
            InputEvent {
                input: Input::Hid(WHEEL.into()),
                value: 0.5,
                raw: 1,
                pressed: None,
            },
        );
        controls.route(
            SOURCE,
            InputEvent {
                input: Input::Hid(PLAY.into()),
                value: 1.0,
                raw: 1,
                pressed: Some(true),
            },
        );
        let app = &mut h.app;
        drop(h.ctx.run_logic(&hidden(minimized), |ctx| {
            app.handle_controls_while_hidden(ctx);
        }));
        h.app.engine.as_mut().unwrap().serve_while_lost();
        let deck = h.app.engine_state().decks[0];
        assert!(deck.playing, "minimized: {minimized}");
        assert!(deck.position_s > before + 0.1, "{}", deck.position_s);
    }
}

/// The beat jumps waiting to go to deck A.
fn jumps(h: &Harness) -> Vec<f64> {
    h.app
        .outbox
        .iter()
        .filter_map(|c| match c {
            Command::Deck(0, DeckCommand::BeatJump { beats, .. }) => Some(*beats),
            _ => None,
        })
        .collect()
}

#[test]
fn a_search_of_a_playing_deck_moves_it_by_whole_bars() {
    let mut h = Harness::new("jog-scan");
    super::cues::loaded(&mut h);
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    h.until_engine("playing", |s| s.decks[0].playing);
    let state = h.app.engine_state();
    h.app.outbox.clear();
    // 80 s a turn at 120 BPM: 160 beats.
    h.app
        .execute(Action::JogSearch { deck: 0 }, Trigger::Delta(0.06), &state);
    assert_eq!(jumps(&h), [8.0], "9.6 beats turned: two bars");
    assert_eq!(h.app.outbox.len(), 1, "no seek, no hold");
    // Turned again at once: the rest waits for its step, and a stop ends it.
    h.app
        .execute(Action::JogSearch { deck: 0 }, Trigger::Delta(0.06), &state);
    assert!(h.app.jog[0].scans());
    h.app.outbox.push(Command::Deck(0, DeckCommand::Pause));
    h.until_engine("stopped", |s| !s.decks[0].playing);
    h.frame();
    assert!(!h.app.jog[0].scans(), "nothing left for the next play");
}
