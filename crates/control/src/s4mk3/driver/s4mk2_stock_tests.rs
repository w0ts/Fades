//! The S4 MK2 through the driver with its own mapping, and how that mapping
//! compares with a mapping file made for the controller.

use super::*;
use crate::LoadMode;
use crate::loop_recorder::LoopRecorderPart;
use crate::modifier::Condition;

fn press(name: &str, down: bool) -> InputEvent {
    InputEvent {
        input: Input::Hid(name.into()),
        value: 1.0,
        raw: 0,
        pressed: Some(down),
    }
}

fn turn(name: &str, steps: f32) -> InputEvent {
    InputEvent {
        input: Input::Hid(name.into()),
        value: steps,
        raw: 0,
        pressed: None,
    }
}

fn stock() -> (S4State, MappingSet) {
    let layout = &*crate::kontrol::s4mk2::LAYOUT;
    let set = MappingSet {
        mappings: (layout.default_mappings)(),
        ..MappingSet::default()
    };
    (S4State::for_layout(layout), set)
}

fn tap(st: &mut S4State, set: &MappingSet, name: &str) -> Vec<(Action, Trigger)> {
    let mut out = translate(st, set, &press(name, true));
    out.extend(translate(st, set, &press(name, false)));
    out
}

#[test]
fn channel_cue_is_the_headphone_cue_and_picks_mixer_effects_with_a_recorder_button() {
    let (mut st, set) = stock();
    for (channel, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let cue = format!("Mixer.{ch}.Cue");
        assert_eq!(
            tap(&mut st, &set, &cue),
            [(Action::MonitorCue { channel }, Trigger::Press)],
            "{ch}"
        );
    }
    translate(&mut st, &set, &press("Mixer.LoopRec.Record", true));
    assert_eq!(
        tap(&mut st, &set, "Mixer.B.Cue"),
        [(
            Action::ChannelFxSelect {
                channel: 1,
                slot: 2
            },
            Trigger::Press
        )],
        "REC + B: channel B's knob plays mixer FX 2"
    );
    translate(&mut st, &set, &press("Mixer.LoopRec.Record", false));
    assert_eq!(
        tap(&mut st, &set, "Mixer.B.Cue"),
        [(Action::MonitorCue { channel: 1 }, Trigger::Press)]
    );
    st.shift[0] = true;
    assert_eq!(
        tap(&mut st, &set, "Mixer.C.Cue"),
        [(Action::StemKnobs { channel: 2 }, Trigger::Press)],
        "SHIFT + CUE switches the stem knobs"
    );
}

#[test]
fn a_recorder_button_let_go_under_shift_leaves_the_cue_buttons_free() {
    let (mut st, set) = stock();
    translate(&mut st, &set, &press("Mixer.LoopRec.Size", true));
    st.shift[1] = true;
    translate(&mut st, &set, &press("Mixer.LoopRec.Size", false));
    st.shift[1] = false;
    assert_eq!(
        tap(&mut st, &set, "Mixer.A.Cue"),
        [(Action::MonitorCue { channel: 0 }, Trigger::Press)]
    );
}

#[test]
fn tempo_reset_resets_the_deck_of_its_side() {
    let (mut st, set) = stock();
    assert_eq!(
        tap(&mut st, &set, "Left.Tempo Reset"),
        [(Action::TempoReset { deck: 0 }, Trigger::Press)]
    );
    tap(&mut st, &set, "Right.Deck Select");
    assert_eq!(
        tap(&mut st, &set, "Right.Tempo Reset"),
        [(Action::TempoReset { deck: 3 }, Trigger::Press)]
    );
    st.shift[1] = true;
    assert_eq!(
        tap(&mut st, &set, "Right.Tempo Reset"),
        [(Action::TempoReset { deck: 3 }, Trigger::Press)],
        "with SHIFT too"
    );
}

