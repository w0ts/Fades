// SPDX-License-Identifier: GPL-3.0-only
//
// Part of the timecode crate (see lib.rs), written for Fades: GPL-3.0-only
// like the rest of the crate.

//! The reading of a timecode whose bits ride on an offset common to both
//! tones: one level, high or low, per cycle. A phono stage passes only the
//! changes of level, as steps that then decay.
//!
//! - The difference of the channels cancels the offset: a clean tone whose
//!   zero crossings, two per cycle, give the pitch.
//! - Their mean is the offset plus a tone 90 degrees from the difference: at
//!   each crossing it is a peak, high or low. Against its two neighbours it
//!   tells which way the record turns.
//! - The mean of the two crossings inside one bit's cycle cancels the tone
//!   and leaves the level; a rise or fall past a threshold (half the steps
//!   seen lately) flips the bit.

use std::f64::consts::SQRT_2;

use crate::long_code::{BITS, fwd, rev};
use crate::lut::Table;
use crate::pitch::Pitch;

/// Time constant of each channel's DC tracker, in seconds.
const DC_RC: f64 = 0.05;
/// Time constant of the envelope's fall, in seconds.
const ENVELOPE_RC: f64 = 0.02;
/// Crossing hysteresis, as a share of the difference tone's envelope.
const HYSTERESIS: f64 = 0.2;
/// The smallest crossing hysteresis at line level (relative to full scale),
/// as the other formats' decoder; the phono setting divides it by 32.
const LINE_FLOOR: f64 = 128.0 / 32_768.0;
/// The level step at the start, as a share of the tone's amplitude (what
/// real records show); then the average of the steps seen.
const START_STEP: f64 = 0.45;
/// A level change flips the bit past this share of the average step.
const STEP_SHARE: f64 = 0.5;
/// Steps averaged into the average step.
const STEP_AVG: f64 = 16.0;
const MASK: u128 = (1 << BITS) - 1;
/// The verified bits a misread halves, at most: one miss keeps the lock
/// (twice `VALID_BITS` is left), two close together lose it.
const CONFIDENCE_CAP: u32 = 4 * crate::VALID_BITS;
/// No bit for this long (the needle lifted, or the record held still)
/// unlocks: the needle may come down anywhere, and a register kept locked
/// would read the old place on for a few bits first.
const GAP_S: f64 = 0.05;

/// One zero crossing of the difference tone: the mean tone there, and
/// whether the difference rose through zero.
#[derive(Debug, Clone, Copy)]
struct Crossing {
    mean: f64,
    rising: bool,
}

/// The bits of one polarity, checked against the register.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader {
    last_level: Option<f64>,
    bit: u128,
    /// Average level step, as a share of the tone's amplitude.
    step: f64,
    /// The bits as they lie on the record, the oldest in bit 0.
    pub(crate) bitstream: u128,
    timecode: u128,
    pub(crate) valid_counter: u32,
}

impl Reader {
    fn new() -> Self {
        Reader {
            last_level: None,
            bit: 0,
            step: START_STEP,
            bitstream: 0,
            timecode: 0,
            valid_counter: 0,
        }
    }

    /// Enough bits verified. All zeros satisfies the register too: it is
    /// what a reader gets when no step reaches its threshold, never a lock.
    pub(crate) fn locked(&self) -> bool {
        self.valid_counter > crate::VALID_BITS && self.bitstream != 0
    }

    /// Forgets the bits read and the last level (the average step stays).
    fn unlock(&mut self) {
        self.last_level = None;
        self.valid_counter = 0;
    }

    /// The level of one cycle, with the tone's amplitude now.
    fn read(&mut self, level: f64, amplitude: f64, forwards: bool) {
        if let Some(last) = self.last_level {
            let change = level - last;
            let threshold = STEP_SHARE * self.step * amplitude;
            let flipped = if self.bit == 0 {
                change > threshold
            } else {
                change < -threshold
            };
            if flipped && amplitude > 0.0 {
                self.bit ^= 1;
                self.step += (change.abs() / amplitude - self.step) / STEP_AVG;
            }
        }
        self.last_level = Some(level);

        if forwards {
            self.timecode = fwd(self.timecode);
            self.bitstream = (self.bitstream >> 1) | (self.bit << (BITS - 1));
        } else {
            self.timecode = rev(self.timecode);
            self.bitstream = ((self.bitstream << 1) & MASK) | self.bit;
        }
        if self.timecode == self.bitstream {
            self.valid_counter = self.valid_counter.saturating_add(1);
        } else if self.locked() {
            // A lone misread while locked: the register knows the bit. Keep
            // it, with half the confidence: a second miss soon after (a
            // needle drop) unlocks.
            self.bitstream = self.timecode;
            self.bit = if forwards {
                self.timecode >> (BITS - 1)
            } else {
                self.timecode & 1
            };
            self.valid_counter = self.valid_counter.min(CONFIDENCE_CAP) / 2;
        } else {
            self.timecode = self.bitstream;
            self.valid_counter = 0;
        }
    }
}

