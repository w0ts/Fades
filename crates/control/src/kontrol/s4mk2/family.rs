//! The rows the S4 MK1 and MK2 share; the MK2's own mapping changes some
//! of them (see `stock`).

use super::super::map;
use crate::modifier::Condition;
use crate::relative::Encoder as EncoderMode;
use crate::s4mk3::Shifted;
use crate::{Action, Interaction, Mapping, MoveMode, SampleSlotPart};

const PREVIEW_MODIFIER: usize = 7;

fn when_preview(mut mapping: Mapping, value: u8) -> Mapping {
    mapping.gate.conditions = vec![Condition {
        modifier: PREVIEW_MODIFIER,
        value,
    }];
    mapping
}

fn browse_mappings() -> Vec<Mapping> {
    let mut v = vec![
        when_preview(
            map(
                "Mixer.Browse.Turn",
                Action::BrowserUpDown,
                Interaction::Relative,
            ),
            0,
        ),
        when_preview(
            map(
                "Mixer.Browse.Turn",
                Action::PreviewSeek,
                Interaction::Relative,
            ),
            1,
        ),
        map(
            "Mixer.Browse.Push",
            Action::PreviewLoad,
            Interaction::Trigger,
        ),
    ];
    for (from, to) in [(0, 1), (1, 0)] {
        let mut toggle = map(
            "Mixer.Browse.Push",
            Action::Modifier {
                index: PREVIEW_MODIFIER,
            },
            Interaction::Direct,
        );
        toggle.gate.value = Some(to);
        v.push(when_preview(toggle, from));
    }
    v
}

pub(in crate::kontrol) fn rows() -> Vec<Mapping> {
    let mut v: Vec<Mapping> = super::super::default_mappings(&super::LAYOUT, Vec::new())
        .into_iter()
        .filter(|m| !matches!(m.action, Action::Gain { .. }))
        .collect();
    for (channel, ch) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let mut gain = map(
            &format!("Mixer.{ch}.Gain"),
            Action::Gain { channel },
            Interaction::Relative,
        );
        gain.encoder = EncoderMode::TwosComplement;
        v.push(gain);
        v.push(map(
            &format!("Mixer.{ch}.Gain Push"),
            Action::Gain { channel },
            Interaction::Reset,
        ));
    }
    for (deck, side) in [(0usize, "Left"), (1, "Right")] {
        v.push(map(
            &format!("{side}.Loop.In"),
            Action::LoopIn { deck },
            Interaction::Trigger,
        ));
        v.push(map(
            &format!("{side}.Loop.Out"),
            Action::LoopOut { deck },
            Interaction::Trigger,
        ));
        v.push(map(
            &format!("{side}.Loop.Active"),
            Action::LoopActive { deck },
            Interaction::Toggle,
        ));
        v.push(map(
            &format!("{side}.Tempo Reset"),
            Action::TempoReset { deck },
            Interaction::Trigger,
        ));
        v.push(map(
            &format!("{side}.Load"),
            Action::LoadSelected { deck },
            Interaction::Trigger,
        ));
        v.push(map(
            &format!("{side}.FX.Mode"),
            Action::FxMode { unit: deck },
            Interaction::Relative,
        ));
        for slot in 0..4 {
            v.push(map(
                &format!("{side}.Remix.{}", slot + 1),
                Action::SampleSlot {
                    deck: deck + 2,
                    slot,
                    part: SampleSlotPart::Primary,
                },
                Interaction::Hold,
            ));
        }
    }
    v.extend(browse_mappings());
    v.push(map(
        "Mixer.Preview",
        Action::BrowserPreview,
        Interaction::Hold,
    ));
    v.push(map("Mixer.Snap", Action::Snap, Interaction::Toggle));
    v.push(map(
        "Mixer.LoopRec.Record",
        Action::LoopRecorder {
            part: crate::LoopRecorderPart::Record,
        },
        Interaction::Toggle,
    ));
    for (name, part) in [
        ("Mixer.LoopRec.Size", crate::LoopRecorderPart::Size),
        ("Mixer.LoopRec.Play", crate::LoopRecorderPart::Play),
        ("Mixer.LoopRec.Delete", crate::LoopRecorderPart::Undo),
    ] {
        v.push(map(
            name,
            Action::LoopRecorder { part },
            Interaction::Trigger,
        ));
    }
    v
}

pub(in crate::kontrol) fn shifted(name: &str) -> Shifted {
    let (side, control) = name.split_once('.')?;
    let deck = match side {
        "Left" => 0,
        "Right" => 1,
        "Mixer" => {
            return match control {
                "Browse.Turn" => Some(Some((Action::BrowserTree, Interaction::Relative))),
                "Browse.Push" => Some(Some((Action::BrowserExpand, Interaction::Trigger))),
                "Quant" => Some(Some((Action::Snap, Interaction::Toggle))),
                _ => {
                    let (ch, rest) = control.split_once('.')?;
                    let channel = usize::from(ch.as_bytes().first()?.checked_sub(b'A')?);
                    Some(Some(match rest {
                        "FX Assign 1" => (
                            Action::XfaderSide {
                                channel,
                                right: false,
                            },
                            Interaction::Trigger,
                        ),
                        "FX Assign 2" => (
                            Action::XfaderSide {
                                channel,
                                right: true,
                            },
                            Interaction::Trigger,
                        ),
                        _ => return None,
                    }))
                }
            };
        }
        _ => return None,
    };
    Some(Some(match control {
        "Play" => (Action::Keylock { deck }, Interaction::Toggle),
        "Sync" => (Action::Master { deck }, Interaction::Trigger),
        "Move.Turn" => (Action::LoopMoveBeat { deck }, Interaction::Relative),
        "Loop.In" => (
            Action::MoveMode {
                deck,
                mode: MoveMode::LoopIn,
            },
            Interaction::Trigger,
        ),
        "Loop.Out" => (
            Action::MoveMode {
                deck,
                mode: MoveMode::LoopOut,
            },
            Interaction::Trigger,
        ),
        "FX.Button 2" => (
            Action::FxSelect {
                unit: deck,
                slot: 0,
            },
            Interaction::Relative,
        ),
        "FX.Button 3" => (
            Action::FxSelect {
                unit: deck,
                slot: 1,
            },
            Interaction::Relative,
        ),
        "FX.Button 4" => (
            Action::FxSelect {
                unit: deck,
                slot: 2,
            },
            Interaction::Relative,
        ),
        "FX.Mode" => (Action::FxSnapshotStore { unit: deck }, Interaction::Trigger),
        "FX.Button 1" => return Some(None),
        _ => return super::super::common_shifted(name),
    }))
}
