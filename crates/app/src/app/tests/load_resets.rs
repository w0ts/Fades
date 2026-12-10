//! What a load sets back on its deck: the key shift (but from Next), the
//! stems' controls, and the channel's EQ while no controller is connected.

use fades_control::{Action, Trigger};
use fades_engine::{Command, DeckCommand};

use super::Harness;
use crate::controls::Controls;

/// A controller driver without a device, plugged in.
struct Plugged;

impl fades_control::controller::Controller for Plugged {
    fn name(&self) -> &'static str {
        "Test controller"
    }
    fn source(&self) -> &'static str {
        "test"
    }
    fn connected(&self) -> bool {
        true
    }
    fn default_mappings(&self) -> Vec<fades_control::Mapping> {
        Vec::new()
    }
}

/// A controller whose channel A is latched to stem knobs.
struct Latched;

impl fades_control::controller::Controller for Latched {
    fn name(&self) -> &'static str {
        "Latched test controller"
    }
    fn source(&self) -> &'static str {
        "test"
    }
    fn connected(&self) -> bool {
        true
    }
    fn default_mappings(&self) -> Vec<fades_control::Mapping> {
        Vec::new()
    }
    fn stem_knobs(&self, deck: usize) -> bool {
        deck == 0
    }
}

/// Deck A's channel EQ and stems moved away from neutral.
fn move_eq_and_stems(h: &mut Harness) {
    let mut out = Vec::new();
    for (band, value) in [(0, 0.1), (2, 0.9)] {
        let eq = Action::Eq { channel: 0, band };
        h.app.mixer.apply(eq, Trigger::Set(value), &mut out);
    }
    let kill = Action::EqKill {
        channel: 0,
        band: 1,
    };
    h.app.mixer.apply(kill, Trigger::Press, &mut out);
    let stems = &mut h.app.decks[0].stem_controls;
    stems[0].volume = 0.2;
    stems[1].mute = true;
    stems[2].filter = 0.8;
    stems[3].fx_send = 0.6;
    h.app.outbox.clear();
}

fn neutral_eq(h: &Harness) -> bool {
    let knobs = h.app.mixer.knobs();
    knobs.eq[0] == [0.5; 4] && knobs.kill[0] == [false; 4]
}

fn default_stems(h: &Harness) -> bool {
    h.app.decks[0].stem_controls == [fades_engine::StemControls::default(); fades_engine::STEMS]
}

#[test]
fn a_load_from_the_browser_takes_the_key_shift_back_to_none() {
    let mut h = Harness::new("load-key-reset");
    let ids = h.tracks(&["A", "B"]);
    h.app.load_from_library(0, ids[0]);
    h.until_engine("deck A has its track", |s| s.decks[0].loaded);
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::SetKeyAdjust(3.0)));
    h.app.flush();
    h.until_engine("the key is shifted", |s| {
        (s.decks[0].key_adjust - 3.0).abs() < 1e-6
    });
    h.app
        .handle_browser_actions(vec![crate::browser::BrowserAction::Load {
            deck: 0,
            track: ids[1],
        }]);
    h.app.flush();
    h.until_engine("the shift is gone", |s| s.decks[0].key_adjust.abs() < 1e-6);
    h.until("deck A loads B", |app| {
        app.decks[0].track_id() == Some(ids[1])
    });
}

#[test]
fn without_a_controller_a_load_sets_the_eq_and_the_stems_back() {
    let mut h = Harness::new("load-mixer-reset");
    let id = h.tracks(&["A"])[0];
    move_eq_and_stems(&mut h);
    assert!(!neutral_eq(&h) && !default_stems(&h));
    h.app.load_from_library(0, id);
    assert!(neutral_eq(&h), "{:?}", h.app.mixer.knobs());
    assert!(default_stems(&h));
    let eq_sent = h
        .app
        .outbox
        .iter()
        .filter(|c| {
            matches!(c, Command::Mixer(fades_engine::MixerCommand::Eq(0, _, v)) if (v - 0.5).abs() < 1e-6)
        })
        .count();
    assert_eq!(eq_sent, 4, "every band goes to the engine");
}

