//! The stem knobs through the app with a plain MIDI controller: its EQ and
//! filter knobs set the stems, with no row of its own for it.

use fades_control::{Action, Input, InputEvent, Interaction, Mapping, MappingSet, MidiKind};

use super::Harness;
use super::cues::loaded;
use crate::controls::Controls;
use crate::controls::direct::Routed;

const PORT: &str = "Some Mixer";
const CUE: u8 = 104;

fn midi(kind: MidiKind, number: u8) -> Input {
    Input::Midi {
        channel: 0,
        kind,
        number,
    }
}

/// The mid EQ of channel `channel` is CC `channel`; the note [`CUE`] is the
/// stem switch of channel A.
fn with_midi(name: &str, deck_count: usize) -> Harness {
    let mut h = Harness::new(name);
    let mid = |channel: usize| {
        let cc = midi(MidiKind::Cc, u8::try_from(channel).expect("channel"));
        Mapping::new(cc, Action::Eq { channel, band: 1 }, Interaction::Direct)
    };
    let switch = Mapping::new(
        midi(MidiKind::Note, CUE),
        Action::StemKnobs { channel: 0 },
        Interaction::Trigger,
    );
    let set = MappingSet {
        mappings: (0..4).map(mid).chain([switch]).collect(),
        ..MappingSet::default()
    };
    h.app.controls = Some(Controls::detached_with(set));
    h.app.settings.deck_count = deck_count;
    loaded(&mut h);
    h.app.decks[0].give_stems();
    h.frame();
    h.frame();
    h
}

fn knob(channel: u8, value: f32) -> InputEvent {
    InputEvent {
        input: midi(MidiKind::Cc, channel),
        value,
        raw: 0,
        pressed: None,
    }
}

fn press() -> InputEvent {
    InputEvent {
        input: midi(MidiKind::Note, CUE),
        value: 1.0,
        raw: 127,
        pressed: Some(true),
    }
}

/// `event` through the router and an interface frame.
fn go(h: &mut Harness, event: InputEvent) -> Routed {
    let routed = h
        .app
        .controls
        .as_ref()
        .expect("controls")
        .route(PORT, event);
    h.frame();
    routed
}

fn volume(h: &Harness) -> f32 {
    h.app.decks[0].stem_controls[2].volume
}

#[test]
fn with_two_decks_channel_c_fades_deck_a_s_stem_and_its_eq_stays() {
    let mut h = with_midi("stem-knobs-two-decks", 2);
    let eq = h.app.mixer.knobs().eq;
    go(&mut h, knob(2, 0.5));
    go(&mut h, knob(2, 0.0));
    assert!(volume(&h) < 1e-3, "{}", volume(&h));
    assert_eq!(h.app.mixer.knobs().eq, eq);
    // Channel A itself is still the EQ.
    go(&mut h, knob(0, 0.0));
    assert_ne!(h.app.mixer.knobs().eq, eq);
}

#[test]
fn the_switch_turns_the_eq_into_stems_and_back_without_a_jump() {
    let mut h = with_midi("stem-knobs-switch", 4);
    go(&mut h, knob(0, 0.2));
    assert!((volume(&h) - 1.0).abs() < 1e-6, "the EQ leaves the stems");
    go(&mut h, press());
    h.frame();
    assert!(h.app.mixer.stem_knobs(0), "the strip shows it");
    // The knob stands low while the stem is full: it waits for it.
    go(&mut h, knob(0, 0.25));
    assert!((volume(&h) - 1.0).abs() < 1e-6, "{}", volume(&h));
    go(&mut h, knob(0, 0.6));
    go(&mut h, knob(0, 0.0));
    assert!(volume(&h) < 1e-3, "{}", volume(&h));
    go(&mut h, press());
    h.frame();
    assert!(!h.app.mixer.stem_knobs(0));
}

#[test]
fn a_strip_switched_on_screen_takes_the_eq_off_the_direct_path() {
    let mut h = with_midi("stem-knobs-direct", 4);
    go(&mut h, knob(0, 0.5));
    let direct = go(&mut h, knob(0, 0.45));
    assert!(matches!(direct, Routed::Direct(_)), "{direct:?}");
    h.app.mixer.switch_stem_knobs(0);
    h.frame();
    h.frame();
    let held = go(&mut h, knob(0, 0.5));
    assert!(matches!(held, Routed::Ui(_)), "{held:?}");
}

#[test]
fn with_the_stems_feature_off_the_knobs_stay_the_eq() {
    let mut h = with_midi("stem-knobs-off", 4);
    h.app.mixer.switch_stem_knobs(0);
    h.app.settings.features = h
        .app
        .settings
        .features
        .with(crate::features::Feature::Stems, false);
    h.frame();
    h.frame();
    let eq = h.app.mixer.knobs().eq;
    go(&mut h, knob(0, 0.0));
    assert_ne!(h.app.mixer.knobs().eq, eq);
}

#[test]
fn with_two_decks_the_switch_of_channels_c_and_d_does_nothing() {
    let mut h = with_midi("stem-knobs-c", 2);
    let state = h.app.engine_state();
    let switch = Action::StemKnobs { channel: 2 };
    h.app.execute(switch, fades_control::Trigger::Press, &state);
    assert!(!h.app.mixer.stem_knobs(2));
}

#[test]
fn with_four_decks_channel_c_fades_deck_a_s_stem_while_a_and_b_are_on_screen() {
    let mut h = with_midi("stem-knobs-pair", 4);
    let eq = h.app.mixer.knobs().eq;
    h.app.settings.compact_hub = true;
    h.app.settings.hub_main = true;
    h.app.settings.main_four = false;
    h.app.settings.main_cd = false;
    h.frame();
    h.frame();
    go(&mut h, knob(2, 0.5));
    go(&mut h, knob(2, 0.0));
    assert!(volume(&h) < 1e-3, "{}", volume(&h));
    assert_eq!(h.app.mixer.knobs().eq, eq);
}

#[test]
fn the_pair_lends_its_knobs_only_while_c_and_d_are_neither_shown_nor_used() {
    let mut h = with_midi("stem-knobs-pair-rule", 4);
    h.app.settings.compact_hub = true;
    h.app.settings.hub_main = true;
    h.app.settings.main_four = false;
    h.app.settings.main_cd = false;
    let state = h.app.engine_state();
    assert!(h.app.pair_shown(&state));
    h.app.playing[0] = true;
    assert!(h.app.pair_shown(&state), "A may play");
    h.app.playing[3] = true;
    assert!(!h.app.pair_shown(&state), "D plays");
    h.app.playing[3] = false;
    h.app.decks[2].live = true;
    assert!(!h.app.pair_shown(&state), "C is a live input");
    h.app.decks[2].live = false;
    h.app.settings.main_cd = true;
    assert!(!h.app.pair_shown(&state), "C and D are on screen");
    h.app.settings.main_cd = false;
    h.app.settings.main_four = true;
    assert!(!h.app.pair_shown(&state), "all four are");
    h.app.settings.main_four = false;
    h.app.settings.hub_main = false;
    assert!(!h.app.pair_shown(&state), "the mixer is");
}