#[test]
fn gain_push_resets_the_gain_and_with_shift_the_key_or_the_tempo() {
    let (mut st, set) = stock();
    for (channel, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let push = format!("Mixer.{ch}.Gain Push");
        assert_eq!(
            tap(&mut st, &set, &push),
            [(Action::Gain { channel }, Trigger::Reset)],
            "{ch}"
        );
        assert_eq!(
            translate(&mut st, &set, &turn(&format!("Mixer.{ch}.Gain"), -2.0)),
            [(Action::Gain { channel }, Trigger::Delta(-2.0))],
            "{ch}"
        );
    }
    st.shift[0] = true;
    assert_eq!(
        tap(&mut st, &set, "Mixer.A.Gain Push"),
        [(Action::KeyAdjust { deck: 0 }, Trigger::Reset)]
    );
    assert_eq!(
        tap(&mut st, &set, "Mixer.B.Gain Push"),
        [(Action::TempoReset { deck: 1 }, Trigger::Press)]
    );
    assert_eq!(
        translate(&mut st, &set, &turn("Mixer.C.Gain", 1.0)),
        [(Action::KeyAdjust { deck: 2 }, Trigger::Delta(1.0))]
    );
    assert_eq!(
        translate(&mut st, &set, &turn("Mixer.D.Gain", -1.0)),
        [(Action::TempoRelative { deck: 3 }, Trigger::Delta(-1.0))]
    );
}

#[test]
fn shift_functions_of_the_deck_controls() {
    let (mut st, set) = stock();
    assert_eq!(
        tap(&mut st, &set, "Left.Remix.2"),
        [
            (Action::Hotcue { deck: 0, slot: 5 }, Trigger::Press),
            (Action::Hotcue { deck: 0, slot: 5 }, Trigger::Release)
        ],
        "remix slot 2 without stems: hotcue 6"
    );
    st.shift[0] = true;
    assert_eq!(
        tap(&mut st, &set, "Left.Remix.2"),
        [(Action::DeleteHotcue { deck: 0, slot: 5 }, Trigger::Press)]
    );
    assert_eq!(
        tap(&mut st, &set, "Left.Loop.In"),
        [
            (Action::Reverse { deck: 0 }, Trigger::Press),
            (Action::Reverse { deck: 0 }, Trigger::Release)
        ]
    );
    assert_eq!(
        tap(&mut st, &set, "Left.Load"),
        [(
            Action::LoadSelectedAs {
                deck: 0,
                mode: LoadMode::Alternative
            },
            Trigger::Press
        )]
    );
    let knob = InputEvent {
        pressed: None,
        ..press("Left.FX.Knob 3", true)
    };
    assert_eq!(
        translate(&mut st, &set, &knob),
        [(Action::FxSelect { unit: 0, slot: 1 }, Trigger::Set(1.0))]
    );
    assert_eq!(
        tap(&mut st, &set, "Mixer.LoopRec.Record"),
        [(
            Action::LoopRecorder {
                part: LoopRecorderPart::Record
            },
            Trigger::Press
        )]
    );
    assert_eq!(
        tap(&mut st, &set, "Right.Sync"),
        [(Action::PhaseSync { deck: 1 }, Trigger::Press)],
        "the other side's SHIFT: beat phase"
    );
    assert_eq!(
        tap(&mut st, &set, "Left.Sync"),
        [(Action::Master { deck: 0 }, Trigger::Press)],
        "its own SHIFT: master"
    );
}

/// What a file's row waits for, as the driver holds it.
#[derive(Debug, Default)]
struct Setting {
    shift: [bool; 2],
    layer: [usize; 2],
    picker: Option<u8>,
}

/// Reads a file row's conditions: modifier 7 is SHIFT, 4 and 5 each side's
/// deck (+4 for C or D) and SHIFT (+1), 6 the held recorder button.
fn setting(conditions: &[Condition], side: usize) -> Setting {
    let mut s = Setting {
        layer: [0, 1],
        ..Setting::default()
    };
    for c in conditions {
        match (c.modifier, c.value) {
            (7, 1) => s.shift[side] = true,
            (4 | 5, v) => {
                let at = c.modifier - 4;
                s.shift[at] |= v & 1 != 0;
                s.layer[at] = at + if v & 4 != 0 { 2 } else { 0 };
            }
            (6, v) if v > 0 => s.picker = Some(v),
            _ => {}
        }
    }
    s
}

const RECORDER: [&str; 4] = [
    "Mixer.LoopRec.Size",
    "Mixer.LoopRec.Delete",
    "Mixer.LoopRec.Record",
    "Mixer.LoopRec.Play",
];

fn event_for(name: &str) -> InputEvent {
    let layout = &*crate::kontrol::s4mk2::LAYOUT;
    if layout.encoders.iter().any(|e| e.name == name) {
        turn(name, 1.0)
    } else if layout.analogs.iter().any(|a| a.name == name) {
        InputEvent {
            pressed: None,
            ..press(name, true)
        }
    } else {
        press(name, true)
    }
}

