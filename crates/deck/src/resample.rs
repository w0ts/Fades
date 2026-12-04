//! Band-limited reading of a track at a fractional position.
//!
//! A Kaiser-windowed sinc, tabulated once. When the deck reads faster than the
//! output rate (pitch up, scratching, a file at a higher rate than the device),
//! the kernel is widened so content above the output's Nyquist frequency is
//! filtered out instead of folding back as aliases.

/// Zero crossings on each side of the kernel at full bandwidth.
const HALF: usize = 16;
/// Table points per zero crossing.
const OVERSAMPLE: usize = 256;
/// Kaiser window shape: about 90 dB of stopband.
const BETA: f64 = 9.0;
/// Passband edge as a fraction of the slower side's Nyquist frequency.
const PASSBAND: f64 = 0.97;
/// Fastest read speed filtered properly; faster reads reuse this kernel width.
const MAX_SPEED: f64 = 8.0;

#[derive(Debug)]
pub struct Kernel {
    table: Box<[f32]>,
}

impl Kernel {
    /// Builds the table. Allocates: call it outside the audio callback.
    pub fn new() -> Self {
        let len = HALF * OVERSAMPLE + 2;
        let norm = bessel_i0(BETA);
        let table = (0..len)
            .map(|i| {
                let t = i as f64 / OVERSAMPLE as f64;
                if t >= HALF as f64 {
                    return 0.0;
                }
                let x = t / HALF as f64;
                let window = bessel_i0(BETA * (1.0 - x * x).sqrt()) / norm;
                (sinc(t) * window) as f32
            })
            .collect();
        Self { table }
    }

    /// The stereo frame at `pos` (in source frames) of the material read by
    /// `frame`, filtered for reading at `speed` source frames per output
    /// frame.
    #[inline]
    pub fn sample(&self, frame: impl Fn(isize) -> [f32; 2], pos: f64, speed: f64) -> [f32; 2] {
        let cutoff = PASSBAND / speed.abs().clamp(1.0, MAX_SPEED);
        let reach = HALF as f64 / cutoff;
        let first = (pos - reach).floor() as isize + 1;
        let last = (pos + reach).floor() as isize;
        let scale = cutoff * OVERSAMPLE as f64;
        let mut acc = [0.0f32; 2];
        let mut total = 0.0f32;
        for k in first..=last {
            let t = ((k as f64 - pos).abs() * scale) as f32;
            let index = t as usize;
            if index + 1 >= self.table.len() {
                continue;
            }
            let frac = t - index as f32;
            let weight = self.table[index] + (self.table[index + 1] - self.table[index]) * frac;
            let [l, r] = frame(k);
            acc[0] += l * weight;
            acc[1] += r * weight;
            total += weight;
        }
        // Normalised per sample: a constant signal comes out exactly constant.
        if total == 0.0 {
            return [0.0; 2];
        }
        [acc[0] / total, acc[1] / total]
    }
}

impl Default for Kernel {
    fn default() -> Self {
        Self::new()
    }
}

fn sinc(t: f64) -> f64 {
    if t == 0.0 {
        1.0
    } else {
        let x = std::f64::consts::PI * t;
        x.sin() / x
    }
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half = x / 2.0;
    for k in 1..50u32 {
        term *= half / f64::from(k);
        sum += term * term;
        if term * term < sum * 1e-17 {
            break;
        }
    }
    sum
}
