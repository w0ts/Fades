//! Measures an input pair's correction (`correction`) while a record
//! plays: each channel's level and the phase between them, at the record's
//! tone only.
//!
//! The input is cut into blocks; in each, both channels are weighed
//! against a tone at the record's frequency (a Hann window, so other
//! sounds, the slow level steps some records carry and a small error in
//! the frequency count little). The two channels share the frequency, so
//! their level ratio and phase difference come out right even when the
//! frequency is a little off. Over the blocks, the channels' powers and
//! their cross power add up; from them:
//!
//! - the balance: the right channel's level against the left's;
//! - the phase: the correlation of the two (0 a quarter turn apart, ±1 in
//!   or against phase) is the sine of how far they are from a quarter
//!   turn.
//!
//! Runs off the audio thread (the app feeds it the deck's tap).

use std::f64::consts::TAU;

use super::correction::{BALANCE_LIMIT_DB, Correction, PHASE_LIMIT_DEG};

/// Frames per block: at 44.1 kHz, 23 ms, a few dozen cycles of the tone.
pub const BLOCK: usize = 1024;
/// A block whose tone is weaker than this (power, on full-scale samples)
/// is left out: silence or a lifted needle.
const MIN_POWER: f64 = 1e-6;

/// The levels and the phase measured so far.
#[derive(Debug, Clone, Default)]
pub struct Estimator {
    /// The block being summed: the tone's phase, the frames in it, and
    /// each channel's weighed sum (real, imaginary).
    phase: f64,
    at: usize,
    left: (f64, f64),
    right: (f64, f64),
    /// Over the finished blocks: the powers and the cross power's real
    /// part, and the frames in them.
    ll: f64,
    rr: f64,
    lr: f64,
    frames: usize,
}

/// What the input reads as.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    /// The right channel's level over the left's, in dB.
    pub right_over_left_db: f64,
    /// The correlation of the two at the tone (−1 to 1); 0 is a quarter
    /// turn apart.
    pub correlation: f64,
}

impl Estimator {
    /// Interleaved stereo frames, with the tone at `cycles_per_frame` (the
    /// record's frequency over the sample rate).
    pub fn feed(&mut self, stereo: &[f32], cycles_per_frame: f64) {
        let step = TAU * cycles_per_frame.abs();
        for &[l, r] in stereo.as_chunks::<2>().0 {
            let n = self.at as f64;
            let w = (std::f64::consts::PI * n / BLOCK as f64).sin().powi(2);
            let (sin, cos) = self.phase.sin_cos();
            let (l, r) = (f64::from(l) * w, f64::from(r) * w);
            self.left.0 += l * cos;
            self.left.1 -= l * sin;
            self.right.0 += r * cos;
            self.right.1 -= r * sin;
            self.phase = (self.phase + step) % TAU;
            self.at += 1;
            if self.at == BLOCK {
                self.end_block();
            }
        }
    }

    fn end_block(&mut self) {
        let (a, b) = (self.left, self.right);
        let ll = a.0 * a.0 + a.1 * a.1;
        let rr = b.0 * b.0 + b.1 * b.1;
        let norm = (BLOCK * BLOCK) as f64;
        if ll / norm >= MIN_POWER && rr / norm >= MIN_POWER {
            self.ll += ll;
            self.rr += rr;
            // The real part of right times the conjugate of left.
            self.lr += b.0 * a.0 + b.1 * a.1;
            self.frames += BLOCK;
        }
        self.at = 0;
        self.left = (0.0, 0.0);
        self.right = (0.0, 0.0);
    }

    /// The frames measured (in the blocks that carried the tone).
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// What was measured, once a block carried the tone.
    pub fn estimate(&self) -> Option<Estimate> {
        if self.frames == 0 {
            return None;
        }
        Some(Estimate {
            right_over_left_db: 10.0 * (self.rr / self.ll).log10(),
            correlation: (self.lr / (self.ll * self.rr).sqrt()).clamp(-1.0, 1.0),
        })
    }
}

/// The X/Y picture's ellipse: the ratio of its long axis to its short one
/// (1 for a circle), from the frames' covariance.
pub fn axes_ratio(frames: &[[f32; 2]]) -> f64 {
    let count = frames.len().max(1) as f64;
    let mean = |i: usize| frames.iter().map(|f| f64::from(f[i])).sum::<f64>() / count;
    let (mean_l, mean_r) = (mean(0), mean(1));
    let (mut ll, mut rr, mut lr) = (0.0, 0.0, 0.0);
    for &[left, right] in frames {
        let (left, right) = (f64::from(left) - mean_l, f64::from(right) - mean_r);
        ll += left * left;
        rr += right * right;
        lr += left * right;
    }
    let mid = f64::midpoint(ll, rr);
    let spread = (((ll - rr) / 2.0).powi(2) + lr * lr).sqrt();
    ((mid + spread) / (mid - spread)).sqrt()
}

impl Estimate {
    /// The correction that makes this input round; `None` when it is
    /// beyond the limits (a channel nearly silent, or the two nearly the
    /// same signal).
    pub fn correction(&self) -> Option<Correction> {
        let correction = Correction {
            balance_db: -self.right_over_left_db as f32,
            phase_deg: self.correlation.asin().to_degrees() as f32,
        };
        let within = correction.balance_db.abs() <= BALANCE_LIMIT_DB
            && correction.phase_deg.abs() <= PHASE_LIMIT_DEG;
        within.then_some(correction)
    }
}

// They read records made by the decoder's own generator.
#[cfg(all(test, feature = "timecode"))]
mod tests;