#[test]
fn with_a_controller_a_load_leaves_the_eq_and_sets_the_stems_back() {
    let mut h = Harness::new("load-mixer-controller");
    let id = h.tracks(&["A"])[0];
    let mut controls = Controls::detached();
    controls.plug(Box::new(Plugged));
    h.app.controls = Some(controls);
    move_eq_and_stems(&mut h);
    let before = h.app.mixer.knobs();
    h.app.load_from_library(0, id);
    assert_eq!(
        h.app.mixer.knobs(),
        before,
        "the controller's knobs own the EQ"
    );
    assert!(
        !h.app
            .outbox
            .iter()
            .any(|c| matches!(c, Command::Mixer(fades_engine::MixerCommand::Eq(..))))
    );
    assert!(default_stems(&h), "the stems go back with a controller too");
}

/// Deck A's filter turned away from its centre.
fn move_filter(h: &mut Harness) {
    let mut out = Vec::new();
    h.app
        .mixer
        .apply(Action::Filter { channel: 0 }, Trigger::Set(0.9), &mut out);
    h.app.outbox.clear();
}

fn filter_centred(h: &Harness) -> bool {
    (h.app.mixer.knobs().filter[0] - 0.5).abs() < 1e-6
}

#[test]
fn on_stem_knobs_a_load_sets_the_eq_and_the_filter_back_even_with_a_controller() {
    let mut h = Harness::new("load-stem-knobs-reset");
    let id = h.tracks(&["A"])[0];
    let mut controls = Controls::detached();
    controls.plug(Box::new(Plugged));
    h.app.controls = Some(controls);
    h.app.mixer.show_stem_levels(0, false);
    move_eq_and_stems(&mut h);
    move_filter(&mut h);
    assert!(!neutral_eq(&h) && !filter_centred(&h));
    h.app.load_from_library(0, id);
    assert!(neutral_eq(&h), "{:?}", h.app.mixer.knobs());
    assert!(filter_centred(&h));
    assert!(default_stems(&h));
}

#[test]
fn off_stem_knobs_a_load_leaves_the_filter_alone() {
    let mut h = Harness::new("load-no-stem-knobs-filter");
    let id = h.tracks(&["A"])[0];
    move_filter(&mut h);
    h.app.load_from_library(0, id);
    assert!(!filter_centred(&h), "the filter keeps its place");
    let mut h = Harness::new("load-stem-faders-filter");
    let id = h.tracks(&["A"])[0];
    h.app.mixer.show_stem_levels(0, true);
    move_filter(&mut h);
    h.app.load_from_library(0, id);
    assert!(!filter_centred(&h), "faders are not knob mode");
}

#[test]
fn a_channel_latched_to_stem_knobs_on_the_controller_resets_on_a_load() {
    let mut h = Harness::new("load-latched-reset");
    let id = h.tracks(&["A"])[0];
    let mut controls = Controls::detached();
    controls.plug(Box::new(Latched));
    h.app.controls = Some(controls);
    move_eq_and_stems(&mut h);
    move_filter(&mut h);
    h.app.load_from_library(0, id);
    assert!(neutral_eq(&h) && filter_centred(&h));
}

#[test]
fn an_unlatched_channel_keeps_its_eq_and_filter_with_a_controller() {
    let mut h = Harness::new("load-unlatched-keeps");
    let id = h.tracks(&["A"])[0];
    let mut controls = Controls::detached();
    controls.plug(Box::new(Plugged));
    h.app.controls = Some(controls);
    move_eq_and_stems(&mut h);
    move_filter(&mut h);
    h.app.load_from_library(0, id);
    assert!(!neutral_eq(&h) && !filter_centred(&h));
}
