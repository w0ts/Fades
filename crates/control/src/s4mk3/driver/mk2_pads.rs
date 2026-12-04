//! The S4 MK2's pad modes in the driver (`kontrol::s4mk2::pad_mode`): the
//! double SHIFT (a double tap flips the hot cue banks, a tap and hold opens
//! the mode selector), the pads of the modes the driver plays, and their
//! lights (the slow pulse of hot cues 5–8, the selector). Also the S4
//! option that changes what the loop recorder buttons do.

use std::time::Instant;

use super::{Decoder, Feedback, Leds, S4State, colour, hotcue_colour};
use crate::feedback::HotcueKind;
use crate::kontrol::s4mk2;
use crate::kontrol::s4mk2::pad_mode::{
    self, DeckPads, DoubleShift, PadMode, Release, pulse, selector_light,
};
use crate::pad_modes::ControllerPads;
use crate::{Action, InputEvent, Trigger};

/// A one-colour remix slot button lit dimmer than full, for a mode pad.
const REMIX_DIM: u8 = 0x20;
const REMIX_ON: u8 = 0x7F;

impl S4State {
    /// What the pads of `deck` do (hot cues 1–4 and stems on other models).
    pub(super) fn mk2_mode(&self, deck: usize) -> DeckPads {
        if self.mk2_pads {
            self.pad_mode[deck]
        } else {
            DeckPads::default()
        }
    }
}

/// A side's SHIFT pressed or let go at `now`.
pub(super) fn shift(state: &mut S4State, side: usize, down: bool, now: Instant) {
    if !state.mk2_pads {
        return;
    }
    if down {
        state.double_shift[side].press(now);
        return;
    }
    let release = state.double_shift[side].release(now);
    if release == Release::Flip && state.shown.s4.shift_flip {
        let deck = state.layer[side];
        let stems = state.remix_stems && state.stems[deck].is_some();
        let flipped = state.pad_mode[deck].flipped(stems);
        if flipped != state.pad_mode[deck] {
            state.pad_mode[deck] = flipped;
            state.pulse_from = now;
        }
    }
}

/// The time passing: a second press of SHIFT held long enough opens the
/// selector.
pub(super) fn hold(state: &mut S4State, now: Instant) {
    if state.mk2_pads && state.shown.s4.shift_flip {
        for shift in &mut state.double_shift {
            shift.hold(now);
        }
    }
}

/// Another control pressed: a SHIFT held now is SHIFT, not a tap.
pub(super) fn other_press(state: &mut S4State, event: &InputEvent) {
    if state.mk2_pads && event.pressed == Some(true) {
        for shift in &mut state.double_shift {
            shift.used();
        }
    }
}

/// The pad buttons of a side while the selector is open or in a mode the
/// driver plays (hot cues 5–8, beat jump, loops); `None` leaves them to the
/// other functions.
pub(super) fn pads(
    state: &mut S4State,
    side: usize,
    control: &str,
    event: &InputEvent,
) -> Option<Vec<(Action, Trigger)>> {
    if !state.mk2_pads {
        return None;
    }
    let pad = pad_mode::pad_of(control)?;
    let pressed = event.pressed?;
    let deck = state.layer[side];
    if state.double_shift[side].is_open() {
        if pressed && let Some(&mode) = PadMode::ALL.get(pad) {
            state.pad_mode[deck] = state.pad_mode[deck].picked(mode);
        }
        return Some(Vec::new());
    }
    let pads = state.mk2_mode(deck);
    let stems = state.stems[deck].is_some();
    match pads.mode {
        PadMode::HotcuesStems | PadMode::Hotcues if !pads.upper => None,
        PadMode::HotcuesStems | PadMode::Hotcues => {
            let slot = pads.hotcue_slot(pad, stems)?;
            let out = if state.shift[side] {
                pressed.then_some((Action::DeleteHotcue { deck, slot }, Trigger::Press))
            } else {
                let trigger = if pressed {
                    Trigger::Press
                } else {
                    Trigger::Release
                };
                Some((Action::Hotcue { deck, slot }, trigger))
            };
            Some(out.into_iter().collect())
        }
        PadMode::BeatJump | PadMode::Loops => {
            if state.shift[side] {
                return None;
            }
            let action = pads.action(deck, pad, stems).filter(|_| pressed);
            Some(action.map(|a| (a, Trigger::Press)).into_iter().collect())
        }
    }
}

/// With the FX picker switched off, the loop recorder buttons run the loop
/// recorder as with SHIFT held.
pub(super) fn recorder_direct(state: &S4State, name: &str) -> bool {
    state.mk2_pads && !state.shown.s4.fx_picker && name.starts_with("Mixer.LoopRec.")
}

/// Whether the lights change on their own now (pads pulse, or a held SHIFT
/// may open the selector), so they are worked out again often.
pub(super) fn animating(state: &S4State) -> bool {
    state.mk2_pads
        && (state
            .layer
            .iter()
            .any(|&deck| state.mk2_mode(deck).pulses())
            || state.double_shift.iter().any(DoubleShift::waiting))
}

