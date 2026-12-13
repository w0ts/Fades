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
// IMPORTANT
//
// This open source license comes with certain obligations.  In
// particular, it does not permit the copying of this code into
// proprietary software. This requires a separate license.
//
// If you wish to incorporate timecode functionality into software
// which is not compatible with this license, contact the author for
// information.
//
// Modified 2026-12-06 for Fades: the decoder of xwax 1.10
// `timecoder.c`/`timecoder.h`, ported to Rust, with float input, block
// processing and an output snapshot. The scope display and the
// definition cycling are left out. These changes are under the same
// licence (GPL-3.0-only).
//
// Modified 2026-12-06 for Fades: the peak is read where the secondary
// tone crosses its zero, interpolated between samples; both halves of the
// primary tone are read, so an inverted input is detected; an optional
// upsampling front end. These changes are under the same licence
// (GPL-3.0-only).

//! The decoder: zero crossings of the two tones give the direction and the
//! pitch, the peaks of the primary tone give the bits, and the bits, once
//! verified against the shift register, give the absolute position.

use std::sync::Arc;

use crate::format::{Definition, SWITCH_PHASE, SWITCH_POLARITY, SWITCH_PRIMARY, fwd, rev};
use crate::lut::Table;
use crate::offset::Offset;
use crate::pitch::Pitch;
use crate::upsample::{MAX_FACTOR, Upsample, Upsampler};

const ZERO_THRESHOLD: i32 = 128 << 16;

/// Time constant of the zero (rumble) filter, in seconds.
const ZERO_RC: f64 = 0.001;

/// Peaks averaged into the reference level, in wave cycles.
const REF_PEAKS_AVG: i32 = 48;

/// The number of correct bits which come in before the timecode is
/// declared valid. Set this too low, and risk the record skipping around
/// (often to blank areas of track) during scratching.
pub const VALID_BITS: u32 = 24;

/// Full scale of the decoder's integer samples (32-bit signed).
const FULL_SCALE: f64 = 2_147_483_648.0;

/// Reference speed of a record at 33 1/3 rpm.
pub const SPEED_33: f64 = 1.0;
/// Reference speed of a record at 45 rpm (45 / 33 1/3).
pub const SPEED_45: f64 = 1.35;

/// How the decoder reads its input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    /// Sample rate of the input, in Hz.
    pub sample_rate: u32,
    /// Reference speed: [`SPEED_33`] or [`SPEED_45`]. The pitch is given
    /// relative to it.
    pub speed: f64,
    /// The input comes from a phono stage without gain (about 36 dB
    /// quieter): lowers the zero-crossing threshold.
    pub phono: bool,
    /// The signal path inverts both channels (the bits are then on the
    /// other half of the primary tone). `None` detects it: both halves are
    /// read and the position comes from whichever one is locked.
    pub invert: Option<bool>,
    /// Read the peak at the interpolated moment the secondary tone
    /// crosses its zero (the default), not at the first sample after it.
    pub interpolate: bool,
    /// Raise the input's rate first.
    pub upsample: Upsample,
}

impl Config {
    /// Line level, 33 1/3 rpm, at `sample_rate`; the polarity detected,
    /// the peaks interpolated, no upsampling.
    pub fn new(sample_rate: u32) -> Self {
        Config {
            sample_rate,
            speed: SPEED_33,
            phono: false,
            invert: None,
            interpolate: true,
            upsample: Upsample::Off,
        }
    }
}

/// An absolute position read from the record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// The position in cycles from the start of the timecode. It is the
    /// table's index of the last `bits` bits read, so when playing forward
    /// it trails the needle by `bits - 1` cycles.
    pub cycle: u32,
    /// `cycle` in seconds at the reference speed.
    pub seconds: f64,
    /// Seconds since that position was read (the position now is about
    /// `seconds + pitch * speed * age`).
    pub age: f64,
    /// The position is past the definition's last safe value (the label is
    /// near).
    pub past_safe: bool,
}

