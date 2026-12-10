//! Spectrograms of the analysis signal: frames centred every hop (the signal
//! padded with silence at both ends), a periodic Hann window, magnitudes; and
//! the mel bands, decibels and cepstrum built on them.

use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

/// Window and hop of every spectrogram here, in samples.
pub const FFT: usize = 2048;
pub const HOP: usize = 512;
/// Mel bands of the onset envelope and the cepstrum.
pub const MELS: usize = 128;
/// The quietest power kept before the logarithm.
const AMIN: f64 = 1e-10;
/// The range kept below the loudest cell, in dB.
const TOP_DB: f64 = 80.0;

/// Frames that `len` samples give with the signal centred.
pub fn frame_count(len: usize, hop: usize) -> usize {
    1 + len / hop
}

/// A periodic Hann window.
pub fn hann(n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos())
        .collect()
}

/// The complex spectrum of each frame (`fft / 2 + 1` bins), frames centred
/// every `hop` samples, silence beyond both ends, through `window`
/// (`fft` values).
pub fn stft(y: &[f32], fft: usize, hop: usize, window: &[f64]) -> Vec<Vec<Complex<f32>>> {
    let plan = RealFftPlanner::<f32>::new().plan_fft_forward(fft);
    let (mut input, mut output) = (plan.make_input_vec(), plan.make_output_vec());
    let mut scratch = plan.make_scratch_vec();
    let half = (fft / 2) as isize;
    (0..frame_count(y.len(), hop))
        .map(|f| {
            let start = (f * hop) as isize - half;
            for (k, x) in input.iter_mut().enumerate() {
                let i = start + k as isize;
                let s = usize::try_from(i).ok().and_then(|i| y.get(i)).copied();
                *x = s.map_or(0.0, |s| (f64::from(s) * window[k]) as f32);
            }
            plan.process_with_scratch(&mut input, &mut output, &mut scratch)
                .expect("buffer sizes come from the plan");
            output.clone()
        })
        .collect()
}

/// Magnitudes of [`stft`] with the analysis window and hop.
pub fn magnitudes(y: &[f32]) -> Vec<Vec<f32>> {
    stft(y, FFT, HOP, &hann(FFT))
        .into_iter()
        .map(|frame| frame.iter().map(|c| c.norm()).collect())
        .collect()
}

/// The centre frequency of each bin of an `fft`-point spectrum.
pub fn bin_hz(k: usize, rate: f64, fft: usize) -> f64 {
    k as f64 * rate / fft as f64
}

fn hz_to_mel(hz: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let step = 6.4f64.ln() / 27.0;
    if hz >= min_log_hz {
        min_log_mel + (hz / min_log_hz).ln() / step
    } else {
        hz / f_sp
    }
}

fn mel_to_hz(mel: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let step = 6.4f64.ln() / 27.0;
    if mel >= min_log_mel {
        min_log_hz * (step * (mel - min_log_mel)).exp()
    } else {
        f_sp * mel
    }
}

/// `MELS` triangular filters from 0 Hz to half the rate, on the
/// linear-then-logarithmic mel scale, each scaled to unit area.
pub fn mel_filters(rate: f64, fft: usize) -> Vec<Vec<f32>> {
    let bins = fft / 2 + 1;
    let (lo, hi) = (hz_to_mel(0.0), hz_to_mel(rate / 2.0));
    let points: Vec<f64> = (0..MELS + 2)
        .map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (MELS + 1) as f64))
        .collect();
    (0..MELS)
        .map(|m| {
            let (left, centre, right) = (points[m], points[m + 1], points[m + 2]);
            let area = 2.0 / (right - left);
            (0..bins)
                .map(|k| {
                    let f = bin_hz(k, rate, fft);
                    let rise = (f - left) / (centre - left);
                    let fall = (right - f) / (right - centre);
                    ((rise.min(fall).max(0.0) * area) as f32).max(0.0)
                })
                .collect()
        })
        .collect()
}

/// Mel power in dB, frame by frame: the power spectrum through
/// [`mel_filters`], cut `TOP_DB` below the loudest cell.
pub fn mel_db(magnitudes: &[Vec<f32>], rate: f64) -> Vec<Vec<f32>> {
    let filters = mel_filters(rate, FFT);
    // Each filter is zero outside its triangle: summing only the stretch
    // from its first to its last weight above zero gives the same sums.
    let spans: Vec<(usize, &[f32])> = filters.iter().map(|w| nonzero(w)).collect();
    let mut db: Vec<Vec<f32>> = magnitudes
        .iter()
        .map(|frame| {
            let power: Vec<f32> = frame.iter().map(|m| m * m).collect();
            spans
                .iter()
                .map(|&(start, w)| {
                    let e: f64 = w
                        .iter()
                        .zip(power.get(start..).unwrap_or_default())
                        .map(|(a, b)| f64::from(*a) * f64::from(*b))
                        .sum();
                    (10.0 * f64::from(e as f32).max(AMIN).log10()) as f32
                })
                .collect()
        })
        .collect();
    let top = db
        .iter()
        .flatten()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let floor = (f64::from(top) - TOP_DB) as f32;
    for v in db.iter_mut().flatten() {
        *v = v.max(floor);
    }
    db
}

