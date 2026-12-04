use super::*;
use crate::Input;

/// A row's function and the modifier values it waits for.
type Row = (Action, Interaction, Vec<(usize, u8)>);

fn rows(name: &str) -> Vec<Row> {
    default_mappings()
        .into_iter()
        .filter(|m| m.input == Input::Hid(name.into()))
        .map(|m| {
            let gate = m
                .gate
                .conditions
                .iter()
                .map(|c| (c.modifier, c.value))
                .collect();
            (m.action, m.interaction, gate)
        })
        .collect()
}

fn one(name: &str) -> (Action, Interaction) {
    let found = rows(name);
    assert_eq!(found.len(), 1, "{name}: {found:?}");
    (found[0].0, found[0].1)
}

#[test]
fn the_mixer_gain_and_cue_buttons() {
    assert_eq!(
        one("Mixer.C.Gain"),
        (Action::Gain { channel: 2 }, Interaction::Relative)
    );
    assert_eq!(
        one("Mixer.C.Gain Push"),
        (Action::Gain { channel: 2 }, Interaction::Reset),
        "the push sets the gain back to 0 dB"
    );
    let cue = rows("Mixer.B.Cue");
    assert_eq!(
        cue[0],
        (
            Action::MonitorCue { channel: 1 },
            Interaction::Toggle,
            vec![(PICKER, 0)]
        ),
        "a plain press is the headphone cue"
    );
    let picked: Vec<(Action, Vec<(usize, u8)>)> =
        cue[1..].iter().map(|(a, _, g)| (*a, g.clone())).collect();
    assert_eq!(
        picked,
        (0..4)
            .map(|slot| (
                Action::ChannelFxSelect { channel: 1, slot },
                vec![(PICKER, u8::try_from(slot + 1).unwrap())]
            ))
            .collect::<Vec<_>>(),
        "with a loop recorder button held it picks its channel's FX knob effect"
    );
    for (name, value) in [
        ("Mixer.LoopRec.Size", 1),
        ("Mixer.LoopRec.Delete", 2),
        ("Mixer.LoopRec.Record", 3),
        ("Mixer.LoopRec.Play", 4),
    ] {
        let held: Vec<Option<u8>> = default_mappings()
            .into_iter()
            .filter(|m| m.input == Input::Hid(name.into()))
            .map(|m| {
                assert_eq!(m.action, Action::Modifier { index: PICKER }, "{name}");
                assert_eq!(m.interaction, Interaction::Hold, "{name}");
                m.gate.value
            })
            .collect();
        assert_eq!(held, [Some(value)], "{name}");
    }
}

#[test]
fn the_deck_buttons() {
    assert_eq!(
        one("Right.Remix.3"),
        (Action::Hotcue { deck: 1, slot: 6 }, Interaction::Hold),
        "remix slots 1 to 4 hold hotcues 5 to 8"
    );
    assert_eq!(
        one("Left.Tempo Reset"),
        (Action::TempoReset { deck: 0 }, Interaction::Trigger)
    );
    assert_eq!(
        one("Left.Load"),
        (Action::LoadSelected { deck: 0 }, Interaction::Trigger)
    );
    assert_eq!(
        one("Left.Loop.In"),
        (Action::LoopIn { deck: 0 }, Interaction::Trigger)
    );
    assert_eq!(
        one("Right.Cue"),
        (Action::Cue { deck: 1 }, Interaction::Hold)
    );
    assert_eq!(
        one("Right.FX.Mode"),
        (Action::FxMode { unit: 1 }, Interaction::Relative)
    );
    assert_eq!(one("Mixer.Quant").0, Action::Quantize);
    assert_eq!(one("Mixer.Snap").0, Action::Snap);
    assert_eq!(
        one("Mixer.Master Button"),
        (Action::ClockMaster, Interaction::Toggle)
    );
}

#[test]
fn browse_turns_the_list_and_its_push_opens_the_browser() {
    assert_eq!(
        one("Mixer.Browse.Turn"),
        (Action::BrowserUpDown, Interaction::Relative)
    );
    assert_eq!(
        one("Mixer.Browse.Push"),
        (Action::BrowserView, Interaction::Trigger)
    );
    assert_eq!(
        shifted("Mixer.Browse.Turn"),
        Some(Some((Action::BrowserTree, Interaction::Relative)))
    );
    assert_eq!(
        shifted("Mixer.Browse.Push"),
        Some(Some((Action::BrowserExpand, Interaction::Trigger))),
        "SHIFT + push opens or closes the tree item"
    );
}

