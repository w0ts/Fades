//! The S4 MK2's pad modes and options through the app: its driver (with
//! no device behind it) in the app's controls, its presses carried out.

use eframe::egui::{self, Shape, epaint::ClippedShape};
use fades_control::kontrol::s4mk2::{LAYOUT, NAME, offline};
use fades_control::pad_modes::ControllerPads;
use fades_control::{Action, Input, InputEvent, MappingSet};

use super::Harness;
use super::cues::{card, click, frame_with, loaded, text_at};
use crate::controls::Controls;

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

/// Sends a press or a release of control `name` and carries out what it
/// does; returns the actions.
fn send(h: &mut Harness, name: &str, down: bool) -> Vec<Action> {
    let event = InputEvent {
        input: Input::Hid(name.into()),
        value: 1.0,
        raw: 0,
        pressed: Some(down),
    };
    let controls = h.app.controls.as_mut().expect("controls");
    let triggers = controls.map(LAYOUT.source, &event);
    let state = h.app.engine_state();
    for &(action, trigger) in &triggers {
        h.app.execute(action, trigger, &state);
    }
    h.app.flush();
    triggers.into_iter().map(|(a, _)| a).collect()
}

fn tap(h: &mut Harness, name: &str) -> Vec<Action> {
    let out = send(h, name, true);
    send(h, name, false);
    out
}

/// The dots in `colour` in `shape`, by where they sit across.
fn walk(shape: &Shape, colour: egui::Color32, xs: &mut Vec<f32>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, colour, xs)),
        Shape::Circle(c) if c.fill == colour && (c.radius - MARK_RADIUS).abs() < 0.01 => {
            xs.push(c.center.x);
        }
        _ => {}
    }
}

/// The radius of the controller's dot on a deck pad.
const MARK_RADIUS: f32 = 3.25;

/// One frame; where the dots in deck A's colour sit across (the
/// controller's marks on the deck's hot cue pads), and every shape.
fn marks(h: &mut Harness) -> (Vec<f32>, Vec<ClippedShape>) {
    let shapes = frame_with(h, Vec::new());
    let colour = crate::theme::get(&h.ctx).deck(0);
    let mut xs = Vec::new();
    for ClippedShape { shape, .. } in &shapes {
        walk(shape, colour, &mut xs);
    }
    (xs, shapes)
}

fn hotcues(upper: bool) -> ControllerPads {
    ControllerPads::Hotcues {
        upper,
        stems: false,
    }
}

/// Tap SHIFT, then hold it: the selector opens; pad `pad` picks.
fn pick_mode(h: &mut Harness, pad: usize) {
    pick_with(h, &format!("Left.Pads.{pad}"));
}

/// Tap SHIFT, then hold it: the selector opens; control `name` picks.
fn pick_with(h: &mut Harness, name: &str) {
    tap(h, "Left.Shift");
    send(h, "Left.Shift", true);
    std::thread::sleep(fades_control::kontrol::s4mk2::pad_mode::DOUBLE_TAP * 2);
    h.frame();
    assert_eq!(tap(h, name), [], "the pad picks");
    send(h, "Left.Shift", false);
    h.frame();
}

fn double_tap(h: &mut Harness) {
    tap(h, "Left.Shift");
    tap(h, "Left.Shift");
    h.frame();
}

#[test]
fn with_stems_the_deck_marks_the_four_hot_cues_the_mk2_s_colour_pads_reach() {
    let mut h = with_mk2("mk2-banks");
    loaded(&mut h);
    h.app.decks[0].give_stems();
    h.frame();
    h.frame();
    assert!(
        h.app.decks[0].pad_modes.is_none(),
        "no controller pad row for the MK2"
    );
    let stems = |upper| Some(ControllerPads::Hotcues { upper, stems: true });
    assert_eq!(h.app.decks[0].controller_pads, stems(false));
    let (low, shapes) = marks(&mut h);
    assert_eq!(low.len(), 4, "a dot on pads 1–4");
    assert_eq!(text_at(&shapes, "Stem 1", card(&h)).len(), 1);
    double_tap(&mut h);
    assert_eq!(h.app.decks[0].controller_pads, stems(true));
    assert_eq!(h.app.decks[1].controller_pads, Some(hotcues(false)));
    assert_eq!(marks(&mut h).0, low, "pads 1–4 now show hot cues 5–8");
    assert_eq!(
        tap(&mut h, "Left.Pads.2"),
        [Action::Hotcue { deck: 0, slot: 5 }]
    );
    double_tap(&mut h);
    assert_eq!(h.app.decks[0].controller_pads, stems(false));
}

