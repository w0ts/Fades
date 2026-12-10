//! The controllers' direct path through the app: a learned control goes
//! straight to the engine without an interface frame, in order, and only
//! when the interface's own mapping would send the same.

use fades_control::kontrol::s4mk2::{LAYOUT, NAME, offline};
use fades_control::modifier::{Condition, Gate};
use fades_control::{Action, Input, InputEvent, Interaction, Mapping, MappingSet, MidiKind};

use super::Harness;
use crate::controls::Controls;
use crate::controls::direct::{Held, Routed};

const VOLUME_A: &str = "Mixer.A.Volume";

fn with_mk2(name: &str) -> Harness {
    let mut h = Harness::new(name);
    let set = MappingSet {
        mappings: (LAYOUT.default_mappings)(),
        natives: Some(vec![NAME.to_owned()]),
        ..MappingSet::default()
    };
    let mut controls = Controls::detached_with(set);
    let (tx, _rx) = std::sync::mpsc::channel();
    controls.plug(offline(tx, Box::new(|| {})).expect("the driver starts"));
    h.app.controls = Some(controls);
    h.frame();
    h
}

fn analog(name: &str, value: f32) -> InputEvent {
    InputEvent {
        input: Input::Hid(name.into()),
        value,
        raw: 0,
        pressed: None,
    }
}

fn button(name: &str, down: bool) -> InputEvent {
    InputEvent {
        input: Input::Hid(name.into()),
        value: if down { 1.0 } else { 0.0 },
        raw: 0,
        pressed: Some(down),
    }
}

/// `event` from `source` through the router, as the controller's thread
/// hands it over.
fn route(h: &Harness, source: &str, event: InputEvent) -> Routed {
    h.app
        .controls
        .as_ref()
        .expect("controls")
        .route(source, event)
}

fn direct(routed: &Routed) -> bool {
    matches!(routed, Routed::Direct(_))
}

/// One audio callback, no interface frame; channel A's fader as the
/// engine has it.
fn engine_fader(h: &mut Harness, channel: usize) -> f32 {
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    h.app.engine_state().mixer.channels[channel].fader
}

/// The fader's first move goes through the interface, which learns the
/// route from it; the next ones go straight on.
fn learned(name: &str) -> Harness {
    let mut h = with_mk2(name);
    let first = route(&h, LAYOUT.source, analog(VOLUME_A, 0.2));
    assert_eq!(first, Routed::Ui(Held::Input), "nothing learned yet");
    h.frame();
    assert!((engine_fader(&mut h, 0) - 0.2).abs() < 1e-6);
    h
}

#[test]
fn a_fader_sweep_reaches_the_engine_without_a_frame() {
    let mut h = learned("direct-sweep");
    for step in 0..=40 {
        let v = step as f32 / 40.0;
        let routed = route(&h, LAYOUT.source, analog(VOLUME_A, v));
        assert!(direct(&routed), "{v}: {routed:?}");
        assert!(
            (engine_fader(&mut h, 0) - v).abs() < 1e-6,
            "the engine has {v} before any frame"
        );
    }
    // The interface catches up: same display, nothing sent twice, the
    // route kept.
    h.frame();
    assert!((engine_fader(&mut h, 0) - 1.0).abs() < 1e-6);
    let mixer = h.app.mixer.knobs();
    assert!((mixer.fader[0] - 1.0).abs() < 1e-6, "the screen follows");
    assert!(direct(&route(&h, LAYOUT.source, analog(VOLUME_A, 0.5))));
}

#[test]
fn the_interface_does_not_send_a_routed_value_again() {
    let mut h = learned("direct-no-resend");
    let older = analog(VOLUME_A, 0.3);
    let routed = route(&h, LAYOUT.source, older.clone());
    assert!(direct(&routed));
    assert!(direct(&route(&h, LAYOUT.source, analog(VOLUME_A, 0.7))));
    // The interface carries out the older event late: it must not send
    // 0.3 after 0.7.
    h.app.outbox.clear();
    let state = h.app.engine_state();
    h.app.carry_out(LAYOUT.source, &older, &routed, &state);
    assert!(h.app.outbox.is_empty(), "{:?}", h.app.outbox);
    assert!((engine_fader(&mut h, 0) - 0.7).abs() < 1e-6);
}

