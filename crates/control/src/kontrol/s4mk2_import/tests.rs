use super::*;
use crate::SamplePart;
use crate::kontrol::map;

fn row(name: &str, action: Action, interaction: Interaction, gate: &[(usize, u8)]) -> Mapping {
    let mut m = map(name, action, interaction);
    m.gate.conditions = gate
        .iter()
        .map(|&(modifier, value)| Condition { modifier, value })
        .collect();
    m
}

fn held_by(name: &str, index: usize, value: u8) -> Mapping {
    let mut m = row(name, Action::Modifier { index }, Interaction::Hold, &[]);
    m.gate.value = Some(value);
    m
}

/// A file in the shape such files have: SHIFT and a loop recorder button
/// hold modifiers, a side's SHIFT steps another one per deck, and a few
/// controls change only under those modifiers.
pub(crate) fn file() -> Vec<Mapping> {
    let page = Action::SampleDeck {
        deck: 3,
        part: SamplePart::Page,
    };
    let mut v = vec![
        held_by("Left.Shift", 7, 1),
        held_by("Right.Shift", 7, 1),
        held_by("Mixer.LoopRec.Size", 6, 1),
        row(TURN, page, Interaction::Relative, &[(5, 1)]),
        row(PUSH, page, Interaction::Relative, &[(5, 1)]),
        row(
            "Left.Remix.1",
            Action::Hotcue { deck: 0, slot: 0 },
            Interaction::Hold,
            &[(4, 0)],
        ),
    ];
    for (to, when, invert) in [(1, 0, false), (0, 1, true), (5, 4, false), (4, 5, true)] {
        let mut m = row(
            "Right.Shift",
            Action::Modifier { index: 5 },
            Interaction::Direct,
            &[(5, when)],
        );
        m.gate.value = Some(to);
        m.invert = invert;
        v.push(m);
    }
    for (channel, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let cue = format!("Mixer.{ch}.Cue");
        v.push(row(
            &cue,
            Action::MixerFxSelect { slot: 0 },
            Interaction::Hold,
            &[(6, 1)],
        ));
        v.push(row(
            &cue,
            Action::MixerFxOn { channel },
            Interaction::Hold,
            &[(4, 1)],
        ));
        v.push(row(&cue, page, Interaction::Relative, &[(5, 1)]));
    }
    v
}

pub(crate) fn factory() -> Vec<Mapping> {
    (crate::kontrol::s4mk2::LAYOUT.default_mappings)()
}

fn on<'a>(rows: &'a [Mapping], name: &str) -> Vec<&'a Mapping> {
    rows.iter()
        .filter(|m| m.input == Input::Hid(name.into()))
        .collect()
}

#[test]
fn the_browse_encoder_is_the_controller_s_own() {
    let rows = complete(file(), &factory());
    let actions = |name| -> Vec<(Action, Interaction, usize)> {
        on(&rows, name)
            .iter()
            .map(|m| (m.action, m.interaction, m.gate.conditions.len()))
            .collect()
    };
    assert_eq!(
        actions(TURN),
        [(Action::BrowserUpDown, Interaction::Relative, 0)],
        "the file's rows and the factory's preview rows are left out"
    );
    assert_eq!(
        actions(PUSH),
        [(Action::BrowserView, Interaction::Trigger, 0)]
    );
}

#[test]
fn controls_the_file_leaves_free_keep_their_factory_rows() {
    let rows = complete(file(), &factory());
    let cue = on(&rows, "Left.Cue");
    assert_eq!(cue.len(), 1);
    assert_eq!(cue[0].action, Action::Cue { deck: 0 });
    assert_eq!(cue[0].gate.conditions, []);
}

#[test]
fn a_channel_cue_keeps_its_headphone_cue_while_no_held_modifier_waits() {
    let rows = complete(file(), &factory());
    let pfl: Vec<&Mapping> = on(&rows, "Mixer.B.Cue")
        .into_iter()
        .filter(|m| m.action == Action::MonitorCue { channel: 1 })
        .collect();
    assert_eq!(pfl.len(), 1);
    assert_eq!(
        pfl[0].gate.conditions,
        [Condition {
            modifier: 6,
            value: 0
        }],
        "silent while the loop recorder button picks an effect"
    );
    assert_eq!(
        on(&rows, "Mixer.B.Cue").len(),
        4,
        "the file's three rows and the headphone cue"
    );
}

#[test]
fn a_control_the_file_plays_with_no_modifier_keeps_only_the_file_s_rows() {
    let rows = complete(file(), &factory());
    let remix = on(&rows, "Left.Remix.1");
    assert_eq!(remix.len(), 1);
    assert_eq!(remix[0].action, Action::Hotcue { deck: 0, slot: 0 });
}
