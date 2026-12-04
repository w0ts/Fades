//! The S4 MK2's own mapping: what each control does with no mapping file.
//!
//! Each side's SHIFT gives the controls of its side their second function.
//! On the mixer it also tells the channels of its side from the others: the
//! GAIN encoder of a channel on the SHIFT's side moves that deck's key, the
//! one of a channel on the other side its tempo, and the encoder's push
//! sets them back. The other side's SYNC then matches the beat phase.
//!
//! Held, the four loop recorder buttons turn the channel CUE buttons into
//! the picker of what each channel's FX knob plays: SIZE the filter, UNDO,
//! REC and PLAY mixer FX 1 to 3; with SHIFT they run the loop recorder. With
//! the picker switched off (`S4Options::fx_picker`) they run it without
//! SHIFT.

use super::super::map;
use crate::loop_recorder::LoopRecorderPart;
use crate::modifier::Condition;
use crate::s4mk3::Shifted;
use crate::{Action, Input, Interaction, LoadMode, Mapping};

/// The modifier a loop recorder button sets while held: 1 to 4 by button.
pub(crate) const PICKER: usize = 6;

const CHANNELS: [&str; 4] = ["A", "B", "C", "D"];

/// The loop recorder buttons, in the order of the mixer effects they pick,
/// with what each does with SHIFT.
const RECORDER: [(&str, LoopRecorderPart, Interaction); 4] = [
    (
        "Mixer.LoopRec.Size",
        LoopRecorderPart::Size,
        Interaction::Trigger,
    ),
    (
        "Mixer.LoopRec.Delete",
        LoopRecorderPart::Undo,
        Interaction::Trigger,
    ),
    (
        "Mixer.LoopRec.Record",
        LoopRecorderPart::Record,
        Interaction::Toggle,
    ),
    (
        "Mixer.LoopRec.Play",
        LoopRecorderPart::Play,
        Interaction::Trigger,
    ),
];

/// Remix slot N holds the hotcue after the four of the pads.
const REMIX_HOTCUE: usize = 4;

/// The side whose SHIFT is a channel's own: A and C left, B and D right.
fn channel_side(channel: usize) -> usize {
    channel % 2
}

fn when_picker(mut mapping: Mapping, value: u8) -> Mapping {
    mapping.gate.conditions = vec![Condition {
        modifier: PICKER,
        value,
    }];
    mapping
}

/// BROWSE: the turn moves through the track list, the push opens or
/// closes the extended browser (SHIFT + turn is in [`shifted`]).
pub(crate) fn browse_rows() -> Vec<Mapping> {
    vec![
        map(
            "Mixer.Browse.Turn",
            Action::BrowserUpDown,
            Interaction::Relative,
        ),
        map(
            "Mixer.Browse.Push",
            Action::BrowserView,
            Interaction::Trigger,
        ),
    ]
}

fn cue_rows(channel: usize, ch: &str) -> Vec<Mapping> {
    let cue = format!("Mixer.{ch}.Cue");
    let mut v = vec![when_picker(
        map(&cue, Action::MonitorCue { channel }, Interaction::Toggle),
        0,
    )];
    for (slot, value) in (0..RECORDER.len()).zip(1..) {
        v.push(when_picker(
            map(
                &cue,
                Action::ChannelFxSelect { channel, slot },
                Interaction::Trigger,
            ),
            value,
        ));
    }
    v
}

fn remix_rows(deck: usize, side: &str) -> Vec<Mapping> {
    (0..4)
        .map(|n| {
            map(
                &format!("{side}.Remix.{}", n + 1),
                Action::Hotcue {
                    deck,
                    slot: REMIX_HOTCUE + n,
                },
                Interaction::Hold,
            )
        })
        .collect()
}

fn recorder_rows() -> Vec<Mapping> {
    RECORDER
        .iter()
        .zip(1..)
        .map(|(&(name, _, _), value)| {
            let mut held = map(name, Action::Modifier { index: PICKER }, Interaction::Hold);
            held.gate.value = Some(value);
            held
        })
        .collect()
}