#[test]
fn shift_gives_each_control_its_second_function() {
    let s = |name: &str| shifted(name).flatten();
    assert_eq!(
        s("Left.Loop.In"),
        Some((Action::Reverse { deck: 0 }, Interaction::Hold))
    );
    assert_eq!(
        s("Right.Load"),
        Some((
            Action::LoadSelectedAs {
                deck: 1,
                mode: LoadMode::Alternative
            },
            Interaction::Trigger
        ))
    );
    for (knob, slot) in [(1, 0), (2, 0), (3, 1), (4, 2)] {
        assert_eq!(
            s(&format!("Left.FX.Knob {knob}")),
            Some((Action::FxSelect { unit: 0, slot }, Interaction::Direct)),
            "knob {knob}"
        );
    }
    assert_eq!(
        s("Left.Remix.4"),
        Some((
            Action::DeleteHotcue { deck: 0, slot: 7 },
            Interaction::Trigger
        ))
    );
    assert_eq!(
        s("Left.Pads.2"),
        Some((
            Action::DeleteHotcue { deck: 0, slot: 1 },
            Interaction::Trigger
        ))
    );
    assert_eq!(
        s("Right.Cue"),
        Some((Action::ReturnToStart { deck: 1 }, Interaction::Trigger))
    );
    assert_eq!(
        s("Left.Play"),
        Some((Action::Keylock { deck: 0 }, Interaction::Toggle))
    );
    assert_eq!(
        s("Mixer.D.Cue"),
        Some((Action::MixerFxOn { channel: 3 }, Interaction::Hold))
    );
    assert_eq!(
        s("Mixer.B.FX Assign 2"),
        Some((
            Action::XfaderSide {
                channel: 1,
                right: true
            },
            Interaction::Trigger
        ))
    );
    assert_eq!(
        s("Mixer.LoopRec.Delete"),
        Some((
            Action::LoopRecorder {
                part: LoopRecorderPart::Undo
            },
            Interaction::Trigger
        ))
    );
    assert_eq!(
        s("Mixer.LoopRec.Record"),
        Some((
            Action::LoopRecorder {
                part: LoopRecorderPart::Record
            },
            Interaction::Toggle
        ))
    );
    assert_eq!(shifted("Mixer.Quant"), None, "the same with SHIFT");
    assert_eq!(shifted("Left.Tempo Reset"), None, "the same with SHIFT");
}

#[test]
fn each_side_s_shift_reaches_the_gain_of_its_own_and_the_other_channels() {
    let left = [true, false];
    let right = [false, true];
    let s = |name: &str, shift| side_shifted(name, shift).flatten();
    assert_eq!(
        s("Mixer.A.Gain", left),
        Some((Action::KeyAdjust { deck: 0 }, Interaction::Relative))
    );
    assert_eq!(
        s("Mixer.A.Gain", right),
        Some((Action::TempoRelative { deck: 0 }, Interaction::Relative))
    );
    assert_eq!(
        s("Mixer.D.Gain", right),
        Some((Action::KeyAdjust { deck: 3 }, Interaction::Relative))
    );
    assert_eq!(
        s("Mixer.D.Gain", left),
        Some((Action::TempoRelative { deck: 3 }, Interaction::Relative))
    );
    assert_eq!(
        s("Mixer.C.Gain Push", left),
        Some((Action::KeyAdjust { deck: 2 }, Interaction::Reset))
    );
    assert_eq!(
        s("Mixer.B.Gain Push", left),
        Some((Action::TempoReset { deck: 1 }, Interaction::Trigger))
    );
    assert_eq!(
        s("Mixer.C.Gain", [true, true]),
        Some((Action::KeyAdjust { deck: 2 }, Interaction::Relative)),
        "both: its own side wins"
    );
    assert_eq!(side_shifted("Mixer.A.Gain", [false, false]), None);
    assert_eq!(side_shifted("Mixer.A.Cue", left), None);
}

#[test]
fn the_other_side_s_shift_makes_sync_match_the_phase() {
    assert_eq!(
        side_shifted("Left.Sync", [false, true]),
        Some(Some((Action::PhaseSync { deck: 0 }, Interaction::Trigger)))
    );
    assert_eq!(
        side_shifted("Right.Sync", [true, false]),
        Some(Some((Action::PhaseSync { deck: 1 }, Interaction::Trigger)))
    );
    assert_eq!(
        side_shifted("Left.Sync", [true, false]),
        None,
        "own: master"
    );
    assert_eq!(side_shifted("Left.Sync", [true, true]), None);
    assert_eq!(side_shifted("Left.Play", [false, true]), None);
}

#[test]
fn master_is_the_controller_s_own_output_level_and_not_used() {
    let rows = super::default_mappings();
    assert!(
        !rows
            .iter()
            .any(|m| m.input == Input::Hid(super::super::MASTER.into())),
        "no row for the hardware level"
    );
    assert!(
        !super::super::LAYOUT.hardware_main,
        "the app's MAIN stays usable"
    );
    assert!(
        !super::super::LAYOUT.has(super::super::MASTER),
        "not read from the device"
    );
}