/// The stock function standing for a file's: a tempo move on an encoder
/// and its reset are the stock tempo nudge and reset.
fn stock_equivalent(m: &Mapping) -> Action {
    match (m.action, m.interaction) {
        (Action::Tempo { deck }, Interaction::Reset) => Action::TempoReset { deck },
        (Action::Tempo { deck }, Interaction::Relative) => Action::TempoRelative { deck },
        // A file picks for every channel; the stock picker for the channel whose
        // CUE button is pressed.
        (Action::MixerFxSelect { slot }, _) => {
            let channel = match &m.input {
                Input::Hid(name) => ["A", "B", "C", "D"]
                    .iter()
                    .position(|c| name == &format!("Mixer.{c}.Cue")),
                _ => None,
            };
            channel.map_or(m.action, |channel| Action::ChannelFxSelect {
                channel,
                slot,
            })
        }
        (action, _) => action,
    }
}

/// Rows the stock mapping leaves out on purpose: layer switches the driver
/// owns (SHIFT + a mixer CUE switches the stem knobs, so it does not switch
/// the mixer effect), and the placeholder rows that leave controls to
/// another program.
fn compared(m: &Mapping) -> bool {
    let Input::Hid(name) = &m.input else {
        return false;
    };
    let latch = name.starts_with("Mixer.")
        && name.ends_with(".Cue")
        && matches!(m.action, Action::MixerFxOn { .. });
    !latch
        && !name.starts_with("Mixer.Browse.")
        && !matches!(
            m.action,
            Action::Modifier { .. }
                | Action::SampleDeck {
                    part: crate::SamplePart::Page,
                    ..
                }
        )
}

/// Each compared file row whose action the stock driver does not give in
/// the same setting, as (control, file action).
fn missing_from_stock(file: &[Mapping]) -> Vec<(String, Action)> {
    let mut missing = Vec::new();
    for m in file.iter().filter(|m| compared(m)) {
        let Input::Hid(name) = &m.input else {
            continue;
        };
        let side = usize::from(name.starts_with("Right."));
        let s = setting(&m.gate.conditions, side);
        let (mut st, set) = stock();
        st.layer = s.layer;
        if let Some(button) = s.picker.and_then(|v| RECORDER.get(usize::from(v) - 1)) {
            translate(&mut st, &set, &press(button, true));
        }
        st.shift = s.shift;
        let want = stock_equivalent(m);
        let got = translate(&mut st, &set, &event_for(name));
        if !got.iter().any(|(a, _)| *a == want) {
            missing.push((name.clone(), want));
        }
    }
    missing
}

fn row(name: &str, action: Action, gate: &[(usize, u8)]) -> Mapping {
    let mut m = Mapping::new(Input::Hid(name.into()), action, Interaction::Trigger);
    m.gate.conditions = gate
        .iter()
        .map(|&(modifier, value)| Condition { modifier, value })
        .collect();
    m
}

/// A file in the shape of one made for this controller: each kind of row
/// it has, under the modifiers such a file uses.
fn layout_file() -> Vec<Mapping> {
    let mut tempo = row("Mixer.A.Gain", Action::Tempo { deck: 0 }, &[(5, 1)]);
    tempo.interaction = Interaction::Relative;
    let mut tempo_reset = row("Mixer.B.Gain Push", Action::Tempo { deck: 1 }, &[(4, 5)]);
    tempo_reset.interaction = Interaction::Reset;
    vec![
        row("Left.Shift", Action::Modifier { index: 7 }, &[]),
        row("Mixer.A.Gain Push", Action::Gain { channel: 0 }, &[(7, 0)]),
        row("Mixer.C.Gain", Action::KeyAdjust { deck: 2 }, &[(4, 5)]),
        row(
            "Mixer.D.Gain Push",
            Action::KeyAdjust { deck: 3 },
            &[(5, 1)],
        ),
        tempo,
        tempo_reset,
        row("Mixer.B.Cue", Action::MixerFxOn { channel: 1 }, &[(4, 1)]),
        row("Mixer.C.Cue", Action::MixerFxSelect { slot: 3 }, &[(6, 4)]),
        row(
            "Mixer.A.Cue",
            Action::SampleDeck {
                deck: 3,
                part: crate::SamplePart::Page,
            },
            &[(5, 1)],
        ),
        row(
            "Mixer.LoopRec.Size",
            Action::LoopRecorder {
                part: LoopRecorderPart::Size,
            },
            &[(7, 1)],
        ),
        row("Left.Loop.In", Action::Reverse { deck: 2 }, &[(4, 5)]),
        row(
            "Right.Remix.1",
            Action::Hotcue { deck: 3, slot: 4 },
            &[(5, 4)],
        ),
        row(
            "Right.Remix.4",
            Action::DeleteHotcue { deck: 1, slot: 7 },
            &[(5, 1)],
        ),
        row(
            "Left.Sync",
            Action::PhaseSync { deck: 2 },
            &[(5, 1), (4, 4)],
        ),
        row(
            "Right.FX.Knob 4",
            Action::FxSelect { unit: 1, slot: 2 },
            &[(7, 1)],
        ),
        row(
            "Left.Load",
            Action::LoadSelectedAs {
                deck: 0,
                mode: LoadMode::Alternative,
            },
            &[(4, 1)],
        ),
    ]
}