/// What the decoder knows after a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Output {
    /// Speed relative to the reference speed: 1.0 is normal play, negative
    /// is backward.
    pub pitch: f64,
    /// The record turns forward.
    pub forwards: bool,
    /// The absolute position, once enough bits have been verified and they
    /// are on the record. `Some` is the lock indicator.
    pub position: Option<Position>,
    /// Consecutive bits that matched the shift register.
    pub valid_bits: u32,
    /// The reference peak level of the primary tone, relative to full scale
    /// (starts high, settles on the signal within about a hundred cycles).
    pub level: f64,
    /// Seconds since the last bit was read (large when there is no signal).
    pub since_last_bit: f64,
    /// The bits are read as from an inverted input (set, or detected).
    pub inverted: bool,
}

/// State of one tone's zero-crossing detector.
#[derive(Debug, Clone, Copy, Default)]
struct Channel {
    /// The wave is in the positive part of its cycle.
    positive: bool,
    /// The wave swapped polarity on this sample.
    swapped: bool,
    zero: i32,
}

impl Channel {
    /// Updates the channel with the sample `v`: an axis is crossed when the
    /// sample leaves the zero estimate by more than `threshold`.
    fn detect_zero_crossing(&mut self, v: i32, alpha: f64, threshold: i32) {
        self.swapped = false;
        let (v64, zero, threshold) = (i64::from(v), i64::from(self.zero), i64::from(threshold));
        if v64 > zero + threshold && !self.positive {
            self.swapped = true;
            self.positive = true;
        } else if v64 < zero - threshold && self.positive {
            self.swapped = true;
            self.positive = false;
        }
        let zero = f64::from(self.zero);
        self.zero = (zero + alpha * (f64::from(v) - zero)) as i32;
    }
}

/// The bits read off one half of the primary tone, checked against the
/// shift register.
#[derive(Debug, Clone, Copy)]
struct Reader {
    ref_level: i32,
    /// The actual bits from the record, in the order they are placed on
    /// the vinyl regardless of direction.
    bitstream: u32,
    /// The corrected timecode.
    timecode: u32,
    /// Number of successful error checks.
    valid_counter: u32,
}

impl Reader {
    fn new() -> Self {
        Reader {
            ref_level: i32::MAX,
            bitstream: 0,
            timecode: 0,
            valid_counter: 0,
        }
    }

    fn locked(&self) -> bool {
        self.valid_counter > VALID_BITS
    }

    /// Adds the bit of the peak `m` to the bitstream and checks it against
    /// what the shift register predicts.
    fn read(&mut self, m: i32, forwards: bool, def: &Definition) {
        let b = u32::from(m > self.ref_level);

        if forwards {
            self.timecode = fwd(self.timecode, def);
            self.bitstream = (self.bitstream >> 1) + (b << (def.bits - 1));
        } else {
            self.timecode = rev(self.timecode, def);
            self.bitstream = ((self.bitstream << 1) & def.mask()) + b;
        }

        if self.timecode == self.bitstream {
            self.valid_counter = self.valid_counter.saturating_add(1);
        } else {
            self.timecode = self.bitstream;
            self.valid_counter = 0;
        }

        // Adjust the reference level based on this new peak.
        self.ref_level -= self.ref_level / REF_PEAKS_AVG;
        self.ref_level += m / REF_PEAKS_AVG;
    }
}

/// The value at `x` (0 to 3) of the cubic through `y` at 0, 1, 2 and 3.
fn cubic(y: [f64; 4], x: f64) -> f64 {
    // The distances from the four points.
    let [d0, d1, d2, d3] = [x, x - 1.0, x - 2.0, x - 3.0];
    -y[0] * d1 * d2 * d3 / 6.0 + y[1] * d0 * d2 * d3 / 2.0 - y[2] * d0 * d1 * d3 / 2.0
        + y[3] * d0 * d1 * d2 / 6.0
}

/// Where between the samples `before` and `after` (0 to 1) a line
/// through them crosses `zero`; 0 when they are on the same side (the
/// threshold held the crossing back).
fn crossing(before: i32, after: i32, zero: i32) -> f64 {
    let (from, to) = (
        f64::from(before) - f64::from(zero),
        f64::from(after) - f64::from(zero),
    );
    // On opposite sides, so `from - to` is not zero.
    if (from < 0.0) == (to < 0.0) {
        0.0
    } else {
        (from / (from - to)).clamp(0.0, 1.0)
    }
}

