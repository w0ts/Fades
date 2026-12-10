//! Splitting a spectrogram into its sustained part (what holds steady over
//! time: chords, pads, held notes) and its struck part (what spreads over
//! frequency in a moment: drums), by median filtering along each direction.

use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

use super::spectra::{FFT, HOP, hann, stft};

/// Width of both median filters, in frames and in bins.
const KERNEL: usize = 31;

/// The analysed stretch for the tonal share: 30 seconds around the middle.
const TONAL_WINDOW_S: usize = 30;

/// An index outside `0..len` mirrored back with the edge repeated:
/// `-1` reads `0`, `len` reads `len - 1`.
fn mirror(i: isize, len: usize) -> usize {
    let len = len as isize;
    let period = 2 * len;
    let i = i.rem_euclid(period);
    (if i < len { i } else { period - 1 - i }) as usize
}

/// Each value replaced by the median of the `KERNEL` values around it in
/// `series`, the series mirrored at its ends.
///
/// The window slides: kept sorted, it loses its oldest value and takes the
/// next one, so the middle value is read at once (the same value a fresh
/// sort of the window gives).
fn median_filter(series: &[f32]) -> Vec<f32> {
    let half = (KERNEL / 2) as isize;
    let len = series.len();
    let at = |i: isize| series[mirror(i, len)];
    let mut sorted: Vec<f32> = (0..KERNEL as isize).map(|k| at(k - half)).collect();
    sorted.sort_unstable_by(f32::total_cmp);
    let mut out = Vec::with_capacity(len);
    for i in 0..len as isize {
        if i > 0 {
            let (gone, new) = (at(i - 1 - half), at(i + half));
            if let Ok(g) = sorted.binary_search_by(|v| v.total_cmp(&gone)) {
                sorted.remove(g);
            }
            let place = sorted.partition_point(|v| v.total_cmp(&new).is_lt());
            sorted.insert(place, new);
        }
        out.push(sorted[KERNEL / 2]);
    }
    out
}

/// The sustained and struck magnitudes of `s` (frames of bins): medians
/// along time and along frequency.
fn split(s: &[Vec<f32>]) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
    let (frames, bins) = (s.len(), s.first().map_or(0, Vec::len));
    let mut sustained = vec![vec![0.0f32; bins]; frames];
    let mut series = vec![0.0f32; frames];
    for k in 0..bins {
        for (t, v) in series.iter_mut().enumerate() {
            *v = s[t][k];
        }
        for (t, v) in median_filter(&series).into_iter().enumerate() {
            sustained[t][k] = v;
        }
    }
    let struck = s.iter().map(|frame| median_filter(frame)).collect();
    (sustained, struck)
}

/// The share of `x` against `other`, both squared; half each where both
/// are silent.
fn soft_share(x: f32, other: f32) -> f32 {
    let z = x.max(other);
    if z < f32::MIN_POSITIVE {
        return 0.5;
    }
    let (a, b) = ((x / z).powi(2), (other / z).powi(2));
    a / (a + b)
}

/// The sustained part of a magnitude spectrogram (frames of bins).
pub fn sustained_part(s: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let (sustained, struck) = split(s);
    s.iter()
        .zip(sustained.iter().zip(&struck))
        .map(|(frame, (h, p))| {
            frame
                .iter()
                .zip(h.iter().zip(p))
                .map(|(m, (h, p))| m * soft_share(*h, *p))
                .collect()
        })
        .collect()
}

/// The signal back from its spectrum frames (as [`stft`] made them, with a
/// Hann window), `len` samples long: the frames overlapped and added, each
/// sample divided by the window energy that reached it.
fn inverse(frames: &[Vec<Complex<f32>>], len: usize) -> Vec<f64> {
    let window = hann(FFT);
    let plan = RealFftPlanner::<f64>::new().plan_fft_inverse(FFT);
    let (mut input, mut output) = (plan.make_input_vec(), plan.make_output_vec());
    let mut scratch = plan.make_scratch_vec();
    let mut sum = vec![0.0f64; len];
    let mut energy = vec![0.0f64; len];
    let half = (FFT / 2) as isize;
    for (f, frame) in frames.iter().enumerate() {
        for (i, c) in input.iter_mut().zip(frame) {
            *i = Complex::new(f64::from(c.re), f64::from(c.im));
        }
        input[0].im = 0.0;
        input[FFT / 2].im = 0.0;
        plan.process_with_scratch(&mut input, &mut output, &mut scratch)
            .expect("buffer sizes come from the plan");
        let start = (f * HOP) as isize - half;
        for k in 0..FFT {
            let Ok(i) = usize::try_from(start + k as isize) else {
                continue;
            };
            if i >= len {
                break;
            }
            sum[i] += window[k] * output[k] / FFT as f64;
            energy[i] += window[k] * window[k];
        }
    }
    sum.iter()
        .zip(&energy)
        .map(|(s, e)| {
            if *e > f64::from(f32::MIN_POSITIVE) {
                s / e
            } else {
                *s
            }
        })
        .collect()
}