/// Turns the mixer knob `name` to `value` through the driver and carries
/// out what it does.
fn turn(h: &mut Harness, name: &str, value: f32) -> Vec<Action> {
    let event = InputEvent {
        input: Input::Hid(name.into()),
        value,
        raw: 0,
        pressed: None,
    };
    let controls = h.app.controls.as_mut().expect("controls");
    let triggers = controls.map(LAYOUT.source, &event);
    let state = h.app.engine_state();
    for &(action, trigger) in &triggers {
        h.app.execute(action, trigger, &state);
    }
    h.app.flush();
    triggers.into_iter().map(|(a, _)| a).collect()
}

#[test]
fn a_strip_switched_to_stem_sets_the_stems_of_a_deck_that_has_them_and_else_keeps_the_eq() {
    let mut h = with_mk2("mk2-stem-switch");
    loaded(&mut h);
    h.frame();
    let eq = turn(&mut h, "Mixer.A.EQ.Mid", 0.4);
    assert!(matches!(eq[..], [Action::Eq { channel: 0, .. }]), "{eq:?}");
    h.app.mixer.show_stem_levels(0, false);
    h.frame();
    h.frame();
    let no_stems = turn(&mut h, "Mixer.A.EQ.Mid", 0.3);
    assert!(
        matches!(no_stems[..], [Action::Eq { channel: 0, .. }]),
        "STEM on, but no stems: the EQ {no_stems:?}"
    );
    h.app.decks[0].give_stems();
    h.frame();
    h.frame();
    turn(&mut h, "Mixer.A.EQ.Mid", 0.5);
    let out = turn(&mut h, "Mixer.A.EQ.Mid", 0.25);
    assert!(
        matches!(
            out[..],
            [
                Action::Stem {
                    deck: 0,
                    stem: 2,
                    ..
                },
                Action::Stem {
                    deck: 0,
                    stem: 2,
                    ..
                }
            ]
        ),
        "{out:?}"
    );
    // Half up, but for the detent of the knob's centre.
    let volume = h.app.decks[0].stem_controls[2].volume;
    assert!((volume - 0.5).abs() < 0.03, "{volume}");
    let filter = turn(&mut h, "Mixer.B.Mixer FX.Amount", 0.3);
    assert!(
        !filter.iter().any(|a| matches!(a, Action::Stem { .. })),
        "channel B is not switched: {filter:?}"
    );
}

#[test]
fn shift_and_cue_switch_the_strip_on_screen_there_and_back() {
    let mut h = with_mk2("mk2-shift-cue");
    loaded(&mut h);
    h.app.decks[0].give_stems();
    h.frame();
    for on in [true, false] {
        send(&mut h, "Left.Shift", true);
        assert_eq!(
            tap(&mut h, "Mixer.A.Cue"),
            [Action::StemKnobs { channel: 0 }]
        );
        send(&mut h, "Left.Shift", false);
        h.frame();
        h.frame();
        assert_eq!(h.app.mixer.stem_knobs(0), on);
        turn(&mut h, "Mixer.A.EQ.Mid", 0.5);
        let out = turn(&mut h, "Mixer.A.EQ.Mid", 0.4);
        let stems = out.iter().any(|a| matches!(a, Action::Stem { .. }));
        assert_eq!(stems, on, "{out:?}");
    }
}