/// Converts a float sample (-1..1) to the decoder's 32-bit range.
fn to_fixed(sample: f32) -> i32 {
    (f64::from(sample) * FULL_SCALE) as i32
}

/// A timecode decoder for one stereo input. `process` does not allocate,
/// lock or do I/O.
#[derive(Debug)]
pub struct Timecoder {
    table: Arc<Table>,
    def: &'static Definition,
    speed: f64,
    dt: f64,
    zero_alpha: f64,
    threshold: i32,
    interpolate: bool,
    forwards: bool,
    primary: Channel,
    secondary: Channel,
    pitch: Pitch,
    /// The reader of the half the definition names, then of the other half
    /// (an inverted input).
    readers: [Reader; 2],
    /// The reader whose bits count.
    active: usize,
    /// Both readers run and the one that is locked counts.
    detect: bool,
    /// The primary tone's last three samples, oldest first.
    history: [i32; 3],
    /// The secondary tone's last sample.
    secondary_before: i32,
    /// A crossing seen on the last sample: where it was between the two
    /// samples before this one, and which reader reads it.
    pending: Option<(f64, usize)>,
    /// Samples since a bit was read.
    timecode_ticker: u32,
    upsamplers: [Upsampler; 2],
    /// The reading of a timecode whose bits ride on an offset (added for
    /// Fades); the fields above then stay unused.
    offset: Option<Offset>,
}

impl Timecoder {
    /// A decoder of `table`'s format.
    pub fn new(table: Arc<Table>, config: Config) -> Self {
        assert!(config.sample_rate > 0, "sample rate must be positive");
        assert!(config.speed > 0.0, "speed must be positive");
        let def = table.definition();
        let factor = config.upsample.factor();
        let dt = 1.0 / (f64::from(config.sample_rate) * factor as f64);
        let threshold = if config.phono {
            ZERO_THRESHOLD >> 5 // approx -36dB
        } else {
            ZERO_THRESHOLD
        };
        Timecoder {
            table,
            def,
            speed: config.speed,
            dt,
            zero_alpha: dt / (ZERO_RC + dt),
            threshold,
            interpolate: config.interpolate,
            forwards: true,
            primary: Channel::default(),
            secondary: Channel::default(),
            pitch: Pitch::scaled(dt, factor as f64),
            readers: [Reader::new(); 2],
            active: usize::from(config.invert == Some(true)),
            detect: config.invert.is_none(),
            history: [0; 3],
            secondary_before: 0,
            pending: None,
            timecode_ticker: 0,
            upsamplers: [
                Upsampler::new(config.upsample),
                Upsampler::new(config.upsample),
            ],
            offset: def.offset().then(|| {
                Offset::new(
                    dt,
                    factor as f64,
                    def.resolution,
                    config.phono,
                    config.invert,
                )
            }),
        }
    }

