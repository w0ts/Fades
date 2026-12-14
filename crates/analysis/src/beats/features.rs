//! The beat model's input: a log-mel spectrogram of the mono signal at the
//! analysis rate, 50 frames a second, 128 bands from 30 Hz to 11 kHz.

use crate::embedding::reflect;
use crate::signal::ANALYSIS_RATE;
use crate::stft::Stft;

/// Bands in each frame.
pub const BANDS: usize = 128;
/// Samples between two frames at the analysis rate.
pub const HOP: usize = 441;
/// Frames a second.
pub const FPS: f64 = ANALYSIS_RATE as f64 / HOP as f64;
const FFT: usize = 1024;
const LOW_HZ: f64 = 30.0;
const HIGH_HZ: f64 = 11_000.0;
/// The magnitudes are scaled by this before the logarithm (`ln(1 + g·m)`).
const GAIN: f32 = 1000.0;

/// The model's input for `mono` (at the analysis rate), frame by frame:
/// frame `f` is centred on sample `f · HOP` (the signal mirrored at both
/// ends), a periodic Hann window, the magnitude spectrum scaled by
/// `1/√FFT`, triangular mel filters (unnormalised) and `ln(1 + 1000·x)`.
pub fn features(mono: &[f32]) -> Vec<[f32; BANDS]> {
    if mono.is_empty() {
        return Vec::new();
    }
    let filters = filterbank();
    let mut stft = Stft::hann(FFT);
    let mut frame = vec![0.0f32; FFT];
    let mut magnitude = vec![0.0f32; FFT / 2 + 1];
    let scale = 1.0 / (FFT as f32).sqrt();
    (0..=mono.len() / HOP)
        .map(|f| {
            for (k, x) in frame.iter_mut().enumerate() {
                let at = (f * HOP + k) as isize - (FFT / 2) as isize;
                *x = mono[reflect(at, mono.len())];
            }
            for (m, c) in magnitude.iter_mut().zip(stft.spectrum(&frame)) {
                *m = c.norm() * scale;
            }
            std::array::from_fn(|b| {
                let filter = &filters[b];
                let energy: f32 = filter
                    .weights
                    .iter()
                    .zip(&magnitude[filter.first..])
                    .map(|(w, m)| w * m)
                    .sum();
                (GAIN * energy).ln_1p()
            })
        })
        .collect()
}

/// One mel filter: its weights from bin `first` on.
#[derive(Debug)]
struct Filter {
    first: usize,
    weights: Vec<f32>,
}

/// Triangular filters spaced evenly on the Slaney mel scale (linear below
/// 1 kHz, logarithmic above), unnormalised, trimmed to their non-zero bins.
fn filterbank() -> Vec<Filter> {
    let (lo, hi) = (hz_to_mel(LOW_HZ), hz_to_mel(HIGH_HZ));
    let points: Vec<f64> = (0..BANDS + 2)
        .map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (BANDS + 1) as f64))
        .collect();
    let bins = FFT / 2 + 1;
    let bin_hz = |k: usize| k as f64 * f64::from(ANALYSIS_RATE) / FFT as f64;
    (0..BANDS)
        .map(|b| {
            let (left, centre, right) = (points[b], points[b + 1], points[b + 2]);
            let all: Vec<f32> = (0..bins)
                .map(|k| {
                    let f = bin_hz(k);
                    let rise = (f - left) / (centre - left);
                    let fall = (right - f) / (right - centre);
                    rise.min(fall).max(0.0) as f32
                })
                .collect();
            let first = all.iter().position(|&w| w > 0.0).unwrap_or(0);
            let last = all.iter().rposition(|&w| w > 0.0).unwrap_or(0);
            Filter {
                first,
                weights: all[first..=last.max(first)].to_vec(),
            }
        })
        .collect()
}

const LINEAR_HZ_PER_MEL: f64 = 200.0 / 3.0;
const LOG_FROM_HZ: f64 = 1000.0;
const LOG_FROM_MEL: f64 = LOG_FROM_HZ / LINEAR_HZ_PER_MEL;

fn log_step() -> f64 {
    6.4f64.ln() / 27.0
}

fn hz_to_mel(hz: f64) -> f64 {
    if hz < LOG_FROM_HZ {
        hz / LINEAR_HZ_PER_MEL
    } else {
        LOG_FROM_MEL + (hz / LOG_FROM_HZ).ln() / log_step()
    }
}

fn mel_to_hz(mel: f64) -> f64 {
    if mel < LOG_FROM_MEL {
        mel * LINEAR_HZ_PER_MEL
    } else {
        LOG_FROM_HZ * (log_step() * (mel - LOG_FROM_MEL)).exp()
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    /// Two tones and a click every half second, two seconds long.
    fn reference_signal() -> Vec<f32> {
        let rate = f64::from(ANALYSIS_RATE);
        (0..2 * ANALYSIS_RATE as usize)
            .map(|n| {
                let t = n as f64 / rate;
                let tones =
                    0.5 * (2.0 * PI * 440.0 * t).sin() + 0.25 * (2.0 * PI * 3000.0 * t).sin();
                let click = if n % (ANALYSIS_RATE as usize / 2) < 64 {
                    0.8
                } else {
                    0.0
                };
                (tones + click) as f32
            })
            .collect()
    }

    #[test]
    fn matches_the_published_front_end() {
        // Values of the model's own front end (PyTorch) for the same signal.
        let expected = [
            (0, 0, 8.119_528),
            (0, 40, 4.586_53),
            (10, 20, 2.131_129),
            (25, 60, 5.193_038),
            (25, 100, 5.050_852),
            (50, 12, 4.497_391),
            (50, 127, 5.300_514),
            (100, 70, 4.218_875),
        ];
        let spect = features(&reference_signal());
        assert_eq!(spect.len(), 101);
        for (frame, band, value) in expected {
            let got = spect[frame][band];
            assert!(
                (got - value).abs() < 2e-4,
                "frame {frame} band {band}: {got} vs {value}"
            );
        }
    }

    #[test]
    fn the_mel_scale_is_linear_below_one_kilohertz_and_round_trips() {
        assert!((hz_to_mel(500.0) - 7.5).abs() < 1e-12);
        assert!((hz_to_mel(1000.0) - 15.0).abs() < 1e-12);
        for hz in [30.0, 700.0, 1000.0, 4000.0, 11_000.0] {
            assert!((mel_to_hz(hz_to_mel(hz)) - hz).abs() < 1e-9);
        }
    }

    #[test]
    fn silence_is_zero_and_empty_is_empty() {
        assert_eq!(features(&[]).len(), 0);
        let spect = features(&vec![0.0; 4410]);
        assert_eq!(spect.len(), 11);
        assert!(spect.iter().flatten().all(|&v| v == 0.0));
    }
}
