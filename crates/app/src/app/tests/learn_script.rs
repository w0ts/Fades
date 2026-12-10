//! Mapping scripts through the whole app: a mapping with a script plays
//! its input through it (the examples of the scripting guide), its layer
//! and timers work on the controller's port, its MIDI goes out, a script
//! that breaks a limit is turned off, and the Script column of the
//! mapping panel types, checks and keeps a script. Mappings live in memory
//! only: nothing is written to disk.

use eframe::egui;
use fades_control::modifier::{Condition, MAX};
use fades_control::script::EXAMPLES;
use fades_control::{Action, Interaction, Mapping, Trigger};

use super::Harness;
use super::cues::{click, frame_with};
use super::learn_mode::{PORT, cc, controls, item, learning, note, pressed, send, target, turned};

fn example(name: &str) -> String {
    EXAMPLES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| (*s).to_owned())
        .expect("an example")
}

fn on_port(m: Mapping) -> Mapping {
    Mapping {
        port: Some(PORT.to_owned()),
        ..m
    }
}

fn with_script(m: Mapping, script: String) -> Mapping {
    Mapping { script, ..m }
}

/// The app with `mappings`, learn mode off again (the scripts play).
fn playing(name: &str, mappings: Vec<Mapping>) -> Harness {
    let mut h = learning(name, mappings);
    controls(&mut h).set_learning(false);
    h.frame();
    h
}

#[test]
fn the_invert_script_drives_the_fader_upside_down() {
    let volume = Action::Volume { channel: 0 };
    let knob = with_script(
        on_port(Mapping::new(cc(7), volume, Interaction::Direct)),
        example("Invert a knob"),
    );
    let mut h = playing("script-invert", vec![knob]);
    send(&mut h, turned(7, 127));
    assert!(h.app.mixer.status().fader[0] < 0.01, "turned up: down");
    send(&mut h, turned(7, 0));
    assert!(h.app.mixer.status().fader[0] > 0.99, "turned down: up");
}

#[test]
fn the_toggle_script_sends_one_action_then_the_other() {
    let button = with_script(
        on_port(Mapping::new(
            note(4),
            Action::PlayPause { deck: 0 },
            Interaction::Toggle,
        )),
        example("A button that toggles two actions"),
    );
    let mut h = playing("script-toggle", vec![button]);
    let c = controls(&mut h);
    let mut sent = Vec::new();
    for _ in 0..2 {
        sent.extend(c.map(PORT, &pressed(4, true)));
        assert_eq!(
            c.map(PORT, &pressed(4, false)),
            [],
            "nothing on the release"
        );
    }
    assert_eq!(
        sent,
        [
            (Action::PlayPause { deck: 0 }, Trigger::Press),
            (Action::PlayPause { deck: 1 }, Trigger::Press),
        ]
    );
}

#[test]
fn the_shift_script_opens_a_layer_that_a_timer_closes() {
    let shift = with_script(
        on_port(Mapping::new(
            note(1),
            Action::Modifier { index: 0 },
            Interaction::Hold,
        )),
        example("A shift-style layer with a timer"),
    );
    let mut layered = on_port(Mapping::new(
        note(5),
        Action::Cue { deck: 1 },
        Interaction::Trigger,
    ));
    layered.gate.conditions = vec![Condition {
        modifier: 0,
        value: MAX,
    }];
    let plain = on_port(Mapping::new(
        note(5),
        Action::Cue { deck: 0 },
        Interaction::Trigger,
    ));
    let mut layered_off = plain.clone();
    layered_off.gate.conditions = vec![Condition {
        modifier: 0,
        value: 0,
    }];
    let mut h = playing("script-shift", vec![shift, layered, layered_off]);
    let c = controls(&mut h);
    let cue = |c: &mut crate::controls::Controls| c.map(PORT, &pressed(5, true));
    assert_eq!(cue(c), [(Action::Cue { deck: 0 }, Trigger::Press)]);
    // A tap: the layer stays on.
    assert_eq!(c.map(PORT, &pressed(1, true)), []);
    assert_eq!(c.map(PORT, &pressed(1, false)), []);
    assert_eq!(cue(c), [(Action::Cue { deck: 1 }, Trigger::Press)]);
    // Two seconds on, the timer lets it go.
    c.skip_script_time(2_100);
    h.frame();
    let c = controls(&mut h);
    assert_eq!(cue(c), [(Action::Cue { deck: 0 }, Trigger::Press)]);
}