    /// The definition this decoder reads.
    pub fn definition(&self) -> &'static Definition {
        self.def
    }

    /// Decodes a block of the left and right channels (the shorter one sets
    /// the length) and returns the state after it.
    pub fn process(&mut self, left: &[f32], right: &[f32]) -> Output {
        debug_assert_eq!(left.len(), right.len());
        for (&l, &r) in left.iter().zip(right) {
            self.submit(l, r);
        }
        self.output()
    }

    /// Decodes a block of interleaved stereo frames (left, right, ...).
    pub fn process_interleaved(&mut self, frames: &[f32]) -> Output {
        debug_assert_eq!(frames.len() % 2, 0);
        for &[left, right] in frames.as_chunks::<2>().0 {
            self.submit(left, right);
        }
        self.output()
    }

    /// The state now.
    pub fn output(&self) -> Output {
        if let Some(offset) = &self.offset {
            return Output {
                pitch: self.pitch(),
                forwards: offset.forwards,
                position: self.position(),
                valid_bits: offset.readers[offset.active].valid_counter,
                level: offset.amplitude(),
                since_last_bit: f64::from(offset.ticker) * self.dt,
                inverted: offset.active == 1,
            };
        }
        let reader = &self.readers[self.active];
        Output {
            pitch: self.pitch(),
            forwards: self.forwards,
            position: self.position(),
            valid_bits: reader.valid_counter,
            level: f64::from(reader.ref_level) * 2.0 / FULL_SCALE,
            since_last_bit: f64::from(self.timecode_ticker) * self.dt,
            inverted: self.active == 1,
        }
    }

    /// The pitch relative to the reference speed.
    pub fn pitch(&self) -> f64 {
        let pitch = self.offset.as_ref().map_or(&self.pitch, |o| &o.pitch);
        pitch.current() / self.speed
    }

    /// The last known position, if enough bits have been verified and the
    /// value is on the record.
    pub fn position(&self) -> Option<Position> {
        let (cycle, ticker) = if let Some(offset) = &self.offset {
            (offset.position(&self.table)?, offset.ticker)
        } else {
            let reader = &self.readers[self.active];
            if !reader.locked() {
                return None;
            }
            (self.table.lookup(reader.bitstream)?, self.timecode_ticker)
        };
        Some(Position {
            cycle,
            seconds: f64::from(cycle) / f64::from(self.def.resolution),
            age: f64::from(ticker) * self.dt,
            past_safe: cycle > self.def.safe,
        })
    }

    /// One stereo frame, through the upsamplers when they are on.
    fn submit(&mut self, left: f32, right: f32) {
        let factor = self.upsamplers[0].factor();
        if factor == 1 {
            self.submit_one(left, right);
            return;
        }
        let (mut l, mut r) = ([0.0; MAX_FACTOR], [0.0; MAX_FACTOR]);
        self.upsamplers[0].push(left, &mut l);
        self.upsamplers[1].push(right, &mut r);
        for (&l, &r) in l.iter().zip(&r).take(factor) {
            self.submit_one(l, r);
        }
    }

    /// One frame at the decoder's rate, to the reading of its format.
    fn submit_one(&mut self, left: f32, right: f32) {
        match &mut self.offset {
            Some(offset) => offset.sample(left, right),
            None => self.submit_fixed(to_fixed(left), to_fixed(right)),
        }
    }

    fn submit_fixed(&mut self, left: i32, right: i32) {
        if self.def.flags & SWITCH_PRIMARY != 0 {
            self.process_sample(left, right);
        } else {
            self.process_sample(right, left);
        }
    }

    /// One sample of each tone, in the full range of a 32-bit signed int.
    fn process_sample(&mut self, primary: i32, secondary: i32) {
        let secondary_zero = self.secondary.zero;
        self.primary
            .detect_zero_crossing(primary, self.zero_alpha, self.threshold);
        self.secondary
            .detect_zero_crossing(secondary, self.zero_alpha, self.threshold);

        let swapped = self.primary.swapped || self.secondary.swapped;

        // If an axis has been crossed, the direction of the crossing gives
        // the direction of the record.
        if swapped {
            let mut forwards = if self.primary.swapped {
                self.primary.positive != self.secondary.positive
            } else {
                self.primary.positive == self.secondary.positive
            };
            if self.def.flags & SWITCH_PHASE != 0 {
                forwards = !forwards;
            }
            if forwards != self.forwards {
                self.forwards = forwards;
                for reader in &mut self.readers {
                    reader.valid_counter = 0;
                }
            }
        }

        // Any crossing registers movement in the pitch filter.
        if swapped {
            let dx = 1.0 / f64::from(self.def.resolution) / 4.0;
            self.pitch.observe(if self.forwards { dx } else { -dx });
        } else {
            self.pitch.observe(0.0);
        }

        // A crossing seen one sample ago: the primary's value at that
        // moment, from the samples on both sides of it.
        if let Some((at, reader)) = self.pending.take() {
            let [a, b, c] = self.history.map(f64::from);
            let peak = cubic([a, b, c, f64::from(primary)], 1.0 + at);
            let m = ((peak - f64::from(self.primary.zero)) / 2.0).abs();
            self.read_bit(reader, m as i32);
        }

        // A crossing of the secondary tone: read a bit off the primary's
        // peak, by the reader of the half the primary is in.
        if self.secondary.swapped {
            let named_half = self.def.flags & SWITCH_POLARITY == 0;
            let reader = usize::from(self.primary.positive != named_half);
            if self.detect || reader == self.active {
                if self.interpolate {
                    let at = crossing(self.secondary_before, secondary, secondary_zero);
                    self.pending = Some((at, reader));
                } else {
                    // scale to avoid clipping
                    let m = (primary / 2 - self.primary.zero / 2).abs();
                    self.read_bit(reader, m);
                }
            }
        }

        self.history = [self.history[1], self.history[2], primary];
        self.secondary_before = secondary;
        self.timecode_ticker = self.timecode_ticker.saturating_add(1);
    }

    /// One bit for `reader`. While detecting, the position comes from
    /// whichever reader is locked: when the kept one is not and the other
    /// is, the other takes over. Both halves carry the same bits, so this
    /// also bridges the moments one half misreads (measured on a real
    /// record: 98 % locked, against 92 and 96 % for each half alone).
    fn read_bit(&mut self, reader: usize, m: i32) {
        self.readers[reader].read(m, self.forwards, self.def);
        // Take note of the last time a bit was read.
        self.timecode_ticker = 0;
        if self.detect
            && !self.readers[self.active].locked()
            && self.readers[1 - self.active].locked()
        {
            self.active = 1 - self.active;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_samples_map_to_the_full_integer_range() {
        assert_eq!(to_fixed(0.0), 0);
        assert_eq!(to_fixed(0.5), 1 << 30);
        assert_eq!(to_fixed(-1.0), i32::MIN);
        assert_eq!(to_fixed(1.0), i32::MAX); // saturates
        assert_eq!(to_fixed(1.0 / 32768.0), 1 << 16);
    }

    #[test]
    fn crossings_need_the_threshold() {
        let mut ch = Channel::default();
        ch.detect_zero_crossing(ZERO_THRESHOLD, 0.0, ZERO_THRESHOLD);
        assert!(!ch.swapped && !ch.positive);
        ch.detect_zero_crossing(ZERO_THRESHOLD + 1, 0.0, ZERO_THRESHOLD);
        assert!(ch.swapped && ch.positive);
        ch.detect_zero_crossing(ZERO_THRESHOLD * 4, 0.0, ZERO_THRESHOLD);
        assert!(!ch.swapped && ch.positive);
        ch.detect_zero_crossing(-ZERO_THRESHOLD - 1, 0.0, ZERO_THRESHOLD);
        assert!(ch.swapped && !ch.positive);
    }

    #[test]
    fn the_zero_follows_an_offset() {
        let mut ch = Channel::default();
        let alpha = 1.0 / 48.0;
        for _ in 0..2000 {
            ch.detect_zero_crossing(1 << 28, alpha, ZERO_THRESHOLD);
        }
        assert!((ch.zero - (1 << 28)).abs() < 64, "{}", ch.zero);
    }

    #[test]
    fn the_cubic_passes_its_points_and_follows_a_sine() {
        let y = [1.0, -2.0, 0.5, 3.0];
        for (i, &v) in y.iter().enumerate() {
            assert!((cubic(y, i as f64) - v).abs() < 1e-12);
        }
        // A sine at 15 samples per cycle, read between samples 1 and 2.
        let w = std::f64::consts::TAU / 15.0;
        let s = [0.0, 1.0, 2.0, 3.0].map(|n: f64| (w * n + 0.3).sin());
        let got = cubic(s, 1.4);
        assert!((got - (w * 1.4 + 0.3).sin()).abs() < 1e-3, "{got}");
    }

    #[test]
    fn the_crossing_is_found_between_the_samples() {
        assert!((crossing(-100, 300, 0) - 0.25).abs() < 1e-12);
        assert!((crossing(300, -100, 0) - 0.75).abs() < 1e-12);
        assert!((crossing(50, 150, 100) - 0.5).abs() < 1e-12);
        assert_eq!(crossing(10, 20, 0), 0.0, "same side");
    }

    #[test]
    fn silence_has_no_position() {
        let table = Arc::new(Table::build(crate::Format::MixvibesV2));
        let mut tc = Timecoder::new(table, Config::new(48_000));
        let silence = vec![0.0; 4800];
        let out = tc.process(&silence, &silence);
        assert_eq!(out.position, None);
        assert_eq!(out.pitch, 0.0);
        assert!(out.since_last_bit >= 0.099);
    }
}