/// Where `weights` starts being above zero, and the weights from there to
/// the last one above zero (none when all are zero).
fn nonzero(weights: &[f32]) -> (usize, &[f32]) {
    let start = weights.iter().position(|w| *w > 0.0).unwrap_or(0);
    let end = weights
        .iter()
        .rposition(|w| *w > 0.0)
        .map_or(start, |e| e + 1);
    (start, &weights[start..end])
}

/// The first `n` coefficients of the orthonormal type-II cosine transform
/// of each frame.
pub fn cepstrum(db: &[Vec<f32>], n: usize) -> Vec<Vec<f32>> {
    let size = MELS;
    let table: Vec<Vec<f64>> = (0..n)
        .map(|k| {
            let scale = if k == 0 {
                (1.0 / size as f64).sqrt()
            } else {
                (2.0 / size as f64).sqrt()
            };
            (0..size)
                .map(|i| {
                    scale
                        * (std::f64::consts::PI * k as f64 * (2 * i + 1) as f64 / (2 * size) as f64)
                            .cos()
                })
                .collect()
        })
        .collect();
    db.iter()
        .map(|frame| {
            table
                .iter()
                .map(|row| {
                    row.iter()
                        .zip(frame)
                        .map(|(c, x)| c * f64::from(*x))
                        .sum::<f64>() as f32
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`mel_db`] as first written: every filter over every bin.
    fn mel_db_dense(magnitudes: &[Vec<f32>], rate: f64) -> Vec<Vec<f32>> {
        let filters = mel_filters(rate, FFT);
        let mut db: Vec<Vec<f32>> = magnitudes
            .iter()
            .map(|frame| {
                let power: Vec<f32> = frame.iter().map(|m| m * m).collect();
                filters
                    .iter()
                    .map(|w| {
                        let e: f64 = w
                            .iter()
                            .zip(&power)
                            .map(|(a, b)| f64::from(*a) * f64::from(*b))
                            .sum();
                        (10.0 * f64::from(e as f32).max(AMIN).log10()) as f32
                    })
                    .collect()
            })
            .collect();
        let top = db
            .iter()
            .flatten()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        let floor = (f64::from(top) - TOP_DB) as f32;
        for v in db.iter_mut().flatten() {
            *v = v.max(floor);
        }
        db
    }

    #[test]
    fn mel_bands_over_their_triangles_only_give_the_same_decibels_bit_for_bit() {
        let mut x = 0x9e37_79b9u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as f32 / u32::MAX as f32
        };
        let mut frames: Vec<Vec<f32>> = (0..40)
            .map(|_| (0..=FFT / 2).map(|_| next() * 30.0).collect())
            .collect();
        frames.push(vec![0.0; FFT / 2 + 1]);
        let bits =
            |db: Vec<Vec<f32>>| -> Vec<u32> { db.iter().flatten().map(|v| v.to_bits()).collect() };
        for rate in [22_050.0, 44_100.0] {
            assert_eq!(
                bits(mel_db(&frames, rate)),
                bits(mel_db_dense(&frames, rate))
            );
        }
    }

    #[test]
    fn the_mel_scale_turns_logarithmic_above_a_kilohertz() {
        assert!((hz_to_mel(1000.0) - 15.0).abs() < 1e-9);
        for hz in [50.0, 700.0, 1000.0, 4000.0, 11_025.0] {
            assert!((mel_to_hz(hz_to_mel(hz)) - hz).abs() < 1e-6);
        }
    }

    #[test]
    fn frames_are_centred_every_hop() {
        let y = vec![0.0f32; 5000];
        assert_eq!(magnitudes(&y).len(), 1 + 5000 / HOP);
        assert_eq!(magnitudes(&y)[0].len(), FFT / 2 + 1);
    }

    #[test]
    fn a_tone_peaks_in_its_bin() {
        let rate = 22_050.0;
        let bin = 100;
        let hz = bin_hz(bin, rate, FFT);
        let y: Vec<f32> = (0..20_000)
            .map(|i| (2.0 * std::f64::consts::PI * hz * f64::from(i) / rate).sin() as f32)
            .collect();
        let m = magnitudes(&y);
        let frame = &m[m.len() / 2];
        let loudest = (0..frame.len())
            .max_by(|&a, &b| frame[a].total_cmp(&frame[b]))
            .unwrap();
        assert_eq!(loudest, bin);
    }

    #[test]
    fn decibels_stop_eighty_below_the_top() {
        let m = vec![vec![1.0f32; FFT / 2 + 1], vec![0.0; FFT / 2 + 1]];
        let db = mel_db(&m, 22_050.0);
        let top = db[0].iter().copied().fold(f32::MIN, f32::max);
        assert!(db[1].iter().all(|v| (*v - (top - 80.0)).abs() < 1e-3));
    }

    #[test]
    fn the_cosine_transform_keeps_energy() {
        let frame: Vec<f32> = (0..MELS).map(|i| (i as f32 * 0.37).sin()).collect();
        let c = cepstrum(std::slice::from_ref(&frame), MELS);
        let e_in: f64 = frame.iter().map(|x| f64::from(*x).powi(2)).sum();
        let e_out: f64 = c[0].iter().map(|x| f64::from(*x).powi(2)).sum();
        assert!((e_in - e_out).abs() < 1e-3);
    }
}
