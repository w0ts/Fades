//! The S4 MK2's light language: a button is dark when pressing it does
//! nothing, dim when it does something, bright while what it switches is
//! on. Each function here decides one button group's level from the app's
//! state; the driver writes the bytes (`s4mk3::driver::mk2_pads`).

use crate::feedback::DeckFeedback;

/// The byte of a dim one-colour light: the level the remix slot buttons
/// already show for a muted stem or a mode pad not playing.
pub const DIM: u8 = 0x20;
/// The byte of a bright one-colour light.
pub const BRIGHT: u8 = 0x7F;
/// A colour pad's dim level, as a share of its full brightness: the same
/// step as a dim one-colour light.
pub const DIM_SHARE: f32 = DIM as f32 / BRIGHT as f32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Pressing does nothing now.
    Off,
    /// Pressing does something.
    Dim,
    /// What the button switches is on.
    Bright,
}

impl Level {
    /// Bright while `active`, else dim while `available`, else dark.
    pub fn of(available: bool, active: bool) -> Self {
        if active {
            Self::Bright
        } else if available {
            Self::Dim
        } else {
            Self::Off
        }
    }

    /// The byte of a one-colour light.
    pub fn byte(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Dim => DIM,
            Self::Bright => BRIGHT,
        }
    }

    /// A colour pad's brightness, as a share of full.
    pub fn share(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Dim => DIM_SHARE,
            Self::Bright => 1.0,
        }
    }
}

/// CUE: with a track it cues (or, with SHIFT, goes back to the start);
/// it has no state of its own to show, so it is never bright.
pub fn cue(deck: &DeckFeedback) -> Level {
    Level::of(deck.loaded, false)
}

/// LOAD: loads the browser's track unless the app refuses it (a live
/// input deck, or a playing one with loads only on stopped decks). Loading
/// is no state, so it is never bright.
pub fn load(deck: &DeckFeedback) -> Level {
    Level::of(!deck.load_refused, false)
}

/// A hot cue pad (or remix slot button on a hot cue): with a track it sets
/// or plays the cue; bright when the cue is set.
pub fn hotcue(deck: &DeckFeedback, set: bool) -> Level {
    Level::of(deck.loaded, deck.loaded && set)
}

/// A hot cue pad with SHIFT held, where it deletes the cue: dim when there
/// is one to delete, dark when the slot is empty.
pub fn delete_hotcue(deck: &DeckFeedback, set: bool) -> Level {
    Level::of(deck.loaded && set, false)
}

/// A pad in the mode selector: pads 1–6 pick a mode (the current one
/// bright; pads 5 and 6, the first remix slot buttons, pick Freeze and
/// Move), pads 7–8 do nothing there.
pub fn selector(pad: usize, current: bool) -> Level {
    let picks = pad < crate::pad_modes::PadMode::ALL.len();
    Level::of(picks, picks && current)
}

/// A pad in beat jump, loops, freeze or move (`Some(bright)` when the mode gives
/// the pad a function): it needs a track; bright for the loop playing or
/// the slice held.
pub fn mode_pad(deck: &DeckFeedback, function: Option<bool>) -> Level {
    match function {
        Some(bright) => Level::of(deck.loaded, deck.loaded && bright),
        None => Level::Off,
    }
}

/// A channel's headphone CUE: dim with a track on its deck, bright while
/// it is on (with or without a track, so it can be switched off).
pub fn channel_cue(loaded: bool, on: bool) -> Level {
    Level::of(loaded, on)
}

/// Where a channel's CUE stands in the stem mode pulse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StemPulse {
    /// Its knobs are the mixer's: the light is steady.
    Steady,
    /// Its knobs may set the deck's stems, in the dim half of the pulse.
    Low,
    /// Its knobs may set the deck's stems, in the bright half of the pulse.
    High,
}

impl StemPulse {
    /// The pulse of a channel in stem mode (or not) at brightness `level`.
    pub fn of(stems: bool, level: f32) -> Self {
        match (stems, level >= 0.5) {
            (false, _) => Self::Steady,
            (true, false) => Self::Low,
            (true, true) => Self::High,
        }
    }
}

/// A channel's headphone CUE while its knobs may set the deck's stems
/// (latched with SHIFT + CUE, the pads showing stems, or the strip on
/// screen switched to STEM): it pulses. The bright half is always bright,
/// the other half is what the headphone cue alone would show but never
/// bright (dim with a track or while on, dark otherwise), so it is told
/// apart from a steady cue.
pub fn channel_cue_stems(loaded: bool, on: bool, pulse: StemPulse) -> Level {
    match pulse {
        StemPulse::Steady => channel_cue(loaded, on),
        StemPulse::High => Level::Bright,
        StemPulse::Low => Level::of(loaded || on, false),
    }
}

/// A channel's CUE while SHIFT is held, telling the mode of its knobs at a
/// glance: steady bright in stem mode, steady dim with a track (off
/// without) in mixer mode. Neither pulses and neither shows the headphone
/// cue, so the two never look alike.
pub fn channel_cue_mode(stem_mode: bool, loaded: bool) -> Level {
    if stem_mode {
        Level::Bright
    } else {
        Level::of(loaded, false)
    }
}

/// A channel's "loaded" light (no button): lit with a track, dark without.
pub fn loaded_light(loaded: bool) -> Level {
    if loaded { Level::Bright } else { Level::Off }
}

#[cfg(test)]
mod tests;