#[test]
fn the_stock_mapping_does_what_a_file_for_this_controller_does() {
    assert_eq!(missing_from_stock(&layout_file()), []);
}

/// The same against a real file: `FADES_TSI` names a copy of one.
#[test]
#[ignore = "needs FADES_TSI pointing to a copy of a mapping file for this controller"]
fn the_stock_mapping_does_what_a_real_file_does() {
    let path = fades_formats::env::var("FADES_TSI").expect("FADES_TSI not set");
    let tsi = fades_formats::tsi::Tsi::from_path(path).expect("readable file");
    let mut compared_rows = 0;
    for device in &tsi.devices {
        let file = crate::tsi_import::import_file(device).mappings;
        compared_rows += file.iter().filter(|m| compared(m)).count();
        let missing = missing_from_stock(&file);
        for (name, action) in &missing {
            eprintln!("  not in stock: {name} {}", action.label());
        }
        // The file runs both the recorder's delete and its undo on SHIFT +
        // that button; the stock mapping keeps the undo.
        let known = |(name, action): &(String, Action)| {
            name == "Mixer.LoopRec.Delete"
                && *action
                    == Action::LoopRecorder {
                        part: LoopRecorderPart::Delete,
                    }
        };
        assert!(missing.iter().all(known), "{missing:?}");
    }
    eprintln!("{compared_rows} rows compared");
    assert!(compared_rows > 0);
}

/// What `show` passes on to the state, for the stem knobs.
fn show_decks(st: &mut S4State, deck_count: u8, stems_on: [bool; 2], levels: [f32; 4]) {
    let mut f = Feedback {
        deck_count,
        ..Feedback::default()
    };
    for d in 0..2 {
        f.decks[d].stems = stems_on[d].then_some([StemFeedback::default(); 4]);
        f.stem_levels[d] = levels;
    }
    st.stems = f.decks.map(|d| d.stems);
    st.shown = f;
    st.show_stem_levels(&f);
}

fn knob(name: &str, position: f32) -> InputEvent {
    turn(name, position)
}

/// The stem level and FX send of a knob at `position`, with the detent the
/// EQ and filter knobs have at their centre.
fn level_and_send(position: f32) -> (f32, f32) {
    let v = crate::centre_zone(position);
    ((v * 2.0).min(1.0), ((v - 0.5) * 2.0).max(0.0))
}

