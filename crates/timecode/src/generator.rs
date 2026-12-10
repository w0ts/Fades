// SPDX-License-Identifier: GPL-3.0-only
//
// Copyright (C) 2026 Mark Hills <mark@xwax.org>
//
// This file is part of "xwax".
//
// "xwax" is free software; you can redistribute it and/or modify it
// under the terms of the GNU General Public License, version 3 as
// published by the Free Software Foundation.
//
// "xwax" is distributed in the hope that it will be useful, but
// WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU
// General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program; if not, see <https://www.gnu.org/licenses/>.
//
// Modified 2026-12-06 for Fades: the signal of xwax 1.10
// `mktimecode.c`, ported to Rust as a library function for tests. It
// takes any definition (seed, taps, length and the reading flags) and a
// position in cycles, so the record can be played at any speed and in
// either direction, and the depth of the modulation can be set. These
// changes are under the same licence (GPL-3.0-only).

//! A synthetic timecode signal: two tones in quadrature, the peaks
//! amplitude-modulated by the bits of the shift register.

use std::f64::consts::TAU;

use crate::format::{Definition, Format, fwd};

/// Peak level of each tone, relative to full scale.
const AMPLITUDE: f64 = 0.5;

/// The bits of a stretch of a format's timecode, ready to render.
#[derive(Debug, Clone)]
pub struct Generator {
    def: &'static Definition,
    first_cycle: u32,
    /// The bit of each cycle from `first_cycle`.
    bits: Vec<bool>,
    /// How much a 0 bit lowers the peak.
    depth: f64,
    /// Only the read half of the primary tone is modulated.
    one_half: bool,
}

/// The reference signal's depth: a 0 bit's peak is three quarters of a 1.
const DEPTH: f64 = 0.25;

impl Generator {
    /// The signal of `format` from cycle `first_cycle` to `last_cycle`
    /// (inclusive).
    pub fn new(format: Format, first_cycle: u32, last_cycle: u32) -> Self {
        let def = format.definition();
        assert!(first_cycle <= last_cycle && last_cycle < def.length);
        let mut code = def.seed;
        for _ in 0..first_cycle {
            code = fwd(code, def);
        }
        let bits = (first_cycle..=last_cycle)
            .map(|_| {
                let bit = code & 0x1 == 1;
                code = fwd(code, def);
                bit
            })
            .collect();
        Generator {
            def,
            first_cycle,
            bits,
            depth: DEPTH,
            one_half: false,
        }
    }

    /// The same signal with the peak of a 0 bit lowered by `depth` (a
    /// share of the peak, 0 to 1) instead of a quarter: real records and
    /// signal paths show less depth than the reference signal.
    #[must_use]
    pub fn with_depth(mut self, depth: f64) -> Self {
        self.depth = depth.clamp(0.0, 1.0);
        self
    }

    /// The same signal with only the half of the primary tone the
    /// definition reads carrying the bits (the other half and the
    /// secondary tone at full level): an inverted input then reads no bits
    /// unless the decoder knows it is inverted.
    #[must_use]
    pub fn with_one_half(mut self) -> Self {
        self.one_half = true;
        self
    }

    /// The first and last cycle this generator can render.
    pub fn range(&self) -> (u32, u32) {
        (
            self.first_cycle,
            self.first_cycle + self.bits.len() as u32 - 1,
        )
    }

    /// The (left, right) frame with the needle at `position` cycles.
    /// Outside the range, silence.
    pub fn frame(&self, position: f64) -> (f32, f32) {
        let cycle = position.floor();
        let index = cycle - f64::from(self.first_cycle);
        if index < 0.0 || index >= self.bits.len() as f64 {
            return (0.0, 0.0);
        }
        let angle = position * TAU;
        let (sin, cos) = angle.sin_cos();

        // Modulate the waveform according to the bitstream: a 0 lowers
        // both peaks of the cycle by the depth (a quarter by default).
        let modulate = if self.bits[index as usize] {
            1.0
        } else {
            1.0 - (1.0 - cos) * self.depth
        };
        let (primary, secondary) = if self.one_half {
            let read = (sin < 0.0) == self.def.negative_polarity();
            (if read { sin * modulate } else { sin }, 1.0)
        } else {
            (sin * modulate, modulate)
        };
        let primary = primary * AMPLITUDE;
        let secondary = if self.def.phase_270() { cos } else { -cos } * secondary * AMPLITUDE;
        let (left, right) = if self.def.left_primary() {
            (primary, secondary)
        } else {
            (secondary, primary)
        };
        (left as f32, right as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_follow_the_shift_register() {
        let g = Generator::new(Format::Serato2A, 0, 40);
        let def = Format::Serato2A.definition();
        // The first `bits` bits are the seed, least significant first.
        for n in 0..def.bits as usize {
            assert_eq!(g.bits[n], (def.seed >> n) & 1 == 1);
        }
        let later = Generator::new(Format::Serato2A, 10, 40);
        assert_eq!(later.bits[..], g.bits[10..]);
        assert_eq!(later.range(), (10, 40));
    }

    #[test]
    fn a_zero_bit_lowers_the_peak() {
        let g = Generator::new(Format::Serato2A, 0, 40);
        let one = g.bits.iter().position(|&b| b).unwrap();
        let zero = g.bits.iter().position(|&b| !b).unwrap();
        // The primary (right) tone peaks a quarter into the cycle.
        let (_, peak_one) = g.frame(one as f64 + 0.25);
        let (_, peak_zero) = g.frame(zero as f64 + 0.25);
        assert!((peak_one - 0.5).abs() < 1e-6);
        assert!((peak_zero - 0.375).abs() < 1e-6);
    }

    #[test]
    fn channels_follow_the_flags() {
        // Left primary and 270 degrees: the left tone leads with the sine.
        let g = Generator::new(Format::TraktorA, 0, 40);
        let (l, r) = g.frame(0.25);
        assert!(l > 0.3 && r.abs() < 1e-6);
        let (l, r) = g.frame(0.0);
        assert!(l.abs() < 1e-6 && r > 0.3);
        // Right primary and 90 degrees.
        let g = Generator::new(Format::Serato2A, 0, 40);
        let (l, r) = g.frame(0.0);
        assert!(l < -0.3 && r.abs() < 1e-6);
        assert_eq!(g.frame(-1.0), (0.0, 0.0));
        assert_eq!(g.frame(41.0), (0.0, 0.0));
    }
}