/// The shared rows, with those of the controls the MK2 sets its own way
/// replaced. MASTER sets the controller's own audio output in hardware and
/// has no row: the app does not use it.
pub(in crate::kontrol) fn default_mappings() -> Vec<Mapping> {
    let mut own: Vec<Mapping> = CHANNELS
        .into_iter()
        .enumerate()
        .flat_map(|(channel, ch)| cue_rows(channel, ch))
        .collect();
    for (deck, side) in [(0usize, "Left"), (1, "Right")] {
        own.extend(remix_rows(deck, side));
    }
    own.extend(browse_rows());
    own.extend(recorder_rows());
    own.push(map("Mixer.Quant", Action::Quantize, Interaction::Toggle));
    own.push(map(
        "Mixer.Master Button",
        Action::ClockMaster,
        Interaction::Toggle,
    ));
    let mut v: Vec<Mapping> = super::family::rows()
        .into_iter()
        .filter(|m| !own.iter().any(|o| o.input == m.input))
        .collect();
    v.extend(own);
    v.retain(|m| m.input != Input::Hid(super::MASTER.into()));
    v
}

fn mixer_shifted(control: &str) -> Shifted {
    if let Some(&(_, part, interaction)) = RECORDER
        .iter()
        .find(|(name, ..)| name.strip_prefix("Mixer.") == Some(control))
    {
        return Some(Some((Action::LoopRecorder { part }, interaction)));
    }
    let channel = CHANNELS
        .iter()
        .position(|&c| control.strip_suffix(".Cue") == Some(c))?;
    Some(Some((Action::MixerFxOn { channel }, Interaction::Hold)))
}

fn deck_shifted(deck: usize, control: &str) -> Shifted {
    if let Some(n) = control.strip_prefix("Remix.") {
        let n = n.parse::<usize>().ok()?.checked_sub(1)?;
        let slot = REMIX_HOTCUE + n;
        return Some(Some((
            Action::DeleteHotcue { deck, slot },
            Interaction::Trigger,
        )));
    }
    if let Some(knob) = control.strip_prefix("FX.Knob ") {
        // The dry/wet knob and the first parameter knob both pick the first
        // effect, the next two knobs the second and third.
        let slot = knob.parse::<usize>().ok()?.saturating_sub(2);
        return Some(Some((
            Action::FxSelect { unit: deck, slot },
            Interaction::Direct,
        )));
    }
    Some(Some(match control {
        "Loop.In" => (Action::Reverse { deck }, Interaction::Hold),
        "Load" => (
            Action::LoadSelectedAs {
                deck,
                mode: LoadMode::Alternative,
            },
            Interaction::Trigger,
        ),
        _ => return None,
    }))
}

/// What a control does while SHIFT (either one) is held: the MK2's own
/// second functions, then the shared ones.
pub(in crate::kontrol) fn shifted(name: &str) -> Shifted {
    let (side, control) = name.split_once('.')?;
    let own = match side {
        "Left" => deck_shifted(0, control),
        "Right" => deck_shifted(1, control),
        "Mixer" if matches!(control, "Quant" | "Snap") => return None,
        "Mixer" => mixer_shifted(control),
        _ => None,
    };
    own.or_else(|| super::family::shifted(name))
}

/// What a control does with the SHIFT of one side and not the other, ahead
/// of [`shifted`]; `shift` says which sides' SHIFT is held.
pub(crate) fn side_shifted(name: &str, shift: [bool; 2]) -> Shifted {
    if let Some(rest) = name.strip_prefix("Mixer.") {
        let (ch, control) = rest.split_once('.')?;
        let channel = CHANNELS.iter().position(|&c| c == ch)?;
        let own = shift[channel_side(channel)];
        let other = shift[1 - channel_side(channel)];
        let deck = channel;
        return Some(Some(match (control, own, other) {
            ("Gain", true, _) => (Action::KeyAdjust { deck }, Interaction::Relative),
            ("Gain", false, true) => (Action::TempoRelative { deck }, Interaction::Relative),
            ("Gain Push", true, _) => (Action::KeyAdjust { deck }, Interaction::Reset),
            ("Gain Push", false, true) => (Action::TempoReset { deck }, Interaction::Trigger),
            _ => return None,
        }));
    }
    let side = match name.split_once('.')? {
        ("Left", "Sync") => 0,
        ("Right", "Sync") => 1,
        _ => return None,
    };
    (!shift[side] && shift[1 - side]).then_some(Some((
        Action::PhaseSync { deck: side },
        Interaction::Trigger,
    )))
}

#[cfg(test)]
mod tests;