#[test]
fn with_two_decks_channels_c_and_d_set_the_stems_of_a_and_b() {
    let (mut st, set) = stock();
    show_decks(&mut st, 2, [true, true], [1.0; 4]);
    let parts = |deck, stem, (volume, send)| {
        let set = |part, v| (Action::Stem { deck, stem, part }, Trigger::Set(v));
        [set(StemPart::Volume, volume), set(StemPart::FxAmount, send)]
    };
    // From the centre (where the knob takes the stem at normal), the table:
    // the level up to the centre, the FX send after it.
    assert_eq!(level_and_send(0.0), (0.0, 0.0));
    assert_eq!(level_and_send(0.51), (1.0, 0.0), "the detent");
    assert_eq!(level_and_send(1.0), (1.0, 1.0));
    let sweep = [0.5, 0.0, 0.25, 0.5, 0.51, 0.75, 1.0];
    for (channel, deck) in [("C", 0), ("D", 1)] {
        let name = format!("Mixer.{channel}.EQ.High");
        for position in sweep {
            assert_eq!(
                translate(&mut st, &set, &knob(&name, position)),
                parts(deck, 3, level_and_send(position)),
                "{name} at {position}: the top lane's level, then its FX send"
            );
        }
    }
    assert_eq!(
        translate(&mut st, &set, &knob("Mixer.D.Mixer FX.Amount", 1.0)),
        parts(1, 0, (1.0, 1.0)),
        "the bottom knob, the bottom lane"
    );
    let a = knob("Mixer.A.EQ.High", 0.3);
    let mixer = set.map(&a);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 0, .. }, _)]));
    assert_eq!(
        translate(&mut st, &set, &a),
        mixer,
        "A and B stay the mixer's"
    );
}

#[test]
fn a_stem_knob_waits_for_the_stem_s_level_and_a_deck_without_stems_keeps_the_eq() {
    let (mut st, set) = stock();
    show_decks(&mut st, 2, [true, false], [0.5; 4]);
    assert_eq!(translate(&mut st, &set, &knob("Mixer.C.EQ.Mid", 0.9)), []);
    assert_eq!(translate(&mut st, &set, &knob("Mixer.C.EQ.Mid", 0.6)), []);
    assert_eq!(
        translate(&mut st, &set, &knob("Mixer.C.EQ.Mid", 0.2)).len(),
        2
    );
    let d = knob("Mixer.D.EQ.Mid", 0.5);
    let mixer = set.map(&d);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 3, .. }, _)]));
    assert_eq!(translate(&mut st, &set, &d), mixer, "deck B has no stems");
}

#[test]
fn with_four_decks_channels_c_and_d_stay_the_mixer_s() {
    let (mut st, set) = stock();
    for count in [4, 0] {
        show_decks(&mut st, count, [true, true], [1.0; 4]);
        let c = knob("Mixer.C.EQ.High", 0.3);
        let mixer = set.map(&c);
        assert!(matches!(mixer[..], [(Action::Eq { channel: 2, .. }, _)]));
        assert_eq!(translate(&mut st, &set, &c), mixer, "{count} decks");
    }
}

/// Like `show_decks`, for all four decks.
fn show_four(st: &mut S4State, stems_on: [bool; 4], levels: [f32; 4]) {
    let mut f = Feedback {
        deck_count: 4,
        ..Feedback::default()
    };
    for d in 0..4 {
        f.decks[d].stems = stems_on[d].then_some([StemFeedback::default(); 4]);
        f.stem_levels[d] = levels;
    }
    st.stems = f.decks.map(|d| d.stems);
    st.shown = f;
    st.show_stem_levels(&f);
}

#[test]
fn with_shift_held_a_channel_s_knobs_set_the_stems_of_its_deck_and_not_the_eq() {
    for shift in [[true, false], [false, true]] {
        let (mut st, set) = stock();
        show_four(&mut st, [true; 4], [1.0; 4]);
        st.shift = shift;
        let b = |position| knob("Mixer.B.EQ.Mid", position);
        let set_part = |part, v| {
            (
                Action::Stem {
                    deck: 1,
                    stem: 2,
                    part,
                },
                Trigger::Set(v),
            )
        };
        translate(&mut st, &set, &b(0.5));
        assert_eq!(
            translate(&mut st, &set, &b(0.25)),
            [
                set_part(StemPart::Volume, level_and_send(0.25).0),
                set_part(StemPart::FxAmount, 0.0)
            ],
            "{shift:?}: the level, then the FX send"
        );
        assert_eq!(
            translate(&mut st, &set, &b(0.75)),
            [
                set_part(StemPart::Volume, 1.0),
                set_part(StemPart::FxAmount, level_and_send(0.75).1)
            ]
        );
        let d = translate(&mut st, &set, &knob("Mixer.D.Mixer FX.Amount", 1.0));
        assert!(
            matches!(
                d[0].0,
                Action::Stem {
                    deck: 3,
                    stem: 0,
                    ..
                }
            ),
            "{d:?}"
        );
    }
}

