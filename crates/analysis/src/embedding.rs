//! The input of the audio-similarity model: four log-mel views of a track,
//! each 1001 frames of 64 bands. The first view is the whole track squeezed
//! to that length; the others are 10-second excerpts from the start, the
//! middle and the end thirds.

use std::borrow::Cow;
use std::f64::consts::PI;

use realfft::RealFftPlanner;

/// Sample rate the model reads (mono).
pub const RATE: u32 = 48_000;
const FFT: usize = 1024;
const HOP: usize = 480;
pub const BANDS: usize = 64;
const LOW_HZ: f64 = 50.0;
const HIGH_HZ: f64 = 14_000.0;
/// Frames in each view: ten seconds.
pub const FRAMES: usize = 1001;
const VIEW_SAMPLES: usize = FRAMES * HOP;
pub const VIEWS: usize = 4;
/// Smallest power kept before the logarithm.
const FLOOR: f32 = 1e-10;

/// The four views of `mono` (at [`RATE`]), view by view, frame by frame,
/// band by band: `VIEWS * FRAMES * BANDS` values.
pub fn features(mono: &[f32]) -> Vec<f32> {
    let audio = if mono.len() < VIEW_SAMPLES {
        Cow::Owned(repeat_to(mono, VIEW_SAMPLES))
    } else {
        Cow::Borrowed(mono)
    };
    let mel = log_mel(&audio);
    views(&mel)
}

/// `x` repeated until it is `len` long (silence when `x` is empty).
fn repeat_to(x: &[f32], len: usize) -> Vec<f32> {
    if x.is_empty() {
        return vec![0.0; len];
    }
    x.iter().copied().cycle().take(len).collect()
}

/// Triangular filters spaced evenly on the HTK mel scale, unnormalised:
/// `BANDS` rows of `FFT / 2 + 1` weights.
fn filterbank() -> Vec<Vec<f32>> {
    let mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
    let hz = |m: f64| 700.0 * (10f64.powf(m / 2595.0) - 1.0);
    let (lo, hi) = (mel(LOW_HZ), mel(HIGH_HZ));
    let points: Vec<f64> = (0..BANDS + 2)
        .map(|i| hz(lo + (hi - lo) * i as f64 / (BANDS + 1) as f64))
        .collect();
    let bins = FFT / 2 + 1;
    let bin_hz = |k: usize| k as f64 * f64::from(RATE) / FFT as f64;
    (0..BANDS)
        .map(|b| {
            let (left, centre, right) = (points[b], points[b + 1], points[b + 2]);
            (0..bins)
                .map(|k| {
                    let f = bin_hz(k);
                    let rise = (f - left) / (centre - left);
                    let fall = (right - f) / (right - centre);
                    rise.min(fall).max(0.0) as f32
                })
                .collect()
        })
        .collect()
}

/// The log-mel spectrogram, frame by frame: frames centred every `HOP`
/// samples (the signal mirrored at both ends), a periodic Hann window, power
/// in dB.
fn log_mel(audio: &[f32]) -> Vec<[f32; BANDS]> {
    let half = FFT / 2;
    let window: Vec<f32> = (0..FFT)
        .map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / FFT as f64).cos()) as f32)
        .collect();
    let filters = filterbank();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let (mut input, mut output) = (fft.make_input_vec(), fft.make_output_vec());
    let mut scratch = fft.make_scratch_vec();
    let mut power = vec![0.0f32; FFT / 2 + 1];
    (0..=audio.len() / HOP)
        .map(|f| {
            // The signal mirrored at both ends, read where it is needed
            // instead of copied whole.
            for (k, (x, w)) in input.iter_mut().zip(&window).enumerate() {
                let at = (f * HOP + k) as isize - half as isize;
                *x = audio[reflect(at, audio.len())] * w;
            }
            fft.process_with_scratch(&mut input, &mut output, &mut scratch)
                .expect("buffer sizes come from the plan");
            for (p, c) in power.iter_mut().zip(&output) {
                *p = c.norm_sqr();
            }
            std::array::from_fn(|b| {
                let energy: f32 = filters[b].iter().zip(&power).map(|(w, p)| w * p).sum();
                10.0 * energy.max(FLOOR).log10()
            })
        })
        .collect()
}

/// An index outside `0..len` mirrored back without repeating the edge:
/// `-1` reads `1`.
pub(crate) fn reflect(i: isize, len: usize) -> usize {
    let len = len as isize;
    if len == 1 {
        return 0;
    }
    let period = 2 * (len - 1);
    let i = i.rem_euclid(period);
    (if i < len { i } else { period - i }) as usize
}

/// The four views, flattened.
fn views(mel: &[[f32; BANDS]]) -> Vec<f32> {
    let total = mel.len();
    let mut out = Vec::with_capacity(VIEWS * FRAMES * BANDS);
    if total <= FRAMES {
        let mut view: Vec<[f32; BANDS]> = mel.to_vec();
        view.resize(FRAMES, [0.0; BANDS]);
        for _ in 0..VIEWS {
            out.extend(view.iter().flatten());
        }
        return out;
    }
    let third = (total - FRAMES) / 3;
    let starts = [
        third / 2,
        third + third / 2,
        (total - FRAMES).saturating_sub(third / 2),
    ];
    out.extend(squeeze(mel).iter().flatten());
    for start in starts {
        out.extend(mel[start..start + FRAMES].iter().flatten());
    }
    out
}

