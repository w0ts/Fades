//! The messages that bring a Launchpad's lights from what it shows to the
//! wanted frame, a few at a time.

use super::frame::{Frame, LEDS, LOGO, Led, LedMode};
use super::model::{Blink, Model};

/// The most messages one light takes (a flash: its static colour, then
/// the flashing one).
pub const LIGHT_MAX: usize = 2;

/// The sysex command to: flash a light (the Pro).
const SX_FLASH: u8 = 0x23;
/// The sysex command to: pulse a light (the Pro).
const SX_PULSE: u8 = 0x28;

/// What the Launchpad shows: each light known, or not (after a connect or
/// a mode switch it may show anything).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    led: [Option<Led>; LEDS],
}

impl Default for Shown {
    /// Every light unknown: the first diff sends them all.
    fn default() -> Self {
        Self { led: [None; LEDS] }
    }
}

impl Shown {
    /// The Launchpad shows `frame`, every light known.
    pub fn known(frame: &Frame) -> Self {
        Self {
            led: frame.led.map(Some),
        }
    }

    /// Every light unknown: the next diff sends them all (after a
    /// Programmer mode switch or a reconnect).
    pub fn forget(&mut self) {
        self.led = [None; LEDS];
    }

    /// Light `i` as shown; `None`: unknown.
    pub fn get(&self, i: usize) -> Option<Led> {
        self.led.get(i).copied().flatten()
    }
}

fn same(a: Option<Led>, b: Led) -> bool {
    a.is_some_and(|a| {
        a.mode == b.mode && a.color == b.color && (a.mode != LedMode::Flash || a.alt == b.alt)
    })
}

impl Model {
    /// The messages that bring the Launchpad from `shown` to `want` (a
    /// light that is the same sends nothing), at most `max_messages`;
    /// `shown` is updated for the lights sent only. A light is sent whole
    /// or not at all, in order: a later light never jumps over one that
    /// waits for room. The rest goes out in the next call. Lights go to
    /// `cable`, as whole MIDI messages, one per send.
    pub fn diff(&self, shown: &mut Shown, want: &Frame, max_messages: usize) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for (i, w) in want.led.iter().enumerate() {
            if same(shown.led[i], *w) || (i == LOGO && !self.logo) {
                continue;
            }
            let one = self.light(i, *w);
            if out.len() + one.len() > max_messages {
                break;
            }
            out.extend(one);
            shown.led[i] = Some(*w);
        }
        out
    }

    /// One colour message: channel 1 static, 2 flashing, 3 pulsing.
    fn put(&self, i: usize, channel: u8, color: u8) -> Vec<u8> {
        let status = if self.is_note(i) { 0x90 } else { 0xB0 };
        vec![status | channel, self.number(i), color]
    }

    /// The messages of light `w` at `i`. By sysex (the Pro): a flash is
    /// its static colour then `23h`, a pulse is off then `28h` (it pulses
    /// from dark, as the other models do).
    fn light(&self, i: usize, w: Led) -> Vec<Vec<u8>> {
        match w.mode {
            LedMode::Static => vec![self.put(i, 0, w.color)],
            LedMode::Flash if self.blink == Blink::Sysex => vec![
                self.put(i, 0, w.alt),
                self.sysex(&[SX_FLASH, self.number(i), w.color]),
            ],
            LedMode::Pulse if self.blink == Blink::Sysex => vec![
                self.put(i, 0, 0),
                self.sysex(&[SX_PULSE, self.number(i), w.color]),
            ],
            LedMode::Flash => vec![self.put(i, 0, w.alt), self.put(i, 1, w.color)],
            LedMode::Pulse => vec![self.put(i, 2, w.color)],
        }
    }
}
