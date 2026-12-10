//! The S4 MK2's pad modes. Each side has eight pad buttons: the four
//! colour pads (pads 1–4) and the four one-colour remix slot buttons
//! (pads 5–8).
//!
//! A side's SHIFT, pressed twice quickly ([`DoubleShift`]):
//!
//! - let go at once (a double tap): in hot cues + stems on a track with
//!   stems, flips the colour pads between hot cues 1–4 and 5–8 (their
//!   lights pulse slowly while they show 5–8, [`pulse`]); with all eight
//!   pads on hot cues, nothing; in beat jump or loops, back to hot cues
//!   1–4 with stems.
//! - held on the second press: opens the mode selector while SHIFT stays
//!   down. Pads 1–4 light in the first four modes' colours, pad 5 (the
//!   first remix slot button) stands for Freeze and pad 6 for Move, the
//!   current one bright, the others dim; pads 7–8 go dark. A pad picks its
//!   mode.
//!
//! The modes:
//!
//! 1. Hot cues + stems: hot cues on the colour pads, the deck's stems on
//!    pads 5–8 (without stems, the four hot cues the colour pads do not
//!    show).
//! 2. Hot cues: the colour pads show one bank, pads 5–8 the other.
//! 3. Beat jump: pad N jumps back and pad N + 4 forward by the same size,
//!    1, 2, 4 and 8 beats.
//! 4. Loops: the pads set loops of 1, 2, 4 and 8 beats, pads 5–8 of 1/4,
//!    1/2, 16 and 32; the pad of the loop playing leaves it.
//! 5. Freeze: the deck freezes and the eight pads play its eight slices,
//!    each while held (bright while held, dim otherwise). Leaving the mode
//!    leaves freeze.
//! 6. Move: pads 1–4 move the playhead (or the loop playing) back by 1/4,
//!    1/8, 1/16 and 1/32 beat, pads 5–8 forward by 1/32, 1/16, 1/8 and 1/4,
//!    one step a press; picked by pad 6 (the second remix slot button).
//!
//! The mode is the deck's pad mode in the app (`pad_modes::PadMode`), the
//! one the deck's own pad mode list shows: a pick here changes the list and
//! a pick there changes the pads here.
//!
//! A single SHIFT + pad deletes the hot cue the pad shows. Everything here
//! is pure: the driver passes the time.

use std::time::{Duration, Instant};

use crate::feedback::{DeckFeedback, loop_size_index};
use crate::pad_modes::ControllerPads;
use crate::s4mk3::colour;
use crate::{Action, StemPart};

/// The longest a tap of SHIFT is held, and the longest between the two
/// presses of a double tap or a tap and hold.
pub const DOUBLE_TAP: Duration = Duration::from_millis(300);
/// One slow pulse of the pads showing hot cues 5–8.
pub const PULSE_PERIOD: Duration = Duration::from_millis(1500);
/// How often the changing lights are worked out again.
pub const PULSE_STEP: Duration = Duration::from_millis(50);
/// The dimmest point of the pulse, as a share of full brightness.
pub const PULSE_LOW: f32 = 0.4;
/// Pad buttons on a side: the colour pads, then the remix slot buttons.
pub const PADS: usize = 8;
const COLOUR_PADS: usize = 4;

pub use crate::pad_modes::{JUMP_BEATS, LOOP_BEATS, PadMode};

impl PadMode {
    /// Its pad's colour in the selector, and the pads' colour in beat jump,
    /// loops, freeze and move. (The pads of Freeze and Move in the selector
    /// are one-colour remix slot buttons.)
    pub fn colour(self) -> u8 {
        match self {
            Self::HotcuesStems => colour::BLUE,
            Self::Hotcues => colour::PURPLE,
            Self::BeatJump => colour::YELLOW,
            Self::Loops => colour::GREEN,
            Self::Freeze => colour::CYAN,
            Self::Move => colour::ORANGE,
        }
    }
}

