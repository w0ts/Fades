//! The S4 MK2's pad modes in the driver (`kontrol::s4mk2::pad_mode`): the
//! double SHIFT (a double tap flips the hot cue banks, a tap and hold opens
//! the mode selector), the pads of the modes the driver plays, and their
//! lights (the slow pulse of hot cues 5–8, the selector). Also the S4
//! option that changes what the loop recorder buttons do.

use std::time::Instant;

use super::function_leds::put;
use super::{Decoder, Feedback, Leds, S4State, colour, hotcue_colour};
use crate::feedback::{DeckFeedback, HotcueKind};
use crate::kontrol::s4mk2;
use crate::kontrol::s4mk2::led_language::{self, Level};
use crate::kontrol::s4mk2::pad_mode::{
    self, DeckPads, DoubleShift, PadMode, Release, pulse, selector_light,
};
use crate::pad_modes::ControllerPads;
use crate::{Action, InputEvent, Trigger};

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

/// A second press of SHIFT opens the
/// selector.
pub(super) fn hold(state: &mut S4State) {
    if state.mk2_pads && state.shown.s4.shift_flip {
        for shift in &mut state.double_shift {
            shift.hold();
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
/// driver plays (hot cues 5–8, beat jump, loops, move, freeze's slices,
/// each while held); `None` leaves them to the other functions.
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
        PadMode::BeatJump | PadMode::Loops | PadMode::Move => {
            if state.shift[side] {
                return None;
            }
            let action = pads.action(deck, pad, stems).filter(|_| pressed);
            Some(action.map(|a| (a, Trigger::Press)).into_iter().collect())
        }
        PadMode::Freeze => {
            if state.shift[side] {
                return None;
            }
            let trigger = if pressed {
                Trigger::Press
            } else {
                Trigger::Release
            };
            let action = pads.action(deck, pad, stems);
            Some(action.map(|a| (a, trigger)).into_iter().collect())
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
            || (state.stem_knobs && (0..state.stems.len()).any(|channel| state.stem_on(channel)))
            || state.double_shift.iter().any(DoubleShift::waiting))
}

/// The pads' lights over what the other lights set: the selector, the hot
/// cue pads (hot cues 5–8 pulsing), the swapped remix buttons, the beat
/// jump, loop and slice pads; then the buttons the light language sets apart
/// (`kontrol::s4mk2::led_language`).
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
                let (colour, current) = selector_light(pad, pads.mode).unwrap_or_default();
                set(d, leds, &name, colour, led_language::selector(pad, current));
            } else if !pads.mode.plays_hotcues() {
                let light = pads.light(pad, s);
                let colour = light.map_or(colour::OFF, |(c, _)| c);
                let bright = light.map(|(_, b)| b);
                set(d, leds, &name, colour, led_language::mode_pad(s, bright));
            } else if (pads.upper || pad < pad_mode::PADS / 2)
                && let Some(slot) = pads.hotcue_slot(pad, s.stems.is_some())
            {
                let pulsing = pads.upper.then_some(level);
                hotcue_pad(d, leds, &name, (s, slot), state.shift[side], pulsing);
            }
        }
        dark_while_empty(d, leds, prefix, (s.loaded, open));
        if pads_dark_without_track(open, s.loaded) {
            for pad in 0..pad_mode::PADS / 2 {
                let name = format!("{prefix}.{}", pad_mode::pad_name(pad));
                set(d, leds, &name, colour::OFF, Level::Off);
            }
        }
        // With the library up CUE loads: lit where a load is allowed, and the
        // deck that plays glows (a load there is a choice).
        let cue = if f.browser.maximized {
            if s.playing {
                Level::of(true, level >= 0.5)
            } else {
                led_language::load(s)
            }
        } else {
            led_language::cue(s)
        };
        put(d, leds, &format!("{prefix}.Cue"), cue);
    }
    let picking = picker_held(state) != 0;
    for (channel, name) in ["A", "B", "C", "D"].into_iter().enumerate() {
        let loaded = f.decks[channel].loaded;
        if !picking {
            // With the library up the channel's CUE loads, like the deck's:
            // lit where a load is allowed, glowing on the deck that plays.
            let cue = if f.browser.maximized && !(state.two_decks && channel >= 2) {
                let s = &f.decks[channel];
                if s.playing {
                    Level::of(true, level >= 0.5)
                } else {
                    led_language::load(s)
                }
            } else if state.stem_knobs && state.shift.iter().any(|&s| s) {
                led_language::channel_cue_mode(state.stem_on(channel), loaded)
            } else {
                led_language::channel_cue_stems(
                    loaded,
                    f.channels[channel].cue,
                    led_language::StemPulse::of(state.stem_knobs && state.stem_on(channel), level),
                )
            };
            put(d, leds, &format!("Mixer.{name}.Cue"), cue);
        }
        let light = led_language::loaded_light(loaded);
        put(d, leds, &format!("Mixer.{name}.Loaded"), light);
    }
}