#[test]
fn with_all_eight_pads_on_hot_cues_no_dots_and_a_double_tap_does_nothing() {
    let mut h = with_mk2("mk2-eight");
    assert_eq!(h.app.decks[0].controller_pads, Some(hotcues(false)));
    assert!(marks(&mut h).0.is_empty(), "a track without stems");
    double_tap(&mut h);
    assert_eq!(h.app.decks[0].controller_pads, Some(hotcues(false)));
    pick_mode(&mut h, 2);
    assert_eq!(h.app.decks[0].controller_pads, Some(hotcues(false)));
    assert!(marks(&mut h).0.is_empty(), "hot cues 1–8");
    double_tap(&mut h);
    assert_eq!(
        h.app.decks[0].controller_pads,
        Some(hotcues(false)),
        "no flip"
    );
    assert_eq!(
        tap(&mut h, "Left.Pads.2"),
        [Action::Hotcue { deck: 0, slot: 1 }]
    );
}

#[test]
fn in_loops_the_deck_pads_set_the_mk2_s_loops_and_a_double_tap_brings_the_cues_back() {
    let mut h = with_mk2("mk2-loops");
    loaded(&mut h);
    pick_mode(&mut h, 4);
    assert_eq!(h.app.decks[0].controller_pads, Some(ControllerPads::Loops));
    let (dots, shapes) = marks(&mut h);
    assert!(dots.is_empty(), "no hot cue reached");
    // The sizes no other part of the deck shows.
    for size in ["1/4", "1/2", "16", "32"] {
        assert_eq!(text_at(&shapes, size, card(&h)).len(), 1, "{size}");
    }
    assert_eq!(
        tap(&mut h, "Left.Remix.2"),
        [Action::FastLoopSize {
            deck: 0,
            beats: 0.5
        }],
        "the MK2's pad 6"
    );
    h.until_engine("a half-beat loop", |s| s.decks[0].loop_active);
    let pad = text_at(&shapes, "1/2", card(&h))[0];
    click(&mut h, pad.center(), egui::PointerButton::Primary);
    h.until_engine("the deck's pad 6 leaves it", |s| !s.decks[0].loop_active);
    assert!((h.app.decks[0].loop_beats() - 0.5).abs() < 1e-9);
    tap(&mut h, "Left.Shift");
    tap(&mut h, "Left.Shift");
    h.frame();
    assert_eq!(
        h.app.decks[0].controller_pads,
        Some(hotcues(false)),
        "a double tap: back to hot cues"
    );
    assert!(marks(&mut h).0.is_empty(), "no stems: no dots");
}

#[test]
fn in_beat_jump_the_deck_pads_show_the_jumps() {
    let mut h = with_mk2("mk2-jumps");
    pick_mode(&mut h, 3);
    assert_eq!(
        h.app.decks[0].controller_pads,
        Some(ControllerPads::BeatJump)
    );
    let (_, shapes) = marks(&mut h);
    for jump in ["◀ 1", "◀ 8", "1 ▶", "8 ▶"] {
        assert_eq!(text_at(&shapes, jump, card(&h)).len(), 1, "{jump}");
    }
    assert_eq!(
        tap(&mut h, "Left.Pads.2"),
        [Action::BeatJump {
            deck: 0,
            beats: -2.0
        }]
    );
}

#[test]
fn undo_held_and_cue_a_give_channel_a_s_knob_mixer_fx_one_unless_switched_off() {
    let mut h = with_mk2("mk2-fx-picker");
    send(&mut h, "Mixer.LoopRec.Delete", true);
    tap(&mut h, "Mixer.A.Cue");
    send(&mut h, "Mixer.LoopRec.Delete", false);
    assert_eq!(h.app.mixer.mixer_fx().map(|(fx, _)| fx), [1, 0, 0, 0]);

    h.app.settings.s4.fx_picker = false;
    h.frame();
    let undo = send(&mut h, "Mixer.LoopRec.Delete", true);
    assert!(
        undo.iter()
            .any(|a| matches!(a, Action::LoopRecorder { .. })),
        "{undo:?}"
    );
    assert_eq!(
        tap(&mut h, "Mixer.C.Cue"),
        [Action::MonitorCue { channel: 2 }]
    );
    send(&mut h, "Mixer.LoopRec.Delete", false);
    assert_eq!(h.app.mixer.mixer_fx().map(|(fx, _)| fx), [1, 0, 0, 0]);
}