#[test]
fn without_shift_four_decks_keep_the_eq_and_a_deck_without_stems_keeps_the_eq_for_shifted_knobs() {
    let (mut st, set) = stock();
    show_four(&mut st, [true, false, true, true], [1.0; 4]);
    let b = knob("Mixer.B.EQ.Mid", 0.3);
    let mixer = set.map(&b);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 1, .. }, _)]));
    assert_eq!(translate(&mut st, &set, &b), mixer, "no shift: the EQ");
    st.shift = [false, true];
    assert_eq!(
        translate(&mut st, &set, &b),
        mixer,
        "no stems: the normal EQ"
    );
}

#[test]
fn with_two_decks_a_shifted_channel_b_sets_deck_b_and_c_still_sets_deck_a() {
    let (mut st, set) = stock();
    show_decks(&mut st, 2, [true, true], [1.0; 4]);
    st.shift = [true, false];
    let b = translate(&mut st, &set, &knob("Mixer.B.EQ.Mid", 0.5));
    assert!(
        matches!(
            b[0].0,
            Action::Stem {
                deck: 1,
                stem: 2,
                ..
            }
        ),
        "{b:?}"
    );
    let c = translate(&mut st, &set, &knob("Mixer.C.EQ.Mid", 0.5));
    assert!(
        matches!(
            c[0].0,
            Action::Stem {
                deck: 0,
                stem: 2,
                ..
            }
        ),
        "{c:?}"
    );
}

#[test]
fn a_deck_in_stems_pad_mode_gets_its_channel_s_knobs_as_stem_knobs() {
    let (mut st, set) = stock();
    show_four(&mut st, [true; 4], [1.0; 4]);
    st.pads[1] = PadsMode::Stems;
    show_four(&mut st, [true; 4], [1.0; 4]);
    let b = |position| knob("Mixer.B.EQ.Mid", position);
    translate(&mut st, &set, &b(0.5));
    let out = translate(&mut st, &set, &b(0.25));
    let part = |part, v| {
        (
            Action::Stem {
                deck: 1,
                stem: 2,
                part,
            },
            Trigger::Set(v),
        )
    };
    assert_eq!(
        out,
        [
            part(StemPart::Volume, level_and_send(0.25).0),
            part(StemPart::FxAmount, 0.0)
        ]
    );
    // Deck A is in Hotcues mode: its channel stays the mixer's.
    let a = knob("Mixer.A.EQ.Mid", 0.3);
    let mixer = set.map(&a);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 0, .. }, _)]));
    assert_eq!(translate(&mut st, &set, &a), mixer);
    // Shift as well: the same single stem action.
    st.shift = [true, false];
    let both = translate(&mut st, &set, &b(0.2));
    assert_eq!(both.len(), 2, "{both:?}");
    // Leaving Stems mode puts the knob back on the EQ.
    st.shift = [false; 2];
    st.pads[1] = PadsMode::Hotcues;
    show_four(&mut st, [true; 4], [1.0; 4]);
    let eq = knob("Mixer.B.EQ.Mid", 0.3);
    let mixer = set.map(&eq);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 1, .. }, _)]));
    assert_eq!(translate(&mut st, &set, &eq), mixer);
}

#[test]
fn stems_pad_mode_on_a_deck_without_stems_keeps_the_eq() {
    let (mut st, set) = stock();
    st.pads[1] = PadsMode::Stems;
    show_four(&mut st, [true, false, true, true], [1.0; 4]);
    let eq = knob("Mixer.B.EQ.Mid", 0.3);
    let mixer = set.map(&eq);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 1, .. }, _)]));
    assert_eq!(translate(&mut st, &set, &eq), mixer);
}

/// Like `show_four`, with the on-screen STEM switch of the channels given.
fn show_switch(st: &mut S4State, stems_on: [bool; 4], switch: [bool; 4]) {
    let mut f = Feedback {
        deck_count: 4,
        stem_switch: switch,
        ..Feedback::default()
    };
    for d in 0..4 {
        f.decks[d].stems = stems_on[d].then_some([StemFeedback::default(); 4]);
        f.stem_levels[d] = [1.0; 4];
    }
    st.stems = f.decks.map(|d| d.stems);
    st.shown = f;
    st.show_stem_levels(&f);
}