/// The pads' lights over what the other lights set: the selector, hot cues
/// 5–8 pulsing, the swapped remix buttons, the beat jump and loop pads.
pub(super) fn leds(d: &Decoder, state: &S4State, f: &Feedback, leds: &mut Leds, now: Instant) {
    if !state.mk2_pads {
        return;
    }
    fx_picker_leds(d, state, f, leds);
    if let Some(byte) = leds.0.get_mut(s4mk2::MAIN_OUT_BRIGHTNESS) {
        *byte = s4mk2::FULL;
    }
    let level = pulse(now.saturating_duration_since(state.pulse_from));
    for (side, prefix) in ["Left", "Right"].into_iter().enumerate() {
        let deck = state.layer[side];
        let s = &f.decks[deck];
        let pads = state.mk2_mode(deck);
        let open = state.double_shift[side].is_open();
        for pad in 0..pad_mode::PADS {
            let name = format!("{prefix}.{}", pad_mode::pad_name(pad));
            if open {
                set(d, leds, &name, selector_light(pad, pads.mode));
            } else if !pads.mode.plays_hotcues() {
                set(d, leds, &name, pads.light(pad, s));
            } else if pads.upper
                && let Some(slot) = pads.hotcue_slot(pad, s.stems.is_some())
            {
                let lit = s.hotcues.get(slot).is_some_and(|&k| k != HotcueKind::Empty);
                let colour = hotcue_colour(s, slot);
                if pad >= pad_mode::PADS / 2 {
                    leds.set(d, &name, colour::WHITE, lit);
                } else if lit {
                    leds.set_level(d, &name, colour, level);
                } else {
                    leds.set(d, &name, colour, false);
                }
            }
        }
        dark_while_empty(d, leds, prefix, s.loaded);
        if pads_dark_without_track(pads.mode, open, s.loaded) {
            for pad in 0..pad_mode::PADS / 2 {
                let name = format!("{prefix}.{}", pad_mode::pad_name(pad));
                set(d, leds, &name, None);
            }
        }
    }
    let picking = picker_held(state) != 0;
    for (channel, name) in ["A", "B", "C", "D"].into_iter().enumerate() {
        if channel_cue_dark(f.decks[channel].loaded, picking)
            && let Some(byte) = d
                .led(&format!("Mixer.{name}.Cue"))
                .and_then(|i| leds.0.get_mut(i))
        {
            *byte = 0;
        }
    }
}

/// The deck buttons that do nothing without a track: CUE, PLAY, loop IN
/// and OUT, the remix buttons (the stems, or hot cues 5–8), FLUX and
/// TEMPO RESET.
const NEED_A_TRACK: [&str; 10] = [
    "Cue",
    "Play",
    "Loop.In",
    "Loop.Out",
    "Remix.1",
    "Remix.2",
    "Remix.3",
    "Remix.4",
    "Transport Mode.Flux",
    "Tempo Reset",
];

/// Whether the colour pads of a side are dark: in beat jump and loops
/// they do nothing without a track (the mode selector still picks).
pub(super) fn pads_dark_without_track(mode: PadMode, open: bool, loaded: bool) -> bool {
    !loaded && !open && matches!(mode, PadMode::BeatJump | PadMode::Loops)
}

/// Whether a channel's headphone CUE is dark: its deck has no track, and
/// no FX picker button is held (then the CUE picks an effect).
pub(super) fn channel_cue_dark(loaded: bool, picking: bool) -> bool {
    !loaded && !picking
}

/// The FX picker button held (its value), or 0.
fn picker_held(state: &S4State) -> u8 {
    if state.shown.s4.fx_picker {
        state.source.modifiers.0[crate::kontrol::s4mk2::PICKER]
    } else {
        0
    }
}

/// Whether the deck button `control` (its name after the side) is dark,
/// not dim: a button is lit only when pressing it does something.
pub(super) fn dark_without_track(control: &str, loaded: bool) -> bool {
    !loaded && NEED_A_TRACK.contains(&control)
}

/// The buttons of a side whose deck has no track that do nothing, dark.
fn dark_while_empty(d: &Decoder, leds: &mut Leds, side: &str, loaded: bool) {
    for control in NEED_A_TRACK {
        if dark_without_track(control, loaded)
            && let Some(i) = d.led(&format!("{side}.{control}"))
            && let Some(byte) = leds.0.get_mut(i)
        {
            *byte = 0;
        }
    }
}

/// While a loop recorder button is held for the FX picker, each channel's
/// CUE button lights when its FX knob plays the effect that button picks.
fn fx_picker_leds(d: &Decoder, state: &S4State, f: &Feedback, leds: &mut Leds) {
    let held = picker_held(state);
    if held == 0 {
        return;
    }
    for (channel, name) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let picked = f.channels[channel].mixer_fx == held - 1;
        leds.set(d, &format!("Mixer.{name}.Cue"), colour::BLUE, picked);
    }
}

/// A colour pad in its colour (full when bright), a remix slot button lit
/// dim or full; dark for `None`.
fn set(d: &Decoder, leds: &mut Leds, name: &str, light: Option<(u8, bool)>) {
    let rgb = d.button(name).is_some_and(|b| b.rgb.is_some());
    if rgb {
        let (colour, bright) = light.unwrap_or((colour::OFF, false));
        // A pad not bright still shows its colour, at the dim level.
        leds.set(d, name, colour, bright);
        return;
    }
    if let Some(i) = d.led(name)
        && let Some(byte) = leds.0.get_mut(i)
    {
        *byte = match light {
            Some((_, true)) => REMIX_ON,
            Some((_, false)) => REMIX_DIM,
            None => 0,
        };
    }
}

/// What the pads show on `deck` while it is on a side.
pub(super) fn shown(state: &S4State, deck: usize) -> Option<ControllerPads> {
    if !state.mk2_pads || !state.layer.contains(&deck) {
        return None;
    }
    let pads = state.mk2_mode(deck);
    Some(match pads.mode {
        PadMode::HotcuesStems | PadMode::Hotcues => ControllerPads::Hotcues {
            upper: pads.upper,
            stems: state.remix_stems && pads.stems_on_remix(state.stems[deck].is_some()),
        },
        PadMode::BeatJump => ControllerPads::BeatJump,
        PadMode::Loops => ControllerPads::Loops,
    })
}

#[cfg(test)]
mod tests;