#[test]
fn a_script_sends_midi_to_its_port_and_one_that_hangs_is_turned_off() {
    let volume = Action::Volume { channel: 0 };
    let lights = with_script(
        on_port(Mapping::new(cc(7), volume, Interaction::Direct)),
        "midi_out(0xB0, 7, event.raw); set(event.value);".to_owned(),
    );
    let hangs = with_script(
        on_port(Mapping::new(
            cc(8),
            Action::Gain { channel: 0 },
            Interaction::Direct,
        )),
        "loop { }".to_owned(),
    );
    let mut h = playing("script-midi", vec![lights, hangs]);
    send(&mut h, turned(7, 99));
    let c = controls(&mut h);
    assert_eq!(c.script_midi_sent, [(PORT.to_owned(), vec![0xB0, 7, 99])]);
    assert_eq!(c.map(PORT, &turned(8, 10)), []);
    let at = c.mappings_of(Action::Gain { channel: 0 })[0];
    let e = c.script_error(at).expect("turned off").clone();
    assert!(e.message.contains("Too many operations"), "{e}");
    assert!(c.map(PORT, &turned(8, 20)).is_empty(), "stays off");
    assert!(
        crate::toast::showing(crate::toast::Kind::Warning, |t| t
            .contains("Script turned off")),
        "a message says so"
    );
    // The others play on.
    assert_eq!(c.map(PORT, &turned(7, 127)), [(volume, Trigger::Set(1.0))]);
}

#[test]
fn the_script_column_types_checks_and_keeps_a_script() {
    let volume = Action::Volume { channel: 0 };
    let knob = on_port(Mapping::new(cc(7), volume, Interaction::Direct));
    let mut h = learning("script-panel", vec![knob]);
    let at_volume = target(&h, volume).center();
    click(&mut h, at_volume, egui::PointerButton::Secondary);
    let shapes = frame_with(&mut h, Vec::new());
    item(&shapes, &h, "No script");
    let hint = item(&shapes, &h, "Rhai script, e.g. set(1.0 - event.value);").center();
    click(&mut h, hint, egui::PointerButton::Primary);
    let script = |h: &mut Harness| {
        let c = controls(h);
        let at = c.mappings_of(volume)[0];
        c.mapping(at).expect("mapped").script.clone()
    };
    let invert = "set(1.0 - event.value);";
    frame_with(&mut h, vec![egui::Event::Text(invert.to_owned())]);
    assert_eq!(script(&mut h), invert, "kept as it compiles");
    // A typo: shown under the box, the mapping keeps the last good one.
    frame_with(&mut h, vec![egui::Event::Text(" set(".to_owned())]);
    let shapes = frame_with(&mut h, Vec::new());
    assert_eq!(script(&mut h), invert);
    let error_shown = texts_starting(&shapes, "line 1: ");
    assert!(!error_shown.is_empty(), "the error line shows");
    assert!(
        error_shown.iter().all(|t| !t.contains("(line ")),
        "the position is not repeated: {error_shown:?}"
    );
    // The script plays the knob once learn mode is off.
    let at_none = item(&shapes, &h, "No script").center();
    controls(&mut h).set_learning(false);
    h.frame();
    send(&mut h, turned(7, 127));
    assert!(h.app.mixer.status().fader[0] < 0.01, "inverted");
    // No script: a plain mapping again.
    controls(&mut h).set_learning(true);
    h.frame();
    h.frame();
    let at_volume = target(&h, volume).center();
    click(&mut h, at_volume, egui::PointerButton::Secondary);
    frame_with(&mut h, Vec::new());
    click(&mut h, at_none, egui::PointerButton::Primary);
    assert_eq!(script(&mut h), "");
}

/// The texts painted that start with `start`.
fn texts_starting(shapes: &[egui::epaint::ClippedShape], start: &str) -> Vec<String> {
    super::cues::texts(shapes)
        .into_iter()
        .map(|(t, _)| t)
        .filter(|t| t.starts_with(start))
        .collect()
}
