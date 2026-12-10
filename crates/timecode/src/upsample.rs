// SPDX-License-Identifier: GPL-3.0-only
//
// Part of the timecode crate (see lib.rs), written for Fades: GPL-3.0-only
// like the rest of the crate.

//! An optional front end of the decoder: a linear-phase polyphase FIR that
//! raises the sample rate two or four times before the zero crossings and
//! peaks are read. Allocation-free once built.

/// Taps of each phase of the filter (input samples it looks at).
pub const TAPS: usize = 16;
/// The largest factor.
pub const MAX_FACTOR: usize = 4;
/// Cutoff of the prototype filter, as a share of the input's Nyquist.
const CUTOFF: f64 = 0.9;

/// How many times the decoder raises the input's rate first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Upsample {
    /// The input as it comes.
    #[default]
    Off,
    /// Twice the rate.
    Twice,
    /// Four times the rate.
    Four,
}

/// Fewest samples per cycle of the carrier the decoder reads without
/// upsampling. Measured: with the interpolated peak read, a 45 rpm record
/// at +8 % (15 samples per cycle at 44.1 kHz) locks 98 % on a real record
/// and 100 % on the synthetic one with or without upsampling; below 8
/// samples per cycle is not measured, so the decoder upsamples there.
pub const MIN_SAMPLES_PER_CYCLE: f64 = 8.0;

impl Upsample {
    /// What a decoder at `sample_rate` needs to read a carrier of up to
    /// `carrier_hz`: off unless it would see fewer than
    /// [`MIN_SAMPLES_PER_CYCLE`] samples per cycle.
    pub fn needed(sample_rate: u32, carrier_hz: f64) -> Upsample {
        let per_cycle = f64::from(sample_rate) / carrier_hz.max(1.0);
        if per_cycle >= MIN_SAMPLES_PER_CYCLE {
            Upsample::Off
        } else if 2.0 * per_cycle >= MIN_SAMPLES_PER_CYCLE {
            Upsample::Twice
        } else {
            Upsample::Four
        }
    }

    /// The rate factor: 1, 2 or 4.
    pub fn factor(self) -> usize {
        match self {
            Upsample::Off => 1,
            Upsample::Twice => 2,
            Upsample::Four => 4,
        }
    }
}

/// One channel's upsampler.
#[derive(Debug, Clone)]
pub struct Upsampler {
    factor: usize,
    /// Each phase's taps, oldest input first, each phase summing to 1.
    phases: [[f32; TAPS]; MAX_FACTOR],
    /// The last `TAPS` inputs, twice, so a window is always contiguous.
    history: [f32; 2 * TAPS],
    at: usize,
}

