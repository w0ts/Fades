//! A set recording's capture through the whole app: a controller's moves,
//! by the interface or the direct path, count as the User's gestures; the
//! app's own commands as the app's.

use fades_control::kontrol::s4mk2::{LAYOUT, NAME, offline};
use fades_control::{Input, InputEvent, MappingSet};
use fades_engine::journal::{Capture, Origin, SetEvent, Stamped};
use fades_engine::{Command, MixerCommand};

use super::Harness;
use crate::controls::Controls;
use crate::controls::direct::Routed;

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

fn fader_a(value: f32) -> InputEvent {
    InputEvent {
        input: Input::Hid(VOLUME_A.into()),
        value,
        raw: 0,
        pressed: None,
    }
}

fn route(h: &Harness, value: f32) -> Routed {
    h.app
        .controls
        .as_ref()
        .expect("controls")
        .route(LAYOUT.source, fader_a(value))
}

fn render(h: &mut Harness) {
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
}

fn origin_of(moves: &[Stamped], wanted: impl Fn(&SetEvent) -> bool) -> Vec<Origin> {
    moves
        .iter()
        .filter(|m| wanted(&m.event))
        .map(|m| m.origin)
        .collect()
}

#[test]
fn controller_moves_are_gestures_and_the_apps_own_commands_are_the_apps() {
    let mut h = with_mk2("set-capture-origins");
    let sender = h
        .app
        .engine
        .as_mut()
        .expect("engine")
        .controller()
        .command_sender();
    let mut capture = Capture::start(&sender).expect("capture starts");
    // The first move goes through the interface, the next straight on.
    assert!(matches!(route(&h, 0.2), Routed::Ui(_)));
    h.frame();
    assert!(matches!(route(&h, 0.6), Routed::Direct(_)));
    render(&mut h);
    // A command of the app's own logic.
    h.app
        .outbox
        .push(Command::Mixer(MixerCommand::Crossfader(0.25)));
    h.app.flush();
    render(&mut h);
    let mut moves = Vec::new();
    capture.drain(&mut moves);
    let faders = origin_of(&moves, |e| {
        matches!(e, SetEvent::Mixer(MixerCommand::Fader(0, _)))
    });
    assert_eq!(faders, [Origin::Gesture, Origin::Gesture], "{moves:?}");
    let crossfader = origin_of(
        &moves,
        |e| matches!(e, SetEvent::Mixer(MixerCommand::Crossfader(v)) if (v - 0.25).abs() < 1e-6),
    );
    assert_eq!(crossfader, [Origin::App]);
    assert!(moves.windows(2).all(|w| w[0].frame <= w[1].frame));
    assert_eq!(capture.dropped(), 0);
}