/// What the pads of one deck do: the mode and, in a hot cue mode, whether
/// the colour pads show hot cues 5–8.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeckPads {
    pub mode: PadMode,
    pub upper: bool,
}

impl DeckPads {
    /// After a double tap on a deck that has `stems`: the other bank while
    /// the remix buttons play the stems (the colour pads then reach only
    /// four hot cues); with all eight pads on hot cues, nothing (hot cues
    /// 1–4 back on the colour pads if they were flipped); hot cues 1–4 with
    /// stems from beat jump, loops, freeze and move.
    #[must_use]
    pub fn flipped(self, stems: bool) -> Self {
        if self.stems_on_remix(stems) {
            Self {
                upper: !self.upper,
                ..self
            }
        } else if self.mode.plays_hotcues() {
            Self {
                upper: false,
                ..self
            }
        } else {
            Self::default()
        }
    }

    /// After mode `mode` is picked in the selector: the same pads when it is
    /// the mode already, else the mode with hot cues 1–4.
    #[must_use]
    pub fn picked(self, mode: PadMode) -> Self {
        if mode == self.mode {
            self
        } else {
            Self { mode, upper: false }
        }
    }

    /// Whether pads 5–8 play the stems of a deck that has `stems`.
    pub fn stems_on_remix(self, stems: bool) -> bool {
        stems && self.mode == PadMode::HotcuesStems
    }

    /// Whether the colour pads pulse: they show hot cues 5–8.
    pub fn pulses(self) -> bool {
        self.upper && self.mode.plays_hotcues()
    }

    /// The hot cue slot pad `pad` plays, when it plays one: the colour pads
    /// show the bank, pads 5–8 (without stems) the other four.
    pub fn hotcue_slot(self, pad: usize, stems: bool) -> Option<usize> {
        let remix = pad >= COLOUR_PADS;
        if pad >= PADS || !self.mode.plays_hotcues() || (remix && self.stems_on_remix(stems)) {
            return None;
        }
        Some(if self.upper {
            (pad + COLOUR_PADS) % PADS
        } else {
            pad
        })
    }

    /// What pad `pad` (from 0; 4–7 the remix slot buttons) does on `deck`;
    /// `stems` when the deck has stems.
    pub fn action(self, deck: usize, pad: usize, stems: bool) -> Option<Action> {
        if pad >= PADS {
            return None;
        }
        Some(match self.mode {
            PadMode::HotcuesStems | PadMode::Hotcues => match self.hotcue_slot(pad, stems) {
                Some(slot) => Action::Hotcue { deck, slot },
                None => Action::Stem {
                    deck,
                    stem: pad - COLOUR_PADS,
                    part: StemPart::Mute,
                },
            },
            PadMode::BeatJump => ControllerPads::BeatJump.row()[pad].action(deck),
            PadMode::Loops => ControllerPads::Loops.row()[pad].action(deck),
            PadMode::Freeze => ControllerPads::Freeze.row()[pad].action(deck),
            PadMode::Move => ControllerPads::Move.row()[pad].action(deck),
        })
    }

    /// A pad's light in beat jump, loops or freeze: the mode's colour,
    /// bright for the loop playing or the slice held. `None` in the hot cue
    /// modes.
    pub fn light(self, pad: usize, deck: &DeckFeedback) -> Option<(u8, bool)> {
        let bright = match self.mode {
            PadMode::BeatJump | PadMode::Move => false,
            PadMode::Loops => {
                deck.loop_active && deck.loop_size == loop_size_index(*LOOP_BEATS.get(pad)?)
            }
            PadMode::Freeze => pad < PADS && deck.freeze_held & (1 << pad) != 0,
            PadMode::HotcuesStems | PadMode::Hotcues => return None,
        };
        Some((self.mode.colour(), bright))
    }
}

/// The light of pad `pad` in the selector: its mode's colour, bright for
/// `current`; pad 5 stands for Freeze, pad 6 for Move, pads 7–8 dark.
pub fn selector_light(pad: usize, current: PadMode) -> Option<(u8, bool)> {
    let mode = *PadMode::ALL.get(pad)?;
    Some((mode.colour(), mode == current))
}

