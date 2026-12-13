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
use crate::long_code;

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
    /// An offset timecode: the high-passed level at the start of each
    /// cycle's bit (see `frame`).
    edges: Vec<f64>,
}

/// The reference signal's depth: a 0 bit's peak is three quarters of a 1.
const DEPTH: f64 = 0.25;

/// An offset timecode's level, as a share of the tones' peak, per unit of
/// depth: at the reference depth the level steps by 0.6 of the peak, as on
/// a real record through a phono stage.
const OFFSET_PER_DEPTH: f64 = 1.2;
/// How fast the phono stage lets a level step decay, in cycles.
const OFFSET_DECAY_CYCLES: f64 = 6.0;
/// Where in its cycle a bit of an offset timecode starts, as a share of the
/// cycle (the bits change near the right tone's rising zero crossing).
const OFFSET_EDGE: f64 = 0.75;

impl Generator {
    /// The signal of `format` from cycle `first_cycle` to `last_cycle`
    /// (inclusive).
    pub fn new(format: Format, first_cycle: u32, last_cycle: u32) -> Self {
        let def = format.definition();
        assert!(first_cycle <= last_cycle && last_cycle < def.length);
        if def.offset() {
            return Self::offset(def, first_cycle, last_cycle);
        }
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
            edges: Vec::new(),
        }
    }

    /// An offset timecode's generator: the bits of the 110-bit register.
    fn offset(def: &'static Definition, first_cycle: u32, last_cycle: u32) -> Self {
        let mut state = def.long_seed;
        for _ in 0..first_cycle {
            state = long_code::fwd(state);
        }
        let bits: Vec<bool> = (first_cycle..=last_cycle)
            .map(|_| {
                let bit = state & 1 == 1;
                state = long_code::fwd(state);
                bit
            })
            .collect();
        // Through the high-pass, each change of level adds a step that then
        // decays; the level at each bit's start sums them.
        let fall = (-1.0 / OFFSET_DECAY_CYCLES).exp();
        let mut level = 0.0;
        let edges = bits
            .iter()
            .enumerate()
            .map(|(n, &bit)| {
                let step = match n.checked_sub(1).map(|m| bits[m]) {
                    Some(before) if before != bit => {
                        if bit {
                            2.0
                        } else {
                            -2.0
                        }
                    }
                    _ => 0.0,
                };
                level = level * fall + step;
                level
            })
            .collect();
        Generator {
            def,
            first_cycle,
            bits,
            depth: DEPTH,
            one_half: false,
            edges,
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
        if self.def.offset() {
            return self.offset_frame(position);
        }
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

    /// An offset timecode's frame: two tones in quadrature, the right one
    /// leading, both raised or lowered by the high-passed level of the bit.
    fn offset_frame(&self, position: f64) -> (f32, f32) {
        // A bit's cycle starts at `OFFSET_EDGE` of the cycle before.
        let shifted = position + 1.0 - OFFSET_EDGE;
        let index = shifted.floor() - f64::from(self.first_cycle);
        if index < 0.0 || index >= self.bits.len() as f64 {
            return (0.0, 0.0);
        }
        let since_edge = shifted - shifted.floor();
        let half_step = self.depth * OFFSET_PER_DEPTH;
        let offset =
            self.edges[index as usize] * half_step * (-since_edge / OFFSET_DECAY_CYCLES).exp();
        let (sin, cos) = (position * TAU).sin_cos();
        (
            ((sin + offset) * AMPLITUDE) as f32,
            ((cos + offset) * AMPLITUDE) as f32,
        )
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
    fn an_offset_timecode_steps_both_tones_at_each_change_of_bit() {
        let g = Generator::new(Format::TraktorMk2A, 0, 300);
        let change = (1..g.bits.len())
            .find(|&n| g.bits[n] != g.bits[n - 1])
            .unwrap();
        // Just before and after the change's edge, the tones barely move
        // and the common level jumps by the step (0.6 of the peak).
        let edge = change as f64 - 1.0 + OFFSET_EDGE;
        let (l0, r0) = g.frame(edge - 1e-6);
        let (l1, r1) = g.frame(edge + 1e-6);
        let jump = if g.bits[change] { 0.3 } else { -0.3 };
        assert!((f64::from(l1 - l0) - jump).abs() < 1e-3, "{l0} {l1}");
        assert!((f64::from(r1 - r0) - jump).abs() < 1e-3, "{r0} {r1}");
        // The difference of the channels carries no offset.
        for n in 0..1000 {
            let p = 50.0 + f64::from(n) * 0.013;
            let (l, r) = g.frame(p);
            let (sin, cos) = (p * TAU).sin_cos();
            assert!((f64::from(l - r) - (sin - cos) * AMPLITUDE).abs() < 1e-5);
        }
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
