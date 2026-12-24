//! The S4 MK2 through the driver, with an imported mapping file.

use super::*;
use crate::kontrol::s4mk2_import::{self, tests as file};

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

fn mk2(mappings: Vec<Mapping>) -> (S4State, MappingSet) {
    let set = MappingSet {
        mappings,
        ..MappingSet::default()
    };
    (S4State::for_layout(&crate::kontrol::s4mk2::LAYOUT), set)
}

fn imported() -> (S4State, MappingSet) {
    mk2(s4mk2_import::complete(file::file(), &file::factory()))
}

fn actions(triggers: Vec<(Action, Trigger)>) -> Vec<Action> {
    triggers.into_iter().map(|(a, _)| a).collect()
}

#[test]
fn browse_turns_the_list_or_with_shift_the_tree_whose_items_shift_push_opens() {
    let (mut st, set) = imported();
    let go = |st: &mut S4State, e: InputEvent| actions(translate(st, &set, &e));
    let knob = "Mixer.Browse.Turn";
    assert_eq!(go(&mut st, turn(knob, 1.0)), [Action::BrowserUpDown]);
    assert_eq!(
        go(&mut st, press("Mixer.Browse.Push", true)),
        [Action::BrowserView]
    );
    go(&mut st, press("Mixer.Browse.Push", false));
    for shift in ["Left.Shift", "Right.Shift"] {
        go(&mut st, press(shift, true));
        assert_eq!(
            go(&mut st, turn(knob, -1.0)),
            [Action::BrowserTree],
            "{shift}"
        );
        assert_eq!(
            go(&mut st, press("Mixer.Browse.Push", true)),
            [Action::BrowserExpand],
            "{shift}"
        );
        go(&mut st, press("Mixer.Browse.Push", false));
        go(&mut st, press(shift, false));
    }
    assert_eq!(go(&mut st, turn(knob, 1.0)), [Action::BrowserUpDown]);
}

#[test]
fn the_deck_and_channel_cue_buttons_play_with_an_imported_file() {
    let (mut st, set) = imported();
    let go = |st: &mut S4State, e: InputEvent| translate(st, &set, &e);
    assert_eq!(
        go(&mut st, press("Left.Cue", true)),
        [(Action::Cue { deck: 0 }, Trigger::Press)]
    );
    assert_eq!(
        go(&mut st, press("Left.Cue", false)),
        [(Action::Cue { deck: 0 }, Trigger::Release)]
    );
    for (channel, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let cue = format!("Mixer.{ch}.Cue");
        assert_eq!(
            actions(go(&mut st, press(&cue, true))),
            [Action::MonitorCue { channel }],
            "{cue}"
        );
        go(&mut st, press(&cue, false));
        go(&mut st, press("Right.Shift", true));
        assert_eq!(
            go(&mut st, press(&cue, true)),
            [(Action::StemKnobs { channel }, Trigger::Press)],
            "SHIFT + {cue}: switches the stem knobs, in place of the file's function"
        );
        assert_eq!(go(&mut st, press(&cue, false)), [], "{cue}");
        go(&mut st, press("Right.Shift", false));
    }
}

#[test]
fn shift_and_a_channel_s_fx_assign_button_pick_its_crossfader_side() {
    let (mut st, set) = imported();
    let go = |st: &mut S4State, e: InputEvent| actions(translate(st, &set, &e));
    go(&mut st, press("Left.Shift", true));
    assert_eq!(
        go(&mut st, press("Mixer.C.FX Assign 1", true)),
        [Action::XfaderSide {
            channel: 2,
            right: false
        }]
    );
    go(&mut st, press("Mixer.C.FX Assign 1", false));
    assert_eq!(
        go(&mut st, press("Mixer.B.FX Assign 2", true)),
        [Action::XfaderSide {
            channel: 1,
            right: true
        }]
    );
}

fn with_stems(st: &mut S4State, deck: usize) {
    st.stems[deck] = Some(std::array::from_fn(|k| StemFeedback {
        colour: [0, 0, 255],
        muted: k == 3,
        filter_on: false,
        fx_on: false,
    }));
}

fn stem(stem: usize, part: StemPart) -> (Action, Trigger) {
    (
        Action::Stem {
            deck: 1,
            stem,
            part,
        },
        Trigger::Press,
    )
}

#[test]
fn remix_slots_take_the_stems_of_a_deck_that_has_them() {
    let (mut st, set) = imported();
    let go = |st: &mut S4State, e: InputEvent| translate(st, &set, &e);
    let slot = |n: usize| format!("Right.Remix.{n}");
    assert_ne!(
        go(&mut st, press(&slot(2), true)),
        [],
        "no stems: the slot keeps its own function"
    );
    go(&mut st, press(&slot(2), false));
    with_stems(&mut st, 1);
    assert_eq!(go(&mut st, press(&slot(2), true)), []);
    assert_eq!(
        go(&mut st, press(&slot(2), false)),
        [stem(1, StemPart::Mute)],
        "a tap mutes or unmutes"
    );
    go(&mut st, press(&slot(3), true));
    let level = actions(go(&mut st, turn("Right.Move.Turn", 1.0)));
    assert_eq!(
        level,
        [Action::Stem {
            deck: 1,
            stem: 2,
            part: StemPart::Volume
        }]
    );
    assert_eq!(
        go(&mut st, press(&slot(3), false)),
        [],
        "held to set the level: no mute"
    );
    go(&mut st, press("Right.Shift", true));
    assert_eq!(
        go(&mut st, press(&slot(4), true)),
        [stem(3, StemPart::FxOn)]
    );
    assert_eq!(go(&mut st, press(&slot(4), false)), []);
}

#[test]
fn remix_slots_of_other_controllers_keep_their_function_with_stems() {
    let layout = &crate::kontrol::s4mk1::LAYOUT;
    let set = MappingSet {
        mappings: (layout.default_mappings)(),
        ..MappingSet::default()
    };
    let mut st = S4State::for_layout(layout);
    with_stems(&mut st, 1);
    let triggers = translate(&mut st, &set, &press("Right.Remix.1", true));
    assert!(
        triggers
            .iter()
            .all(|(a, _)| !matches!(a, Action::Stem { .. })),
        "{triggers:?}"
    );
}

#[test]
fn a_gain_push_resets_its_channel_gain_with_either_table() {
    let mut file = file::file();
    for (channel, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let mut m = Mapping::new(
            Input::Hid(format!("Mixer.{ch}.Gain Push")),
            Action::Gain { channel },
            Interaction::Reset,
        );
        m.gate.conditions = vec![crate::modifier::Condition {
            modifier: 7,
            value: 0,
        }];
        file.push(m);
    }
    for (label, (mut st, set)) in [
        ("driver", mk2(file::factory())),
        (
            "imported",
            mk2(s4mk2_import::complete(file, &file::factory())),
        ),
    ] {
        for (channel, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
            let push = format!("Mixer.{ch}.Gain Push");
            assert_eq!(
                translate(&mut st, &set, &press(&push, true)),
                [(Action::Gain { channel }, Trigger::Reset)],
                "{label} {ch}"
            );
            assert_eq!(translate(&mut st, &set, &press(&push, false)), []);
        }
    }
}
