//! The signal the measures read: the track mixed to mono and brought to
//! the analysis rate through a steep, long low-pass filter that keeps the
//! top of the spectrum flat to just under the new Nyquist frequency. The
//! high-band measures depend on that last octave, so the filter is steeper
//! than the one tempo and key detection use.

use std::f64::consts::PI;

use fades_decode::Track;

use crate::signal::ANALYSIS_RATE;

/// Flat up to this share of the new Nyquist frequency.
const PASS: f64 = 0.913;
/// Stop-band attenuation, in dB.
const ATTENUATION_DB: f64 = 110.0;
/// Most filter phases kept; a rate pair needing more uses the nearest one.
const MAX_PHASES: usize = 2048;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The filter, one row of taps per phase (a fraction of an input sample).
struct Filter {
    phases: usize,
    half: isize,
    taps: Vec<Vec<f32>>,
}

impl Filter {
    fn new(from: u32, to: u32) -> Self {
        let ratio = (f64::from(to) / f64::from(from)).min(1.0);
        let nyquist = 0.5 * ratio;
        let (pass, stop) = (PASS * nyquist, nyquist);
        let cutoff = f64::midpoint(pass, stop);
        let width = 2.0 * PI * (stop - pass);
        let half = ((ATTENUATION_DB - 8.0) / (2.285 * width) / 2.0).ceil() as isize;
        let beta = 0.1102 * (ATTENUATION_DB - 8.7);
        let norm = bessel_i0(beta);
        let g = gcd(u64::from(from), u64::from(to));
        let phases = usize::try_from(u64::from(to) / g)
            .unwrap_or(MAX_PHASES)
            .min(MAX_PHASES);
        let taps = (0..phases)
            .map(|p| {
                let frac = p as f64 / phases as f64;
                let mut row: Vec<f64> = (-half..=half)
                    .map(|k| {
                        let x = k as f64 - frac;
                        let sinc = if x == 0.0 {
                            2.0 * cutoff
                        } else {
                            (2.0 * PI * cutoff * x).sin() / (PI * x)
                        };
                        let r = x / (half as f64 + 1.0);
                        sinc * bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / norm
                    })
                    .collect();
                let sum: f64 = row.iter().sum();
                for t in &mut row {
                    *t /= sum;
                }
                row.into_iter().map(|t| t as f32).collect()
            })
            .collect();
        Self { phases, half, taps }
    }
}

/// `y` at `to` samples a second instead of `from`: `ceil(len * to / from)`
/// samples, sample `j` read at the instant `j / to`.
pub fn resample(y: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || y.is_empty() {
        return y.to_vec();
    }
    let filter = Filter::new(from, to);
    let (from, to) = (u64::from(from), u64::from(to));
    let len = (y.len() as u64 * to).div_ceil(from) as usize;
    (0..len)
        .map(|j| {
            let num = j as u64 * from;
            let base = (num / to) as isize;
            let rest = num % to;
            let phase = ((rest as f64 / to as f64) * filter.phases as f64).round() as usize;
            let (base, phase) = if phase == filter.phases {
                (base + 1, 0)
            } else {
                (base, phase)
            };
            let row = &filter.taps[phase];
            let mut acc = 0.0f32;
            for (k, t) in row.iter().enumerate() {
                let i = base + k as isize - filter.half;
                if let Some(s) = usize::try_from(i).ok().and_then(|i| y.get(i)) {
                    acc += t * s;
                }
            }
            acc
        })
        .collect()
}

/// The track mixed to mono at the analysis rate, for the measures.
pub fn mono(track: &Track) -> Vec<f32> {
    let (frames, _) = track.samples().as_chunks::<2>();
    let mixed: Vec<f32> = frames.iter().map(|&[l, r]| l.midpoint(r)).collect();
    resample(&mixed, track.sample_rate(), ANALYSIS_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u32, seconds: f64) -> Vec<f32> {
        (0..(f64::from(rate) * seconds) as usize)
            .map(|i| (2.0 * PI * hz * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn level(y: &[f32]) -> f64 {
        let mid = &y[y.len() / 4..3 * y.len() / 4];
        (mid.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / mid.len() as f64).sqrt()
    }

    #[test]
    fn the_top_of_the_band_stays_flat_and_above_it_is_gone() {
        for from in [44_100, 48_000] {
            let kept = resample(&tone(10_000.0, from, 1.0), from, 22_050);
            assert_eq!(kept.len(), 22_050);
            assert!(
                (level(&kept) - 0.5f64.sqrt()).abs() < 1e-3,
                "{from}: {}",
                level(&kept)
            );
            let gone = resample(&tone(13_000.0, from, 1.0), from, 22_050);
            assert!(level(&gone) < 1e-4, "{from}: {}", level(&gone));
        }
    }

    #[test]
    fn samples_land_at_their_instants() {
        let y = tone(440.0, 48_000, 0.5);
        let out = resample(&y, 48_000, 22_050);
        assert_eq!(out.len(), (y.len() * 22_050).div_ceil(48_000));
        let expected = tone(440.0, 22_050, 0.5);
        for j in 2000..2100 {
            assert!((out[j] - expected[j]).abs() < 1e-3, "{j}");
        }
        assert_eq!(resample(&y, 48_000, 48_000), y);
    }
}
