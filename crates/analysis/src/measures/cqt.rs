//! A constant-Q spectrogram of the low end: semitone bins, each read
//! through a windowed complex tone as long as its own period needs. The
//! signal is first brought down to a rate that just holds the top bin, then
//! halved for each lower octave, so every filter stays short.

use std::f64::consts::PI;

use realfft::num_complex::Complex;
use rustfft::FftPlanner;

use super::spectra::stft;

/// Bins per octave: semitones.
pub const PER_OCTAVE: usize = 12;
/// The share of each filter's spectrum (by magnitude) left out, the
/// smallest values first.
const SPARSITY: f64 = 0.01;
/// The width of a Hann window's main lobe, in bins.
const HANN_BANDWIDTH: f64 = 1.500_183_105_468_75;
/// The anti-alias filter: passes everything below this share of the new
/// Nyquist frequency, blocks everything above it.
const PASS: f64 = 0.913;
/// Stop-band attenuation of the anti-alias filter, in dB.
const ATTENUATION_DB: f64 = 110.0;

/// The low-pass filter taps for keeping one sample in `factor`.
fn lowpass(factor: usize) -> Vec<f64> {
    let nyquist = 0.5 / factor as f64;
    let (pass, stop) = (PASS * nyquist, nyquist);
    let cutoff = f64::midpoint(pass, stop);
    let width = 2.0 * PI * (stop - pass);
    let half = ((ATTENUATION_DB - 8.0) / (2.285 * width) / 2.0).ceil() as isize;
    let beta = 0.1102 * (ATTENUATION_DB - 8.7);
    let i0 = |x: f64| {
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-12 * sum {
            term *= (x / (2.0 * k)).powi(2);
            sum += term;
            k += 1.0;
        }
        sum
    };
    let norm = i0(beta);
    let mut taps: Vec<f64> = (-half..=half)
        .map(|t| {
            let t = t as f64;
            let sinc = if t == 0.0 {
                2.0 * cutoff
            } else {
                (2.0 * PI * cutoff * t).sin() / (PI * t)
            };
            let r = t / half as f64;
            sinc * i0(beta * (1.0 - r * r).max(0.0).sqrt()) / norm
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    for t in &mut taps {
        *t /= sum;
    }
    taps
}

/// `y` at `1 / factor` of its rate, `ceil(len / factor)` samples, scaled by
/// `sqrt(factor)` so a filter's response keeps its size.
pub fn downsample(y: &[f32], factor: usize) -> Vec<f32> {
    let taps = lowpass(factor);
    let half = (taps.len() / 2) as isize;
    let gain = (factor as f64).sqrt();
    let len = y.len().div_ceil(factor);
    let edge = |j: usize| {
        let centre = (j * factor) as isize;
        let from = (centre - half).max(0);
        let to = (centre + half).min(y.len() as isize - 1);
        let mut acc = 0.0f64;
        for i in from..=to {
            acc += taps[(i - centre + half) as usize] * f64::from(y[i as usize]);
        }
        (acc * gain) as f32
    };
    // The whole of the taps over the signal, from sample `j * factor - half`.
    let inside = |j: usize| {
        let first = usize::try_from((j * factor) as isize - half).ok()?;
        y.get(first..first + taps.len())
    };
    let mut out = Vec::with_capacity(len);
    let mut j = 0;
    while j < len {
        // Four samples side by side, each summed in the same order as
        // alone: the same result to the bit.
        if j + 4 <= len
            && let [Some(a), Some(b), Some(c), Some(d)] =
                std::array::from_fn::<_, 4, _>(|i| inside(j + i))
        {
            let mut acc = [0.0f64; 4];
            for (k, t) in taps.iter().enumerate() {
                acc[0] += t * f64::from(a[k]);
                acc[1] += t * f64::from(b[k]);
                acc[2] += t * f64::from(c[k]);
                acc[3] += t * f64::from(d[k]);
            }
            out.extend(acc.map(|a| (a * gain) as f32));
            j += 4;
            continue;
        }
        out.push(edge(j));
        j += 1;
    }
    out
}

/// Bin frequencies from `low` Hz, `count` semitones up.
fn frequencies(low: f64, count: usize) -> Vec<f64> {
    (0..count)
        .map(|i| low * 2f64.powf(i as f64 / PER_OCTAVE as f64))
        .collect()
}

/// Each bin's bandwidth as a share of its frequency.
fn relative_bandwidth(freqs: &[f64]) -> Vec<f64> {
    let n = freqs.len();
    let logf: Vec<f64> = freqs.iter().map(|f| f.log2()).collect();
    (0..n)
        .map(|i| {
            let per_octave = if i == 0 {
                1.0 / (logf[1] - logf[0])
            } else if i == n - 1 {
                1.0 / (logf[n - 1] - logf[n - 2])
            } else {
                2.0 / (logf[i + 1] - logf[i - 1])
            };
            let r = 2f64.powf(2.0 / per_octave);
            (r - 1.0) / (r + 1.0)
        })
        .collect()
}

/// Filter lengths in samples at `rate`, and the highest frequency any
/// filter reaches.
fn lengths(freqs: &[f64], alpha: &[f64], rate: f64) -> (Vec<f64>, f64) {
    let lengths = freqs
        .iter()
        .zip(alpha)
        .map(|(f, a)| rate / (a * f))
        .collect();
    let cutoff = freqs
        .iter()
        .zip(alpha)
        .map(|(f, a)| f * (1.0 + 0.5 * HANN_BANDWIDTH * a))
        .fold(0.0, f64::max);
    (lengths, cutoff)
}

/// The spectra of the filters of `freqs` at `rate`, with the transform size.
fn filter_spectra(freqs: &[f64], alpha: &[f64], rate: f64) -> (Vec<Vec<Complex<f32>>>, usize) {
    let (lengths, _) = lengths(freqs, alpha, rate);
    let longest = lengths.iter().copied().fold(0.0, f64::max);
    let size = 2f64.powf(longest.log2().ceil()) as usize;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(size);
    let spectra = lengths
        .iter()
        .zip(freqs)
        .map(|(&len, &f)| {
            let (start, end) = ((-len / 2.0).floor() as i64, (len / 2.0).floor() as i64);
            let n = (end - start) as usize;
            let window = super::spectra::hann(n);
            let total: f64 = window.iter().sum();
            let pad = (size - n) / 2;
            let mut buffer = vec![Complex::new(0.0f32, 0.0); size];
            for (k, a) in (start..end).enumerate() {
                let phase = a as f64 * 2.0 * PI * f / rate;
                let value = Complex::new(phase.cos(), phase.sin()) * (window[k] / total);
                let value = Complex::new(value.re as f32, value.im as f32);
                buffer[pad + k] = value * (len / size as f64) as f32;
            }
            fft.process(&mut buffer);
            buffer.truncate(size / 2 + 1);
            sparsify(&mut buffer);
            buffer
        })
        .collect();
    (spectra, size)
}

/// Zeroes the smallest values of `row` whose magnitudes add up to less than
/// `SPARSITY` of the row's.
fn sparsify(row: &mut [Complex<f32>]) {
    let mags: Vec<f32> = row.iter().map(|c| c.norm()).collect();
    let total: f32 = mags.iter().sum();
    let mut sorted = mags.clone();
    sorted.sort_by(f32::total_cmp);
    let mut running = 0.0f32;
    let mut threshold = sorted[0];
    for v in &sorted {
        running += v / total;
        if running >= SPARSITY as f32 {
            threshold = *v;
            break;
        }
    }
    for (c, m) in row.iter_mut().zip(&mags) {
        if *m < threshold {
            *c = Complex::new(0.0, 0.0);
        }
    }
}

/// Magnitudes of the bins of `count` semitones from `low` Hz, frames every
/// `hop` samples of `y` (at `rate`): frames of bins, lowest bin first.
pub fn magnitudes(y: &[f32], rate: f64, hop: usize, low: f64, count: usize) -> Vec<Vec<f32>> {
    let octaves = count.div_ceil(PER_OCTAVE);
    let freqs = frequencies(low, count);
    let alpha = relative_bandwidth(&freqs);
    let (_, cutoff) = lengths(&freqs, &alpha, rate);
    let nyquist = rate / 2.0;
    let by_cutoff = (((nyquist / cutoff).log2().ceil() as i64 - 1).max(0) - 1).max(0);
    let by_hop = (i64::from(hop.trailing_zeros()) - octaves as i64 + 1).max(0);
    let early = by_cutoff.min(by_hop) as u32;
    let (mut y, mut rate_now, mut hop_now) = (y.to_vec(), rate, hop);
    if early > 0 {
        let factor = 2usize.pow(early);
        y = downsample(&y, factor);
        rate_now /= factor as f64;
        hop_now /= factor;
    }
    let base_rate = rate_now;
    let mut per_octave: Vec<Vec<Vec<Complex<f32>>>> = Vec::new();
    for octave in 0..octaves {
        let top = count - PER_OCTAVE.min(count) * octave;
        let bottom = top.saturating_sub(PER_OCTAVE);
        let (spectra, size) = filter_spectra(&freqs[bottom..top], &alpha[bottom..top], rate_now);
        let gain = (base_rate / rate_now).sqrt() as f32;
        let frames = stft(&y, size, hop_now, &vec![1.0; size]);
        per_octave.push(
            frames
                .iter()
                .map(|frame| {
                    spectra
                        .iter()
                        .map(|filter| {
                            filter
                                .iter()
                                .zip(frame)
                                .map(|(a, b)| a * b)
                                .sum::<Complex<f32>>()
                                * gain
                        })
                        .collect()
                })
                .collect(),
        );
        if hop_now % 2 == 0 {
            hop_now /= 2;
            rate_now /= 2.0;
            y = downsample(&y, 2);
        }
    }
    let frames = per_octave.iter().map(Vec::len).min().unwrap_or(0);
    let (all_lengths, _) = lengths(&freqs, &alpha, base_rate);
    (0..frames)
        .map(|t| {
            let mut column: Vec<f32> = per_octave
                .iter()
                .rev()
                .flat_map(|octave| octave[t].iter().map(|c| c.norm()))
                .collect();
            column.drain(..column.len() - count);
            column
                .iter()
                .zip(&all_lengths)
                .map(|(m, l)| (f64::from(*m) / l.sqrt()) as f32)
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`downsample`] as first written: every sample summed on its own.
    fn downsample_one_by_one(y: &[f32], factor: usize) -> Vec<f32> {
        let taps = lowpass(factor);
        let half = (taps.len() / 2) as isize;
        let gain = (factor as f64).sqrt();
        (0..y.len().div_ceil(factor))
            .map(|j| {
                let centre = (j * factor) as isize;
                let from = (centre - half).max(0);
                let to = (centre + half).min(y.len() as isize - 1);
                let mut acc = 0.0f64;
                for i in from..=to {
                    acc += taps[(i - centre + half) as usize] * f64::from(y[i as usize]);
                }
                (acc * gain) as f32
            })
            .collect()
    }

    #[test]
    fn downsampling_four_at_a_time_gives_the_same_samples_bit_for_bit() {
        let mut x = 0x1b87_3593u32;
        let noise: Vec<f32> = (0..20_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as f32 / u32::MAX as f32 - 0.5
            })
            .collect();
        for factor in [2, 4, 32] {
            for y in [&noise[..], &noise[..50], &noise[..1]] {
                let bits = |v: Vec<f32>| -> Vec<u32> { v.iter().map(|s| s.to_bits()).collect() };
                assert_eq!(
                    bits(downsample(y, factor)),
                    bits(downsample_one_by_one(y, factor)),
                    "factor {factor}, {} samples",
                    y.len()
                );
            }
        }
    }

    #[test]
    fn downsampling_keeps_low_tones_and_drops_high_ones() {
        let rate = 22_050.0;
        let tone = |hz: f64| -> Vec<f32> {
            (0..rate as usize * 2)
                .map(|i| (2.0 * PI * hz * i as f64 / rate).sin() as f32)
                .collect()
        };
        let level = |y: &[f32]| {
            let mid = &y[y.len() / 4..3 * y.len() / 4];
            (mid.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / mid.len() as f64).sqrt()
        };
        let low = downsample(&tone(60.0), 32);
        assert_eq!(low.len(), (rate as usize * 2).div_ceil(32));
        let expected = (0.5f64).sqrt() * 32f64.sqrt();
        assert!(
            (level(&low) - expected).abs() < 1e-3 * expected,
            "{}",
            level(&low)
        );
        let high = downsample(&tone(2000.0), 32);
        assert!(level(&high) < 1e-4, "{}", level(&high));
    }

    #[test]
    fn a_bass_note_lights_its_bin() {
        let rate = 22_050.0;
        let low = 32.703_195_662_574_83;
        // A2 = 110 Hz: 21 semitones above C1.
        let y: Vec<f32> = (0..rate as usize * 6)
            .map(|i| (2.0 * PI * 110.0 * i as f64 / rate).sin() as f32)
            .collect();
        let m = magnitudes(&y, rate, 512, low, 24);
        assert_eq!(m[0].len(), 24);
        let frame = &m[m.len() / 2];
        let loudest = (0..24)
            .max_by(|&a, &b| frame[a].total_cmp(&frame[b]))
            .unwrap();
        assert_eq!(loudest, 21);
        // E1 = 41.2 Hz: 4 semitones up, in the lower octave.
        let y: Vec<f32> = (0..rate as usize * 6)
            .map(|i| (2.0 * PI * 41.203 * i as f64 / rate).sin() as f32)
            .collect();
        let m = magnitudes(&y, rate, 512, low, 24);
        let frame = &m[m.len() / 2];
        let loudest = (0..24)
            .max_by(|&a, &b| frame[a].total_cmp(&frame[b]))
            .unwrap();
        assert_eq!(loudest, 4);
    }

    #[test]
    fn sparsifying_drops_only_the_quietest() {
        let mut row: Vec<Complex<f32>> = [100.0, 0.5, 50.0, 0.2, 20.0]
            .iter()
            .map(|&v| Complex::new(v, 0.0))
            .collect();
        sparsify(&mut row);
        let kept: Vec<f32> = row.iter().map(|c| c.re).collect();
        assert_eq!(kept, [100.0, 0.0, 50.0, 0.0, 20.0]);
    }
}