/// The offset reading of one stereo input. `sample` does not allocate.
#[derive(Debug, Clone)]
pub(crate) struct Offset {
    dc_alpha: f64,
    envelope_fall: f64,
    floor: f64,
    /// Pitch filter step per crossing, in timecode seconds.
    half_cycle: f64,
    dc: [f64; 2],
    envelope: f64,
    last: (f64, f64),
    positive: bool,
    /// The mean tone where the difference last changed sign.
    sign_change: Option<f64>,
    /// The last three crossings, oldest first.
    crossings: [Option<Crossing>; 3],
    pub(crate) forwards: bool,
    pub(crate) pitch: Pitch,
    /// The reader of the polarity as wired, then of the inverted one.
    pub(crate) readers: [Reader; 2],
    pub(crate) active: usize,
    detect: bool,
    /// Samples since a bit was read.
    pub(crate) ticker: u32,
    /// Samples without a bit that unlock (`GAP_S`).
    gap: u32,
}

impl Offset {
    /// A reader at `dt` seconds per sample, `scale` times the input's rate.
    pub(crate) fn new(
        dt: f64,
        scale: f64,
        resolution: u32,
        phono: bool,
        invert: Option<bool>,
    ) -> Self {
        Offset {
            dc_alpha: dt / (DC_RC + dt),
            envelope_fall: (-dt / ENVELOPE_RC).exp(),
            floor: if phono { LINE_FLOOR / 32.0 } else { LINE_FLOOR },
            half_cycle: 1.0 / f64::from(resolution) / 2.0,
            dc: [0.0; 2],
            envelope: 0.0,
            last: (0.0, 0.0),
            positive: false,
            sign_change: None,
            crossings: [None; 3],
            forwards: true,
            pitch: Pitch::scaled(dt, scale),
            readers: [Reader::new(); 2],
            active: usize::from(invert == Some(true)),
            detect: invert.is_none(),
            ticker: 0,
            gap: (GAP_S / dt) as u32,
        }
    }

    /// The tone's amplitude on each channel, relative to full scale.
    pub(crate) fn amplitude(&self) -> f64 {
        self.envelope / SQRT_2
    }

    /// The position of the active reader's bits, once they are verified.
    pub(crate) fn position(&self, table: &Table) -> Option<u32> {
        let reader = &self.readers[self.active];
        if !reader.locked() {
            return None;
        }
        table.lookup_long(reader.bitstream)
    }

    /// One stereo frame.
    pub(crate) fn sample(&mut self, left: f32, right: f32) {
        let (mut l, mut r) = (f64::from(left), f64::from(right));
        self.dc[0] += self.dc_alpha * (l - self.dc[0]);
        self.dc[1] += self.dc_alpha * (r - self.dc[1]);
        l -= self.dc[0];
        r -= self.dc[1];
        let (difference, mean) = (l - r, f64::midpoint(l, r));
        self.envelope = difference.abs().max(self.envelope * self.envelope_fall);
        let hysteresis = (HYSTERESIS * self.envelope).max(self.floor);

        let (last_difference, last_mean) = self.last;
        if (difference > 0.0) != (last_difference > 0.0) {
            let at = last_difference / (last_difference - difference);
            self.sign_change = Some(last_mean + at * (mean - last_mean));
        }
        self.last = (difference, mean);

        let rising = !self.positive && difference > hysteresis;
        let falling = self.positive && difference < -hysteresis;
        let mut moved = 0.0;
        if rising || falling {
            self.positive = rising;
            let at = self.sign_change.take().unwrap_or(mean);
            moved = self.crossing(Crossing { mean: at, rising });
        }
        self.pitch.observe(moved);
        self.ticker = self.ticker.saturating_add(1);
        if self.ticker == self.gap {
            for reader in &mut self.readers {
                reader.unlock();
            }
        }
    }