#[test]
fn with_the_options_off_a_double_tap_and_wheel_touch_do_nothing() {
    let mut h = with_mk2("mk2-options-off");
    h.app.settings.s4.shift_flip = false;
    h.app.settings.s4.jog_touch = false;
    h.frame();
    tap(&mut h, "Left.Shift");
    tap(&mut h, "Left.Shift");
    h.frame();
    assert_eq!(h.app.decks[0].controller_pads, Some(hotcues(false)));
    assert_eq!(
        tap(&mut h, "Left.Pads.3"),
        [Action::Hotcue { deck: 0, slot: 2 }]
    );
    assert_eq!(send(&mut h, "Left.Jog.Touch", true), []);
}

#[test]
fn shift_and_move_move_a_loop_by_one_beat() {
    let mut h = with_mk2("mk2-shift-move");
    loaded(&mut h);
    h.press(Action::FastLoopSize {
        deck: 0,
        beats: 4.0,
    });
    h.until_engine("a 4-beat loop plays", |s| s.decks[0].loop_active);
    let state = h.app.engine_state();
    let (start, end) = (
        state.decks[0].loop_start_s.expect("start"),
        state.decks[0].loop_end_s.expect("end"),
    );
    send(&mut h, "Left.Shift", true);
    let turn = InputEvent {
        input: Input::Hid("Left.Move.Turn".into()),
        value: 1.0,
        raw: 0,
        pressed: None,
    };
    let controls = h.app.controls.as_mut().expect("controls");
    let triggers = controls.map(LAYOUT.source, &turn);
    assert_eq!(
        triggers.iter().map(|(a, _)| *a).collect::<Vec<_>>(),
        [Action::LoopMoveBeat { deck: 0 }]
    );
    let state = h.app.engine_state();
    for (action, trigger) in triggers {
        h.app.execute(action, trigger, &state);
    }
    h.app.flush();
    send(&mut h, "Left.Shift", false);
    // A beat at 120 BPM is half a second.
    h.until_engine("the loop moves a beat on", |s| {
        s.decks[0]
            .loop_start_s
            .is_some_and(|s| (s - start - 0.5).abs() < 1e-3)
    });
    let moved = h.app.engine_state().decks[0];
    let length = moved.loop_end_s.expect("end") - moved.loop_start_s.expect("start");
    assert!((length - (end - start)).abs() < 1e-3, "the same length");
}

#[test]
fn in_browser_mode_the_mk2_s_cue_buttons_load_the_selected_track_and_outside_it_they_cue() {
    let mut h = with_mk2("s4mk2-cue-loads");
    let ids = h.tracks(&["first", "second"]);
    h.app.browser.move_selection(1);
    let picked = h.app.browser.selected().expect("a selected track");
    assert!(ids.contains(&picked));
    assert!(!h.app.browsing());
    assert_eq!(send(&mut h, "Right.Cue", true), [Action::Cue { deck: 1 }]);
    send(&mut h, "Right.Cue", false);
    h.frame();
    assert!(h.app.decks[1].track_id().is_none(), "outside: it cues");
    tap(&mut h, "Mixer.Browse.Push");
    assert!(h.app.browsing(), "BROWSE push shows the maximized library");
    send(&mut h, "Right.Cue", true);
    send(&mut h, "Right.Cue", false);
    h.until("Right.Cue loaded it on deck 2", |app| {
        app.decks[1].track_id() == Some(picked)
    });
    send(&mut h, "Left.Cue", true);
    send(&mut h, "Left.Cue", false);
    h.until("Left.Cue loaded it on deck 1", |app| {
        app.decks[0].track_id() == Some(picked)
    });
}