#[test]
fn a_value_waiting_on_the_interface_is_never_overtaken() {
    let mut h = learned("direct-order");
    // A button of the same controller: every route of it waits until
    // the interface has carried the button out.
    assert_eq!(
        route(&h, LAYOUT.source, button("Left.Shift", true)),
        Routed::Ui(Held::Source)
    );
    assert_eq!(
        route(&h, LAYOUT.source, analog(VOLUME_A, 0.9)),
        Routed::Ui(Held::Input),
        "held behind the button"
    );
    // Still held: the 0.9 has not reached the engine yet.
    assert_eq!(
        route(&h, LAYOUT.source, analog(VOLUME_A, 0.4)),
        Routed::Ui(Held::Input)
    );
    h.frame();
    assert!((engine_fader(&mut h, 0) - 0.4).abs() < 1e-6, "in order");
    // Shift held: the fader still maps alone (checked on the driver's
    // state), so its route comes back.
    assert!(direct(&route(&h, LAYOUT.source, analog(VOLUME_A, 0.6))));
    assert!((engine_fader(&mut h, 0) - 0.6).abs() < 1e-6);
}

#[test]
fn a_locked_mixer_takes_the_route_away() {
    let mut h = learned("direct-lock");
    let mut out = Vec::new();
    h.app.mixer.set_lock(
        crate::mixer_view::MixerLock {
            channel: true,
            ..Default::default()
        },
        &mut out,
    );
    h.app.outbox.extend(out);
    h.frame();
    let locked = engine_fader(&mut h, 0);
    assert!(!direct(&route(&h, LAYOUT.source, analog(VOLUME_A, 0.05))));
    h.frame();
    assert!(
        (engine_fader(&mut h, 0) - locked).abs() < 1e-6,
        "locked stays"
    );
}

#[test]
fn learn_mode_keeps_the_direct_path_off() {
    let mut h = learned("direct-learn");
    h.app
        .controls
        .as_mut()
        .expect("controls")
        .set_learning(true);
    h.frame();
    assert!(!direct(&route(&h, LAYOUT.source, analog(VOLUME_A, 0.8))));
}

const PORT: &str = "Some Port";

fn cc(number: u8) -> Input {
    Input::Midi {
        channel: 0,
        kind: MidiKind::Cc,
        number,
    }
}

fn midi(input: Input, raw: u8, pressed: Option<bool>) -> InputEvent {
    InputEvent {
        input,
        value: f32::from(raw) / 127.0,
        raw,
        pressed,
    }
}

fn with_midi(name: &str, mappings: Vec<Mapping>) -> Harness {
    let mut h = Harness::new(name);
    h.app.controls = Some(Controls::detached_with(MappingSet {
        mappings,
        ..MappingSet::default()
    }));
    h.frame();
    h
}

#[test]
fn scripted_and_layered_rows_stay_on_the_interface() {
    let plain = Mapping::new(cc(1), Action::Volume { channel: 0 }, Interaction::Direct);
    let scripted = Mapping {
        script: "out(\"Volume\", value)".into(),
        ..Mapping::new(cc(2), Action::Volume { channel: 1 }, Interaction::Direct)
    };
    let shifted = Mapping {
        gate: Gate {
            conditions: vec![Condition {
                modifier: 0,
                value: 1,
            }],
            ..Gate::default()
        },
        ..Mapping::new(cc(1), Action::Volume { channel: 2 }, Interaction::Direct)
    };
    let modifier = Mapping::new(
        Input::Midi {
            channel: 0,
            kind: MidiKind::Note,
            number: 10,
        },
        Action::Modifier { index: 0 },
        Interaction::Hold,
    );
    let lone = Mapping::new(cc(3), Action::Crossfader, Interaction::Direct);
    let mut h = with_midi(
        "direct-midi",
        vec![plain, scripted, shifted, modifier.clone(), lone],
    );
    for number in [1, 2, 3] {
        route(&h, PORT, midi(cc(number), 20, None));
    }
    h.frame();
    // CC 1 has a second row on a layer, CC 2 a script: neither is learned.
    assert!(!direct(&route(&h, PORT, midi(cc(1), 30, None))));
    assert!(!direct(&route(&h, PORT, midi(cc(2), 30, None))));
    let routed = route(&h, PORT, midi(cc(3), 100, None));
    assert!(direct(&routed), "a plain lone row goes direct: {routed:?}");
    // The modifier's note holds the port's routes back until carried out.
    assert_eq!(
        route(&h, PORT, midi(modifier.input, 127, Some(true))),
        Routed::Ui(Held::Source)
    );
    assert!(!direct(&route(&h, PORT, midi(cc(3), 90, None))));
    h.frame();
    assert!(direct(&route(&h, PORT, midi(cc(3), 80, None))));
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    let xf = h.app.engine_state().mixer.crossfader;
    let want = fades_control::centre_zone(80.0 / 127.0);
    assert!((xf - want).abs() < 1e-6, "{xf} vs {want}");
}