/// The whole spectrogram resampled to `FRAMES` frames by linear
/// interpolation, first and last frames kept.
fn squeeze(mel: &[[f32; BANDS]]) -> Vec<[f32; BANDS]> {
    let last = mel.len() - 1;
    let step = last as f64 / (FRAMES - 1) as f64;
    (0..FRAMES)
        .map(|i| {
            let at = i as f64 * step;
            let lo = (at.floor() as usize).min(last);
            let hi = (lo + 1).min(last);
            let t = (at - lo as f64) as f32;
            std::array::from_fn(|b| mel[lo][b] + (mel[hi][b] - mel[lo][b]) * t)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirroring_skips_the_edge() {
        assert_eq!(reflect(-1, 5), 1);
        assert_eq!(reflect(-2, 5), 2);
        assert_eq!(reflect(5, 5), 3);
        assert_eq!(reflect(2, 5), 2);
    }

    #[test]
    fn filters_rise_and_fall_between_their_neighbours() {
        let f = filterbank();
        assert_eq!(f.len(), BANDS);
        for band in &f {
            let peak = band.iter().copied().fold(0.0f32, f32::max);
            assert!(peak > 0.0 && peak <= 1.0, "every band has a peak");
        }
        // Nothing below 50 Hz or above 14 kHz.
        let bin_hz = f64::from(RATE) / FFT as f64;
        let below = (LOW_HZ / bin_hz).floor() as usize;
        let above = (HIGH_HZ / bin_hz).ceil() as usize;
        assert!(f.iter().all(|b| b[..=below].iter().all(|&w| w == 0.0)));
        assert!(f.iter().all(|b| b[above..].iter().all(|&w| w == 0.0)));
    }

    #[test]
    fn a_tone_lights_the_band_holding_it() {
        let tone: Vec<f32> = (0..RATE as usize)
            .map(|i| (2.0 * PI * 1000.0 * i as f64 / f64::from(RATE)).sin() as f32)
            .collect();
        let mel = log_mel(&tone);
        assert_eq!(mel.len(), 1 + tone.len() / HOP);
        let middle = mel[mel.len() / 2];
        let loudest = (0..BANDS)
            .max_by(|&a, &b| middle[a].total_cmp(&middle[b]))
            .unwrap();
        let f = filterbank();
        let bin = (1000.0 * FFT as f64 / f64::from(RATE)).round() as usize;
        let expected = (0..BANDS)
            .max_by(|&a, &b| f[a][bin].total_cmp(&f[b][bin]))
            .unwrap();
        assert_eq!(loudest, expected);
    }

    #[test]
    fn a_short_track_repeats_to_ten_seconds_and_fills_four_views() {
        let out = features(&[0.1; 1000]);
        assert_eq!(out.len(), VIEWS * FRAMES * BANDS);
        let view = FRAMES * BANDS;
        assert_eq!(out[..view], out[view..2 * view]);
    }

    #[test]
    fn a_long_track_gives_a_squeezed_view_and_three_excerpts() {
        let mel: Vec<[f32; BANDS]> = (0..4000).map(|i| [i as f32; BANDS]).collect();
        let out = views(&mel);
        let frame = |v: usize, f: usize| out[(v * FRAMES + f) * BANDS];
        assert!(frame(0, 0).abs() < 1e-6);
        assert!((frame(0, FRAMES - 1) - 3999.0).abs() < 1e-3);
        // third = (4000 - 1001) / 3 = 999.
        assert!((frame(1, 0) - 499.0).abs() < 1e-6);
        assert!((frame(2, 0) - 1498.0).abs() < 1e-6);
        assert!((frame(3, 0) - 2500.0).abs() < 1e-6);
    }

    /// The log-mel as first written: the mirrored signal copied whole first.
    fn log_mel_with_a_padded_copy(audio: &[f32]) -> Vec<[f32; BANDS]> {
        let half = FFT / 2;
        let padded: Vec<f32> = (0..audio.len() + FFT)
            .map(|i| audio[reflect(i as isize - half as isize, audio.len())])
            .collect();
        let window: Vec<f32> = (0..FFT)
            .map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / FFT as f64).cos()) as f32)
            .collect();
        let filters = filterbank();
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
        let (mut input, mut output) = (fft.make_input_vec(), fft.make_output_vec());
        let mut scratch = fft.make_scratch_vec();
        let mut power = vec![0.0f32; FFT / 2 + 1];
        (0..=audio.len() / HOP)
            .map(|f| {
                let frame = &padded[f * HOP..f * HOP + FFT];
                for ((x, s), w) in input.iter_mut().zip(frame).zip(&window) {
                    *x = s * w;
                }
                fft.process_with_scratch(&mut input, &mut output, &mut scratch)
                    .expect("buffer sizes come from the plan");
                for (p, c) in power.iter_mut().zip(&output) {
                    *p = c.norm_sqr();
                }
                std::array::from_fn(|b| {
                    let energy: f32 = filters[b].iter().zip(&power).map(|(w, p)| w * p).sum();
                    10.0 * energy.max(FLOOR).log10()
                })
            })
            .collect()
    }

    #[test]
    fn the_log_mel_needs_no_padded_copy_and_is_the_same_to_the_bit() {
        for len in [3, 700, 5_000, 30_001] {
            let audio: Vec<f32> = (0..len).map(|i| (i as f32 * 0.07).sin() * 0.3).collect();
            let (now, before) = (log_mel(&audio), log_mel_with_a_padded_copy(&audio));
            assert_eq!(now.len(), before.len(), "{len}");
            assert!(
                now.iter()
                    .flatten()
                    .zip(before.iter().flatten())
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "{len}"
            );
        }
    }

    #[test]
    fn features_of_a_long_signal_are_those_of_its_log_mel() {
        let audio: Vec<f32> = (0..VIEW_SAMPLES + 12_345)
            .map(|i| (i as f32 * 0.031).sin() * 0.3)
            .collect();
        assert_eq!(features(&audio), views(&log_mel_with_a_padded_copy(&audio)));
    }
}
