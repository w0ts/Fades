// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A streaming stereo resampler (4-point Catmull-Rom cubic) and the
//! ring-fill controller that keeps the DN2's clock and the output's in
//! step.
//!
//! The resampler is pull based: `next` asks a closure for input frames only
//! when it needs them. It never allocates. Its own delay is 2 input frames.
//! Catmull-Rom has no low-pass filter, so large downward rate changes would
//! alias; the DN2 runs at 48 kHz and outputs are 44.1/48/96 kHz, where this
//! is adequate.

pub type Frame = [f32; 2];

/// The interpolator's own delay, in input frames.
pub const RESAMPLER_DELAY_FRAMES: f64 = 2.0;

#[derive(Debug, Clone)]
pub struct Resampler {
    hist: [Frame; 4],
    /// Position between `hist[1]` and `hist[2]`, in [0, 1).
    frac: f64,
    /// Input frames to take before the next output can be made.
    need: u32,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Resampler {
    pub fn new() -> Self {
        Self {
            hist: [[0.0; 2]; 4],
            frac: 0.0,
            need: 4,
        }
    }

    /// Where the next output frame lies, in input frames from the next one
    /// to be pulled (negative: already pulled).
    pub fn ahead(&self) -> f64 {
        f64::from(self.need) + self.frac - 3.0
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// One output frame. `ratio` = input frames per output frame. `None`
    /// when `pull` ran dry; the state is kept, so the call can be repeated
    /// once more input is there.
    #[inline]
    pub fn next<F: FnMut() -> Option<Frame>>(&mut self, ratio: f64, pull: &mut F) -> Option<Frame> {
        while self.need > 0 {
            let f = pull()?;
            self.hist = [self.hist[1], self.hist[2], self.hist[3], f];
            self.need -= 1;
        }
        let t = self.frac as f32;
        let h = &self.hist;
        let out = [
            catmull_rom(h[0][0], h[1][0], h[2][0], h[3][0], t),
            catmull_rom(h[0][1], h[1][1], h[2][1], h[3][1], t),
        ];
        self.frac += ratio;
        let whole = self.frac.floor();
        self.frac -= whole;
        self.need = whole as u32;
        Some(out)
    }
}

#[inline]
fn catmull_rom(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let a = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
    let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c = -0.5 * y0 + 0.5 * y2;
    ((a * t + b) * t + c) * t + y1
}

/// Turns the smoothed ring fill into a resampling ratio: a ring fuller than
/// the target is drained a little faster, an emptier one a little slower.
/// This absorbs the clock difference between the DN2 and the sound card
/// without dropping or repeating a block.
#[derive(Debug, Clone)]
pub struct FillController {
    nominal: f64,
    target: f64,
    avg: f64,
}

const SMOOTH: f64 = 0.05;
const GAIN: f64 = 0.02;
const MAX_ADJUST: f64 = 0.005;

impl FillController {
    pub fn new(in_rate: f64, out_rate: f64, target_frames: f64) -> Self {
        Self {
            nominal: in_rate / out_rate,
            target: target_frames,
            avg: target_frames,
        }
    }

    /// The current ring fill (frames) in, the ratio for this block out.
    pub fn update(&mut self, fill_frames: f64) -> f64 {
        self.avg += SMOOTH * (fill_frames - self.avg);
        let e = (self.avg - self.target) / self.target.max(1.0);
        let adj = (e * GAIN).clamp(-MAX_ADJUST, MAX_ADJUST);
        self.nominal * (1.0 + adj)
    }
}

/// Frames kept on top of the computed need: the reader's look-ahead (a
/// block's frames + 4 staged, 2 in the resampler). A late output callback
/// only raises the fill; late USB transfers have the safety allowance.
const MARGIN_FRAMES: f64 = 32.0;

/// The fill target in input frames: one burst + one output buffer (in
/// input frames) + the jitter allowance + a small margin. Just before a
/// burst lands the fill is at its lowest; a burst late by J needs J more.
/// The burst is one USB transfer, whatever its size.
pub fn ring_target(burst: u32, out_buf: u32, in_rate: f64, out_rate: f64, jitter: u32) -> f64 {
    f64::from(burst) + f64::from(out_buf) * in_rate / out_rate + f64::from(jitter) + MARGIN_FRAMES
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(rs: &mut Resampler, ratio: f64, input: &[Frame], n_out: usize) -> Vec<Frame> {
        let mut i = 0;
        let mut pull = || {
            let f = input.get(i).copied();
            i += 1;
            f
        };
        let mut out = Vec::new();
        for _ in 0..n_out {
            match rs.next(ratio, &mut pull) {
                Some(f) => out.push(f),
                None => break,
            }
        }
        out
    }

    #[test]
    fn at_the_same_rate_the_input_comes_out_bit_for_bit() {
        let input: Vec<Frame> = (0..64)
            .map(|i| [i as f32 * 0.01, -(i as f32) * 0.02])
            .collect();
        let mut rs = Resampler::new();
        let out = run(&mut rs, 1.0, &input, 60);
        assert!(out.len() >= 59);
        for (k, f) in out.iter().enumerate() {
            assert_eq!(*f, input[k + 1], "frame {k}");
        }
    }

    #[test]
    fn a_steady_level_stays_at_any_ratio() {
        for ratio in [48_000.0 / 44_100.0, 44_100.0 / 48_000.0, 0.5, 2.0, 1.0003] {
            let input = vec![[0.25f32, -0.5]; 4000];
            let mut rs = Resampler::new();
            let out = run(&mut rs, ratio, &input, 3000);
            assert!(out.len() > 1000);
            assert!(
                out.iter()
                    .all(|f| (f[0] - 0.25).abs() < 1e-5 && (f[1] + 0.5).abs() < 1e-5)
            );
        }
    }

    #[test]
    fn a_starved_resampler_resumes_where_it_stopped() {
        let input: Vec<Frame> = (0..40).map(|i| [i as f32, i as f32]).collect();
        let mut rs = Resampler::new();
        let mut a = run(&mut rs, 1.0, &input[..20], 100);
        a.extend(run(&mut rs, 1.0, &input[20..], 100));
        for (k, f) in a.iter().enumerate() {
            assert_eq!(f[0], (k + 1) as f32);
        }
    }

    #[test]
    fn a_dn2_clock_300_ppm_fast_keeps_the_fill_near_its_target() {
        let in_rate = 48_000.0 * 1.0003;
        let out_rate = 48_000.0;
        let mut c = FillController::new(in_rate, out_rate, 1000.0);
        let mut fill = 1000.0f64;
        let mut worst: f64 = 0.0;
        for blk in 0..20_000 {
            fill -= 512.0 * c.update(fill);
            fill += 512.0 * in_rate / out_rate;
            if blk > 5000 {
                worst = worst.max((fill - 1000.0).abs());
            }
        }
        assert!(worst < 200.0, "fill wandered {worst} frames");
    }
}