#[test]
fn a_strip_switched_to_stem_on_screen_gets_its_knobs_as_stem_knobs() {
    let (mut st, set) = stock();
    show_switch(&mut st, [true; 4], [false, true, false, false]);
    let b = |name: &str, position| knob(name, position);
    translate(&mut st, &set, &b("Mixer.B.Mixer FX.Amount", 0.5));
    let out = translate(&mut st, &set, &b("Mixer.B.Mixer FX.Amount", 0.45));
    assert!(
        matches!(
            out[0].0,
            Action::Stem {
                deck: 1,
                stem: 0,
                ..
            }
        ),
        "the filter knob sets a stem: {out:?}"
    );
    let eq = knob("Mixer.A.EQ.Mid", 0.3);
    let mixer = set.map(&eq);
    assert_eq!(
        translate(&mut st, &set, &eq),
        mixer,
        "other strips keep the EQ"
    );
    // A deck without stems keeps its EQ and filter even when switched.
    show_switch(
        &mut st,
        [true, false, true, true],
        [false, true, false, false],
    );
    let eq = knob("Mixer.B.EQ.Mid", 0.3);
    let mixer = set.map(&eq);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 1, .. }, _)]));
    assert_eq!(translate(&mut st, &set, &eq), mixer);
    // Switched back: the EQ again.
    show_switch(&mut st, [true; 4], [false; 4]);
    assert_eq!(translate(&mut st, &set, &eq), mixer);
}

#[test]
fn shift_and_a_channel_s_cue_switch_that_deck_s_knobs_to_its_stems() {
    let (mut st, set) = stock();
    show_four(&mut st, [true; 4], [1.0; 4]);
    let eq = |ch: &str, position| knob(&format!("Mixer.{ch}.EQ.Mid"), position);
    let is_stem = |out: &[(Action, Trigger)], deck| matches!(out.first(), Some((Action::Stem { deck: d, stem: 2, .. }, _)) if *d == deck);
    // Without SHIFT the CUE is the headphone cue and the knobs the mixer's.
    assert_eq!(
        tap(&mut st, &set, "Mixer.B.Cue"),
        [(Action::MonitorCue { channel: 1 }, Trigger::Press)]
    );
    // SHIFT + CUE switches the strip to STEM, and its release is swallowed
    // after SHIFT is let go.
    let switch = [(Action::StemKnobs { channel: 1 }, Trigger::Press)];
    translate(&mut st, &set, &press("Left.Shift", true));
    assert_eq!(
        translate(&mut st, &set, &press("Mixer.B.Cue", true)),
        switch
    );
    translate(&mut st, &set, &press("Left.Shift", false));
    assert_eq!(translate(&mut st, &set, &press("Mixer.B.Cue", false)), []);
    let b = [false, true, false, false];
    show_switch(&mut st, [true; 4], b);
    translate(&mut st, &set, &eq("B", 0.5));
    let o = translate(&mut st, &set, &eq("B", 0.25));
    assert!(is_stem(&o, 1), "{o:?} {:?}", st.shift);
    // Other decks keep the mixer's EQ.
    let a = eq("A", 0.3);
    let mixer = set.map(&a);
    assert_eq!(translate(&mut st, &set, &a), mixer);
    // With SHIFT held as well it is the same single stem action.
    st.shift = [true, false];
    assert_eq!(translate(&mut st, &set, &eq("B", 0.2)).len(), 2);
    st.shift = [false; 2];
    // Stems pad mode on top changes nothing; with the strip switched back
    // the knob stays on the stems while the pads show them.
    st.pads[1] = PadsMode::Stems;
    show_switch(&mut st, [true; 4], b);
    translate(&mut st, &set, &eq("B", 0.5));
    assert!(is_stem(&translate(&mut st, &set, &eq("B", 0.15)), 1));
    translate(&mut st, &set, &press("Right.Shift", true));
    assert_eq!(tap(&mut st, &set, "Mixer.B.Cue"), switch);
    translate(&mut st, &set, &press("Right.Shift", false));
    show_four(&mut st, [true; 4], [1.0; 4]);
    translate(&mut st, &set, &eq("B", 0.5));
    assert!(
        is_stem(&translate(&mut st, &set, &eq("B", 0.1)), 1),
        "pads still Stems"
    );
    st.pads[1] = PadsMode::Hotcues;
    show_four(&mut st, [true; 4], [1.0; 4]);
    let b = eq("B", 0.3);
    let mixer = set.map(&b);
    assert!(matches!(mixer[..], [(Action::Eq { channel: 1, .. }, _)]));
    assert_eq!(
        translate(&mut st, &set, &b),
        mixer,
        "switched back, pads off"
    );
}