/// The windowed-sinc prototype of `factor * TAPS` taps, split into its
/// phases (phase `p` gives the output `p / factor` of an input period after
/// the newest input, delayed by the filter's half length).
fn design(factor: usize) -> [[f32; TAPS]; MAX_FACTOR] {
    let len = factor * TAPS;
    let centre = (len - 1) as f64 / 2.0;
    let prototype = |i: usize| {
        let x = (i as f64 - centre) / factor as f64 * CUTOFF;
        let sinc = if x.abs() < 1e-12 {
            1.0
        } else {
            (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
        };
        let w = std::f64::consts::TAU * i as f64 / (len - 1) as f64;
        let blackman = 0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos();
        sinc * blackman
    };
    let mut phases = [[0.0f32; TAPS]; MAX_FACTOR];
    for (p, phase) in phases.iter_mut().enumerate().take(factor) {
        // Tap k of phase p weighs the input k periods back.
        let taps: [f64; TAPS] = std::array::from_fn(|k| prototype(p + k * factor));
        let sum: f64 = taps.iter().sum();
        for (j, tap) in phase.iter_mut().enumerate() {
            // Stored oldest first: the window runs oldest to newest.
            *tap = (taps[TAPS - 1 - j] / sum) as f32;
        }
    }
    phases
}

impl Upsampler {
    /// An upsampler by `upsample`'s factor.
    pub fn new(upsample: Upsample) -> Self {
        let factor = upsample.factor();
        Upsampler {
            factor,
            phases: design(factor),
            history: [0.0; 2 * TAPS],
            at: 0,
        }
    }

    /// The rate factor.
    pub fn factor(&self) -> usize {
        self.factor
    }

    /// The delay the filter adds, in input samples.
    pub fn delay(&self) -> f64 {
        if self.factor == 1 {
            0.0
        } else {
            (self.factor * TAPS - 1) as f64 / 2.0 / self.factor as f64
        }
    }

    /// Takes one input sample and writes `factor` output samples to the
    /// start of `out`.
    pub fn push(&mut self, x: f32, out: &mut [f32; MAX_FACTOR]) {
        if self.factor == 1 {
            out[0] = x;
            return;
        }
        self.at = (self.at + 1) % TAPS;
        self.history[self.at] = x;
        self.history[self.at + TAPS] = x;
        let window = &self.history[self.at + 1..=self.at + TAPS];
        for (o, phase) in out.iter_mut().zip(&self.phases).take(self.factor) {
            *o = window.iter().zip(phase).map(|(a, b)| a * b).sum();
        }
    }

    /// `input` at `factor` times the rate into `output`, which must hold
    /// `input.len() * factor` samples.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        assert_eq!(output.len(), input.len() * self.factor);
        let mut frame = [0.0; MAX_FACTOR];
        for (&x, out) in input.iter().zip(output.chunks_exact_mut(self.factor)) {
            self.push(x, &mut frame);
            out.copy_from_slice(&frame[..self.factor]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, rate: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (std::f64::consts::TAU * hz * i as f64 / rate).sin() as f32)
            .collect()
    }

    #[test]
    fn upsampling_is_needed_only_for_few_samples_per_cycle() {
        // A 2 kHz record at 45 rpm and +50 %: 4050 Hz.
        assert_eq!(Upsample::needed(44_100, 4050.0), Upsample::Off);
        assert_eq!(Upsample::needed(44_100, 6075.0), Upsample::Twice);
        assert_eq!(Upsample::needed(22_050, 6075.0), Upsample::Four);
        assert_eq!(Upsample::needed(96_000, 6075.0), Upsample::Off);
    }

    #[test]
    fn off_passes_the_input() {
        let mut up = Upsampler::new(Upsample::Off);
        let input = [0.1, -0.2, 0.3];
        let mut output = [0.0; 3];
        up.process(&input, &mut output);
        assert_eq!(output, input);
        assert_eq!(up.delay(), 0.0);
    }

    #[test]
    fn a_tone_comes_out_at_the_higher_rate_delayed() {
        for upsample in [Upsample::Twice, Upsample::Four] {
            let mut up = Upsampler::new(upsample);
            let f = up.factor();
            let rate = 44_100.0;
            let input = sine(3000.0, rate, 4410);
            let mut output = vec![0.0; input.len() * f];
            up.process(&input, &mut output);
            let delay = up.delay();
            let mut worst = 0.0f64;
            for (m, &y) in output.iter().enumerate().skip(64 * f) {
                let t = m as f64 / f as f64 - delay;
                let want = (std::f64::consts::TAU * 3000.0 * t / rate).sin();
                worst = worst.max((f64::from(y) - want).abs());
            }
            assert!(worst < 0.01, "{upsample:?}: {worst}");
        }
    }

    #[test]
    fn dc_has_unity_gain_on_every_phase() {
        let mut up = Upsampler::new(Upsample::Four);
        let mut frame = [0.0; MAX_FACTOR];
        for _ in 0..TAPS {
            up.push(0.5, &mut frame);
        }
        for y in frame {
            assert!((y - 0.5).abs() < 1e-6, "{y}");
        }
    }
}