/// The brightness of a pulsing pad `since` the pulse started, from
/// [`PULSE_LOW`] to full: full at the start, dimmest half a period later.
pub fn pulse(since: Duration) -> f32 {
    let phase = since.as_secs_f32() / PULSE_PERIOD.as_secs_f32();
    let wave = 0.5 + 0.5 * (std::f32::consts::TAU * phase).cos();
    PULSE_LOW + (1.0 - PULSE_LOW) * wave
}

/// What a release of SHIFT did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    /// A plain release.
    Nothing,
    /// The second of two quick taps: flip the pads.
    Flip,
    /// The end of the hold that kept the selector open.
    CloseSelector,
}

/// One side's SHIFT, watched for a double tap and for a tap and hold: a
/// first tap let go within [`DOUBLE_TAP`], then a second press within
/// [`DOUBLE_TAP`] of that release. Let go within [`DOUBLE_TAP`], the second
/// press is a double tap; held longer, it opens the selector until SHIFT
/// is let go. A press with another control pressed during it is SHIFT, not
/// a tap.
#[derive(Debug, Clone, Copy, Default)]
pub struct DoubleShift {
    pressed_at: Option<Instant>,
    /// This press came quickly after a tap.
    second: bool,
    /// SHIFT was used as SHIFT during this press.
    used: bool,
    open: bool,
    /// The release of the last tap that may start a pair.
    tapped_at: Option<Instant>,
}

impl DoubleShift {
    pub fn press(&mut self, now: Instant) {
        self.second = self
            .tapped_at
            .take()
            .is_some_and(|at| now.saturating_duration_since(at) <= DOUBLE_TAP);
        self.pressed_at = Some(now);
        self.used = false;
        self.open = false;
    }

    /// Another control was pressed while SHIFT was held (not counting the
    /// pads picking a mode in the open selector).
    pub fn used(&mut self) {
        if self.pressed_at.is_some() && !self.open {
            self.used = true;
        }
    }

    /// A second press opens the selector at once (a quick release still
    /// flips the pads). Whether it is open.
    pub fn hold(&mut self) -> bool {
        if self.pressed_at.is_some() && self.second && !self.used {
            self.open = true;
        }
        self.open
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// A second press is held and may open the selector at any moment.
    pub fn waiting(&self) -> bool {
        self.pressed_at.is_some() && self.second && !self.used && !self.open
    }

    /// SHIFT let go at `now`.
    pub fn release(&mut self, now: Instant) -> Release {
        let Some(pressed) = self.pressed_at.take() else {
            return Release::Nothing;
        };
        let second = std::mem::take(&mut self.second);
        let was_open = std::mem::take(&mut self.open);
        let short = !self.used && now.saturating_duration_since(pressed) <= DOUBLE_TAP;
        if was_open && !(second && short) {
            return Release::CloseSelector;
        }
        if !short {
            return Release::Nothing;
        }
        if second {
            return Release::Flip;
        }
        self.tapped_at = Some(now);
        Release::Nothing
    }
}

/// Pad buttons by their control name on a side: "Pads.N" are 0–3,
/// "Remix.N" 4–7.
pub fn pad_of(control: &str) -> Option<usize> {
    let (first, number) = if let Some(n) = control.strip_prefix("Pads.") {
        (0, n)
    } else {
        (COLOUR_PADS, control.strip_prefix("Remix.")?)
    };
    let n = number.parse::<usize>().ok()?.checked_sub(1)?;
    (n < COLOUR_PADS).then_some(first + n)
}

/// The control name of pad `pad` on a side.
pub fn pad_name(pad: usize) -> String {
    if pad < COLOUR_PADS {
        format!("Pads.{}", pad + 1)
    } else {
        format!("Remix.{}", pad - COLOUR_PADS + 1)
    }
}

#[cfg(test)]
mod tests;