#[test]
fn the_load_buttons_learn_where_the_app_refuses_a_load() {
    let mut h = Harness::new("s4mk2-load-refused");
    h.app.settings.load_only_stopped = true;
    assert!(!h.app.load_refused(0), "stopped");
    h.app.playing[0] = true;
    assert!(
        h.app.load_refused(0),
        "playing, loads only on stopped decks"
    );
    h.app.settings.load_only_stopped = false;
    assert!(!h.app.load_refused(0), "playing, loads over it allowed");
    h.app.playing[0] = false;
    h.app.decks[1].live = true;
    assert!(h.app.load_refused(1), "a live input deck");
}

#[test]
fn freeze_and_move_picked_on_the_mk2_show_on_the_deck_and_the_deck_s_pick_reaches_the_mk2() {
    use fades_control::pad_modes::PadMode;
    let mut h = with_mk2("mk2-freeze");
    loaded(&mut h);
    assert_eq!(
        h.app.decks[0].pad_mode.mode(),
        PadMode::HotcuesStems,
        "the controller's mode, taken when it comes"
    );
    pick_with(&mut h, "Left.Remix.1");
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::Freeze, "pad 5");
    h.until_engine("deck A freezes", |s| s.decks[0].freeze.is_some());
    assert_eq!(h.app.decks[0].controller_pads, Some(ControllerPads::Freeze));
    assert_eq!(
        send(&mut h, "Left.Pads.2", true),
        [Action::Slice { deck: 0, slot: 1 }]
    );
    h.until_engine("slice 2 held", |s| {
        s.decks[0].freeze.is_some_and(|f| f.held == 0b10)
    });
    send(&mut h, "Left.Pads.2", false);
    h.until_engine("let go", |s| s.decks[0].freeze.is_some_and(|f| f.held == 0));

    h.press(Action::PadMode {
        deck: 0,
        mode: PadMode::Loops.index(),
    });
    h.frame();
    h.until_engine("picked on the deck: freeze ends", |s| {
        s.decks[0].freeze.is_none()
    });
    assert_eq!(h.app.decks[0].controller_pads, Some(ControllerPads::Loops));
    assert_eq!(
        tap(&mut h, "Left.Pads.1"),
        [Action::FastLoopSize {
            deck: 0,
            beats: 1.0
        }],
        "the MK2 follows the deck"
    );

    pick_with(&mut h, "Left.Remix.2");
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::Move, "pad 6");
    assert_eq!(h.app.decks[0].controller_pads, Some(ControllerPads::Move));
    assert_eq!(
        tap(&mut h, "Left.Pads.1"),
        [Action::PadMove {
            deck: 0,
            beats: -0.25
        }]
    );
}

/// Every FX knob of the controller reported at `value`, as on its arrival.
fn report_fx_knobs(h: &mut Harness, value: f32) {
    for side in ["Left", "Right"] {
        for knob in 1..=4 {
            turn(h, &format!("{side}.FX.Knob {knob}"), value);
        }
    }
}

#[test]
fn a_controller_that_comes_back_does_not_bring_the_fx_page_up() {
    let mut h = with_mk2("mk2-arrival");
    h.app.settings.compact_hub = true;
    h.frame();
    report_fx_knobs(&mut h, 0.2);
    assert_eq!(h.app.hub_slide, None, "where the knobs stand");
    // It leaves, its knobs are turned meanwhile, and it comes back: first an
    // empty report, then the real one.
    let connected = |h: &mut Harness, names: &[&str]| {
        h.app.fx_page_guard.controllers(names.iter().copied());
    };
    connected(&mut h, &[]);
    connected(&mut h, &[NAME]);
    report_fx_knobs(&mut h, 0.0);
    report_fx_knobs(&mut h, 0.7);
    assert_eq!(h.app.hub_slide, None, "its arrival turns nothing");
}