/// A pad playing hot cue `slot` of `deck`: in the cue's colour when set,
/// white when empty; with SHIFT held it deletes the cue. `pulsing` is the
/// pulse's level while the pads show hot cues 5–8.
fn hotcue_pad(
    d: &Decoder,
    leds: &mut Leds,
    name: &str,
    (deck, slot): (&DeckFeedback, usize),
    shift: bool,
    pulsing: Option<f32>,
) {
    let set_cue = deck
        .hotcues
        .get(slot)
        .is_some_and(|&k| k != HotcueKind::Empty);
    let light = if shift {
        led_language::delete_hotcue(deck, set_cue)
    } else {
        led_language::hotcue(deck, set_cue)
    };
    let colour = if set_cue {
        hotcue_colour(deck, slot)
    } else {
        colour::WHITE
    };
    let rgb = d.button(name).is_some_and(|b| b.rgb.is_some());
    match pulsing {
        Some(level) if rgb && light == Level::Bright => leds.set_level(d, name, colour, level),
        _ => set(d, leds, name, colour, light),
    }
}

/// The deck buttons that do nothing without a track: CUE, PLAY, loop IN
/// and OUT, the remix buttons (the stems, or hot cues 5–8) and TEMPO
/// RESET.
const NEED_A_TRACK: [&str; 9] = [
    "Cue",
    "Play",
    "Loop.In",
    "Loop.Out",
    "Remix.1",
    "Remix.2",
    "Remix.3",
    "Remix.4",
    "Tempo Reset",
];

/// Whether the colour pads of a side are dark: hot cues, beat jump and
/// loops do nothing without a track (the mode selector still picks).
pub(super) fn pads_dark_without_track(open: bool, loaded: bool) -> bool {
    !loaded && !open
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
/// The open selector keeps the remix buttons that pick Freeze and Move.
fn dark_while_empty(d: &Decoder, leds: &mut Leds, side: &str, (loaded, open): (bool, bool)) {
    for control in NEED_A_TRACK {
        if dark_without_track(control, loaded)
            && !(open && control.starts_with("Remix."))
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

/// A colour pad in `colour` at `level`, or a remix slot button at `level`.
fn set(d: &Decoder, leds: &mut Leds, name: &str, colour: u8, level: Level) {
    if d.button(name).is_some_and(|b| b.rgb.is_some()) {
        leds.set_level(d, name, colour, level.share());
    } else {
        put(d, leds, name, level);
    }
}

/// The pad mode of `deck` on an S4 MK2, on a side or not.
pub(super) fn mode_of(state: &S4State, deck: usize) -> Option<PadMode> {
    (state.mk2_pads && deck < state.pad_mode.len()).then(|| state.pad_mode[deck].mode)
}

/// The app picked `mode` for `deck`: its pads play it, hot cues 1–4 when
/// it is a hot cue mode it was not in.
pub(super) fn set_mode(state: &mut S4State, deck: usize, mode: PadMode) {
    if state.mk2_pads
        && let Some(pads) = state.pad_mode.get_mut(deck)
    {
        *pads = pads.picked(mode);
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
        PadMode::Freeze => ControllerPads::Freeze,
        PadMode::Move => ControllerPads::Move,
    })
}

#[cfg(test)]
mod tests;