fn rms(x: &[f64]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f64>() / x.len() as f64).sqrt()
}

/// How tonal the middle of the track is, 0 to 1: the level of its sustained
/// part against the level of both parts, over `TONAL_WINDOW_S` seconds
/// around the middle.
pub fn tonal_share(y: &[f32], rate: u32) -> f64 {
    let rate = rate as usize;
    let half = rate * TONAL_WINDOW_S / 2;
    let mid = y.len() / 2;
    let segment = if y.len() > rate {
        &y[mid.saturating_sub(half)..(mid + half).min(y.len())]
    } else {
        y
    };
    let spectrum = stft(segment, FFT, HOP, &hann(FFT));
    let magnitudes: Vec<Vec<f32>> = spectrum
        .iter()
        .map(|f| f.iter().map(|c| c.norm()).collect())
        .collect();
    let (sustained, struck) = split(&magnitudes);
    let part = |pick_sustained: bool| -> Vec<Vec<Complex<f32>>> {
        spectrum
            .iter()
            .zip(sustained.iter().zip(&struck))
            .map(|(frame, (h, p))| {
                frame
                    .iter()
                    .zip(h.iter().zip(p))
                    .map(|(c, (h, p))| {
                        let share = if pick_sustained {
                            soft_share(*h, *p)
                        } else {
                            soft_share(*p, *h)
                        };
                        c * share
                    })
                    .collect()
            })
            .collect()
    };
    let tonal = rms(&inverse(&part(true), segment.len()));
    let struck = rms(&inverse(&part(false), segment.len()));
    tonal / (tonal + struck + 1e-8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn median(window: &mut [f32]) -> f32 {
        let mid = window.len() / 2;
        *window.select_nth_unstable_by(mid, f32::total_cmp).1
    }

    /// [`median_filter`] as first written: each window gathered and its
    /// middle value selected afresh.
    fn median_filter_fresh(series: &[f32]) -> Vec<f32> {
        let half = (KERNEL / 2) as isize;
        let mut window = vec![0.0f32; KERNEL];
        (0..series.len() as isize)
            .map(|i| {
                for (k, w) in window.iter_mut().enumerate() {
                    *w = series[mirror(i - half + k as isize, series.len())];
                }
                median(&mut window)
            })
            .collect()
    }

    #[test]
    fn the_sliding_median_equals_a_fresh_one_bit_for_bit() {
        let mut x = 0x7f4a_7c15u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        let noise: Vec<f32> = (0..2_000)
            .map(|_| next() as f32 / u32::MAX as f32)
            .collect();
        // Few distinct values, both zeros among them: ties everywhere.
        let ties: Vec<f32> = (0..500)
            .map(|_| [0.0, -0.0, 1.0, 0.5, 1.0][next() as usize % 5])
            .collect();
        for series in [
            &noise[..],
            &noise[..1],
            &noise[..7],
            &noise[..31],
            &noise[..32],
            &ties[..],
        ] {
            let bits = |v: Vec<f32>| -> Vec<u32> { v.iter().map(|x| x.to_bits()).collect() };
            assert_eq!(
                bits(median_filter(series)),
                bits(median_filter_fresh(series)),
                "{} values",
                series.len()
            );
        }
    }

    #[test]
    fn the_mirror_repeats_the_edge() {
        assert_eq!(mirror(-1, 5), 0);
        assert_eq!(mirror(-2, 5), 1);
        assert_eq!(mirror(5, 5), 4);
        assert_eq!(mirror(6, 5), 3);
        assert_eq!(mirror(3, 5), 3);
    }

    #[test]
    fn the_median_ignores_a_spike() {
        let mut series = vec![1.0f32; 40];
        series[20] = 50.0;
        assert!(
            median_filter(&series)
                .iter()
                .all(|v| (*v - 1.0).abs() < 1e-6)
        );
    }

    #[test]
    fn shares_split_evenly_on_silence() {
        assert_eq!(soft_share(0.0, 0.0), 0.5);
        assert!((soft_share(3.0, 1.0) - 0.9).abs() < 1e-6);
        assert!((soft_share(3.0, 1.0) + soft_share(1.0, 3.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_frame_round_trip_gives_the_signal_back() {
        let y: Vec<f32> = (0..9000).map(|i| ((i as f32) * 0.01).sin()).collect();
        let back = inverse(&stft(&y, FFT, HOP, &hann(FFT)), y.len());
        let worst = y
            .iter()
            .zip(&back)
            .map(|(a, b)| (f64::from(*a) - b).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-4, "{worst}");
    }

    #[test]
    fn a_tone_is_tonal_and_clicks_are_not() {
        let rate = 22_050u32;
        let tone: Vec<f32> = (0..rate as usize * 4)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin())
            .collect();
        assert!(tonal_share(&tone, rate) > 0.9);
        let clicks: Vec<f32> = (0..rate as usize * 4)
            .map(|i| if i % 11_025 == 0 { 1.0 } else { 0.0 })
            .collect();
        assert!(tonal_share(&clicks, rate) < 0.3);
    }
}