/// Shows the library up (or not) the way the app's feedback does.
fn show_library(st: &mut S4State, up: bool) {
    let mut f = Feedback {
        deck_count: 4,
        ..Feedback::default()
    };
    f.browser.maximized = up;
    st.shown = f;
}

#[test]
fn with_the_library_up_a_channel_s_cue_loads_that_deck_and_is_no_headphone_cue() {
    let (mut st, set) = stock();
    show_library(&mut st, true);
    for (deck, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let cue = format!("Mixer.{ch}.Cue");
        assert_eq!(
            translate(&mut st, &set, &press(&cue, true)),
            [(Action::LoadSelected { deck }, Trigger::Press)],
            "{ch}"
        );
        assert_eq!(translate(&mut st, &set, &press(&cue, false)), [], "{ch}");
    }
    show_library(&mut st, false);
    assert_eq!(
        tap(&mut st, &set, "Mixer.B.Cue"),
        [(Action::MonitorCue { channel: 1 }, Trigger::Press)],
        "outside the library it is the headphone cue"
    );
}

#[test]
fn a_cue_pressed_before_the_library_came_up_keeps_its_release() {
    let (mut st, set) = stock();
    show_library(&mut st, false);
    translate(&mut st, &set, &press("Mixer.A.Cue", true));
    show_library(&mut st, true);
    assert_eq!(
        translate(&mut st, &set, &press("Mixer.A.Cue", false)),
        set.map(&press("Mixer.A.Cue", false)),
        "the headphone cue's own release"
    );
}

#[test]
fn shift_and_the_recorder_buttons_keep_the_channel_cue_s_meaning_in_the_library() {
    let (mut st, set) = stock();
    show_library(&mut st, true);
    translate(&mut st, &set, &press("Left.Shift", true));
    assert_eq!(
        translate(&mut st, &set, &press("Mixer.B.Cue", true)),
        [(Action::StemKnobs { channel: 1 }, Trigger::Press)],
        "SHIFT + CUE still switches the stem knobs"
    );
    translate(&mut st, &set, &press("Left.Shift", false));
    assert_eq!(translate(&mut st, &set, &press("Mixer.B.Cue", false)), []);
    translate(&mut st, &set, &press("Mixer.LoopRec.Record", true));
    assert_eq!(
        tap(&mut st, &set, "Mixer.B.Cue"),
        [(
            Action::ChannelFxSelect {
                channel: 1,
                slot: 2
            },
            Trigger::Press
        )],
        "REC + B still picks the effect"
    );
}

#[test]
fn with_two_decks_only_the_first_two_channels_load() {
    let (mut st, set) = stock();
    show_library(&mut st, true);
    st.two_decks = true;
    assert_eq!(
        tap(&mut st, &set, "Mixer.B.Cue"),
        [(Action::LoadSelected { deck: 1 }, Trigger::Press)]
    );
    assert_eq!(
        tap(&mut st, &set, "Mixer.C.Cue"),
        [(Action::MonitorCue { channel: 2 }, Trigger::Press)]
    );
}

#[test]
fn a_hand_on_the_wheel_under_shift_searches_and_does_not_hold_the_deck() {
    let (mut st, set) = stock();
    st.shown.s4.jog_touch = true;
    let touch = (Action::JogTouch { deck: 0 }, Trigger::Press);
    let release = (Action::JogTouch { deck: 0 }, Trigger::Release);
    assert_eq!(
        tap(&mut st, &set, "Left.Jog.Touch"),
        [touch, release],
        "without SHIFT it holds"
    );
    st.shift[0] = true;
    assert_eq!(translate(&mut st, &set, &press("Left.Jog.Touch", true)), []);
    assert!(matches!(
        translate(&mut st, &set, &turn("Left.Jog.Turn", 8.0))[..],
        [(Action::JogSearch { deck: 0 }, Trigger::Delta(_))]
    ));
    st.shift[0] = false;
    translate(&mut st, &set, &press("Left.Jog.Touch", true));
    st.shift[0] = true;
    assert_eq!(
        translate(&mut st, &set, &press("Left.Jog.Touch", false)),
        [release],
        "a touch made before SHIFT is let go of"
    );
}