    /// A crossing of the difference tone: the one before it now has both
    /// neighbours, which tell the direction and whether it is a high peak;
    /// the new one is the other kind (they alternate), so the pair of them
    /// closes a cycle for one of the readers at once. Returns the move for
    /// the pitch filter.
    fn crossing(&mut self, crossing: Crossing) -> f64 {
        self.crossings = [self.crossings[1], self.crossings[2], Some(crossing)];
        let [Some(before), Some(middle), Some(after)] = self.crossings else {
            return 0.0;
        };
        // The middle crossing is at a peak of the mean tone: high or low
        // against its neighbours. Forward, the difference rises through
        // zero at the high peak.
        let high = middle.mean > f64::midpoint(before.mean, after.mean);
        let forwards = high == middle.rising;
        if forwards != self.forwards {
            self.forwards = forwards;
            for reader in &mut self.readers {
                reader.valid_counter = 0;
            }
        }
        // The two crossings inside one bit's cycle: forward a high one then
        // a low one, backward the other way round. Inverted, the peaks swap
        // and the level changes sign.
        let level = f64::midpoint(middle.mean, after.mean);
        let reader = usize::from(high != forwards);
        if self.detect || reader == self.active {
            let level = if reader == 0 { level } else { -level };
            let amplitude = self.amplitude();
            self.readers[reader].read(level, amplitude, forwards);
            self.ticker = 0;
            if self.detect
                && !self.readers[self.active].locked()
                && self.readers[1 - self.active].locked()
            {
                self.active = 1 - self.active;
            }
        }
        if forwards {
            self.half_cycle
        } else {
            -self.half_cycle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_flips_on_steps_past_half_the_average_and_ignores_the_decay() {
        let mut reader = Reader::new();
        let amplitude = 0.1;
        // Up by 0.06 (0.6 of the amplitude), then a decay of 0.01 a cycle,
        // then down.
        let levels = [0.0, 0.06, 0.05, 0.04, 0.03, -0.03, -0.02, -0.01, 0.05];
        let bits: Vec<u128> = levels
            .iter()
            .map(|&l| {
                reader.read(l, amplitude, true);
                reader.bit
            })
            .collect();
        assert_eq!(bits, [0, 1, 1, 1, 1, 0, 0, 0, 1]);
    }

    /// The levels of `n` cycles forward from `state`, and the state after.
    fn levels(mut state: u128, n: usize) -> (Vec<f64>, u128) {
        let levels = (0..n)
            .map(|_| {
                state = fwd(state);
                if state >> (BITS - 1) == 1 {
                    0.03
                } else {
                    -0.03
                }
            })
            .collect();
        (levels, state)
    }

    #[test]
    fn a_lone_misread_keeps_the_lock_and_a_burst_loses_it() {
        let seed: u128 = 0x1c00_0000_0000_0038_000f_8000;
        let (mut input, _) = levels(seed, 400);
        // One level read the wrong way at 300, then a burst from 360.
        input[300] = -input[300];
        for x in &mut input[360..370] {
            *x = -*x;
        }
        let mut reader = Reader::new();
        let mut locked = Vec::new();
        for &level in &input {
            reader.read(level, 0.1, true);
            locked.push(reader.locked());
        }
        assert!(
            locked[200..360].iter().all(|&l| l),
            "a lone miss kept the lock"
        );
        assert!(!locked[370], "the burst lost it");
        // Corrected, the bits around the miss are the register's.
        let (_, expected) = levels(seed, 359);
        let mut check = Reader::new();
        for &level in &input[..359] {
            check.read(level, 0.1, true);
        }
        assert_eq!(check.bitstream, expected);
    }

    #[test]
    fn a_reader_of_a_flat_level_is_never_locked() {
        let mut reader = Reader::new();
        for _ in 0..1000 {
            reader.read(0.0, 0.1, true);
        }
        assert!(reader.valid_counter > 900);
        assert!(!reader.locked());
    }

    #[test]
    fn a_needle_put_down_elsewhere_never_reads_the_old_place() {
        use crate::{Config, Format, Generator, Timecoder};
        use std::sync::Arc;
        for format in [Format::TraktorMk2A, Format::TraktorMk2B] {
            let generator = Generator::new(format, 0, 200_000);
            let mut decoder = Timecoder::new(Arc::new(Table::build(format)), Config::new(48_000));
            // 2500 cycles a second: a cycle each 19.2 samples.
            let mut run = |from: f64, ms: u32, silent: bool| {
                let (left, right): (Vec<f32>, Vec<f32>) = (0..ms * 48)
                    .map(|n| {
                        if silent {
                            (0.0, 0.0)
                        } else {
                            generator.frame(from + f64::from(n) / 19.2)
                        }
                    })
                    .unzip();
                decoder.process(&left, &right).position
            };
            let read = run(100_000.0, 500, false).expect("locked");
            assert!(
                (f64::from(read.cycle) - 101_250.0).abs() < 200.0,
                "{read:?}"
            );
            assert_eq!(run(0.0, 100, true), None, "{format:?}: lifted");
            // Put down 50 000 cycles back: each millisecond the position is
            // unknown or the new place, never the old one.
            for ms in 0..20 {
                let from = 50_000.0 + f64::from(ms) * 2.5;
                if let Some(p) = run(from, 1, false) {
                    assert!(
                        (f64::from(p.cycle) - from).abs() < 200.0,
                        "{format:?} at {ms} ms: {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_reader_verifies_the_register_both_ways() {
        let mut state: u128 = 0x1c00_0000_0000_0038_000f_8000;
        let mut reader = Reader::new();
        // Feed the levels of 300 cycles forward.
        let level = |bit: u128| if bit == 1 { 0.03 } else { -0.03 };
        let amplitude = 0.1;
        for _ in 0..300 {
            state = fwd(state);
            reader.read(level(state >> (BITS - 1)), amplitude, true);
        }
        assert!(reader.locked(), "{}", reader.valid_counter);
        assert_eq!(reader.bitstream, state);
        // Backward from there: the old bits come back in reverse.
        let mut back = state;
        for _ in 0..300 {
            back = rev(back);
            reader.read(level(back & 1), amplitude, false);
        }
        assert!(reader.locked(), "{}", reader.valid_counter);
        assert_eq!(reader.bitstream, back);
    }
}
