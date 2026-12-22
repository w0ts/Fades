//! What the Session page's pads show.

use crate::live::types::BANK_PATTERNS;
use crate::lpx::frame::{Frame, Led, LedMode};

use super::{COLOR_CHAIN, COLOR_CUED, COLOR_FILLED, COLOR_PLAYING, Patterns};

impl Patterns {
    /// The 64 pads.
    pub fn frame(&self, f: &mut Frame) {
        for y in 0..8u8 {
            for x in 0..8u8 {
                *f.pad(usize::from(x), usize::from(y)) = self.led(self.pattern_of_pad(x, y));
            }
        }
    }

    fn led(&self, p: u8) -> Led {
        if self.playing == Some(p) {
            return Led {
                color: COLOR_PLAYING,
                alt: 0,
                mode: LedMode::Pulse,
            };
        }
        if self.cued == Some(p) {
            return Led {
                color: COLOR_CUED,
                alt: 0, // flashes with dark
                mode: LedMode::Flash,
            };
        }
        if self.in_chain(p) || self.in_build(p) {
            return Led::on(COLOR_CHAIN);
        }
        let bank = usize::from(p) / BANK_PATTERNS;
        let k = usize::from(p) % BANK_PATTERNS;
        if self.have & (1 << bank) != 0 && self.mask[bank] & (1 << k) != 0 {
            return Led::on(COLOR_FILLED);
        }
        Led::default()
    }
}
