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
#[derive(Debug)]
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
/// samples, sample `j` read at the instant `j / to`. The reference the
/// piecewise [`MonoStream`] is held to.
#[cfg(test)]
pub fn resample(y: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || y.is_empty() {
        return y.to_vec();
    }
    let rater = Rater::new(from, to);
    let len = rater.output_len(y.len());
    let mut out = Vec::with_capacity(len);
    rater.fill(
        Window {
            y,
            base: 0,
            total: y.len(),
        },
        0..len,
        &mut out,
    );
    out
}

/// The resampling of [`resample`], by output sample, so that a long signal
/// can be done in pieces.
#[derive(Debug)]
struct Rater {
    filter: Filter,
    from: u64,
    to: u64,
}

/// A stretch of the input signal: `y` holds the samples from `base` on, of
/// a signal `total` samples long (whatever is outside it reads as absent).
#[derive(Clone, Copy)]
struct Window<'a> {
    y: &'a [f32],
    base: usize,
    total: usize,
}

impl Rater {
    fn new(from: u32, to: u32) -> Self {
        Self {
            filter: Filter::new(from, to),
            from: u64::from(from),
            to: u64::from(to),
        }
    }

    fn output_len(&self, input: usize) -> usize {
        (input as u64 * self.to).div_ceil(self.from) as usize
    }

    /// Where output sample `j` starts reading the input, and its row of taps.
    fn place(&self, j: usize) -> (isize, usize) {
        let num = j as u64 * self.from;
        let base = (num / self.to) as isize;
        let rest = num % self.to;
        let phase = ((rest as f64 / self.to as f64) * self.filter.phases as f64).round() as usize;
        let (base, phase) = if phase == self.filter.phases {
            (base + 1, 0)
        } else {
            (base, phase)
        };
        (base - self.filter.half, phase)
    }

    /// The first input sample output samples `outputs` read (may be negative).
    fn first_read(&self, outputs: usize) -> isize {
        self.place(outputs).0
    }

    /// One past the last input sample output sample `j` reads.
    fn end_read(&self, j: usize) -> isize {
        let (first, phase) = self.place(j);
        first + self.filter.taps[phase].len() as isize
    }

    /// Appends output samples `outputs` to `out`, read from `window`.
    fn fill(&self, window: Window<'_>, outputs: std::ops::Range<usize>, out: &mut Vec<f32>) {
        let Window { y, base, total } = window;
        let inside = |(first, phase): (isize, usize)| {
            let row = self.filter.taps[phase].as_slice();
            let i = usize::try_from(first).ok()?.checked_sub(base)?;
            Some((row, y.get(i..i + row.len())?))
        };
        let mut j = outputs.start;
        while j < outputs.end {
            // Inside the signal, four samples at a time: each still sums its
            // taps in the same order, so the result is the same to the bit,
            // but the four sums run side by side.
            if j + 4 <= outputs.end
                && let [Some(a), Some(b), Some(c), Some(d)] =
                    std::array::from_fn::<_, 4, _>(|i| inside(self.place(j + i)))
            {
                out.extend(four_sums([a, b, c, d]));
                j += 4;
                continue;
            }
            let (first, phase) = self.place(j);
            let mut acc = 0.0f32;
            for (k, t) in self.filter.taps[phase].iter().enumerate() {
                let i = first + k as isize;
                let at = usize::try_from(i).ok().filter(|&i| i < total);
                if let Some(s) = at.and_then(|i| y.get(i - base)) {
                    acc += t * s;
                }
            }
            out.push(acc);
            j += 1;
        }
    }
}

/// [`mono`] for stereo that arrives in pieces: the same samples, bit for
/// bit, while only the input the next outputs read is kept.
#[derive(Debug)]
pub struct MonoStream {
    rater: Rater,
    /// The mono input not yet used up, from input index `base`.
    pending: Vec<f32>,
    base: usize,
    received: usize,
    out: Vec<f32>,
    /// The input is at the analysis rate already: it is the output.
    same_rate: bool,
}

impl MonoStream {
    /// `expected_frames`: the input's length in frames when known (else 0).
    pub fn new(from: u32, expected_frames: usize) -> Self {
        let rater = Rater::new(from, ANALYSIS_RATE);
        Self {
            out: Vec::with_capacity(rater.output_len(expected_frames)),
            rater,
            pending: Vec::new(),
            base: 0,
            received: 0,
            same_rate: from == ANALYSIS_RATE,
        }
    }

    /// Takes the next interleaved stereo samples.
    pub fn push(&mut self, stereo: &[f32]) {
        let (frames, _) = stereo.as_chunks::<2>();
        if self.same_rate {
            self.out.extend(frames.iter().map(|&[l, r]| l.midpoint(r)));
            return;
        }
        self.pending
            .extend(frames.iter().map(|&[l, r]| l.midpoint(r)));
        self.received += frames.len();
        let mut until = self.out.len();
        while isize::try_from(self.received).is_ok_and(|r| self.rater.end_read(until) <= r)
            && until < self.rater.output_len(self.received)
        {
            until += 1;
        }
        self.emit(until);
        let keep = usize::try_from(self.rater.first_read(self.out.len())).unwrap_or(0);
        let keep = keep.clamp(self.base, self.received);
        self.pending.drain(..keep - self.base);
        self.base = keep;
    }

    /// The signal, once everything arrived.
    pub fn finish(mut self) -> Vec<f32> {
        if !self.same_rate {
            self.emit(self.rater.output_len(self.received));
        }
        self.out
    }

    fn emit(&mut self, until: usize) {
        let window = Window {
            y: &self.pending,
            base: self.base,
            total: self.received,
        };
        self.rater
            .fill(window, self.out.len()..until, &mut self.out);
    }
}

/// Four dot products of rows of taps with stretches of the signal, all of
/// one length, each summed from the first tap to the last.
fn four_sums(parts: [(&[f32], &[f32]); 4]) -> [f32; 4] {
    let n = parts[0].0.len();
    let [(ta, ya), (tb, yb), (tc, yc), (td, yd)] = parts.map(|(t, y)| (&t[..n], &y[..n]));
    let mut acc = [0.0f32; 4];
    for k in 0..n {
        acc[0] += ta[k] * ya[k];
        acc[1] += tb[k] * yb[k];
        acc[2] += tc[k] * yc[k];
        acc[3] += td[k] * yd[k];
    }
    acc
}

/// The track mixed to mono at the analysis rate, for the measures.
pub fn mono(track: &Track) -> Vec<f32> {
    // In pieces, so that the mono signal at the track's own rate is never held.
    let mut stream = MonoStream::new(track.sample_rate(), track.frames());
    for piece in track.samples().chunks(2 * PIECE_FRAMES) {
        stream.push(piece);
    }
    stream.finish()
}

/// Frames mixed down at a time by [`mono`].
const PIECE_FRAMES: usize = 1 << 16;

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

    /// The resampler as first written: every tap checked against the ends.
    fn checked(y: &[f32], from: u32, to: u32) -> Vec<f32> {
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
                let mut acc = 0.0f32;
                for (k, t) in filter.taps[phase].iter().enumerate() {
                    let i = base + k as isize - filter.half;
                    if let Some(s) = usize::try_from(i).ok().and_then(|i| y.get(i)) {
                        acc += t * s;
                    }
                }
                acc
            })
            .collect()
    }

    #[test]
    fn the_unchecked_middle_gives_the_same_samples_bit_for_bit() {
        let mut x = 0x2545_f491u32;
        let noise: Vec<f32> = (0..30_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as f32 / u32::MAX as f32 - 0.5
            })
            .collect();
        for from in [44_100, 48_000, 96_000, 32_000] {
            for y in [&noise[..], &noise[..200], &noise[..1]] {
                let fast: Vec<u32> = resample(y, from, 22_050)
                    .iter()
                    .map(|v| v.to_bits())
                    .collect();
                let slow: Vec<u32> = checked(y, from, 22_050)
                    .iter()
                    .map(|v| v.to_bits())
                    .collect();
                assert_eq!(fast, slow, "{from} Hz, {} samples", y.len());
            }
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

    fn music(frames: usize) -> Vec<f32> {
        let mut x = 12_345u32;
        (0..2 * frames)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (x >> 8) as f32 / (1 << 24) as f32 - 0.5;
                0.4 * (i as f32 * 0.01).sin() + 0.1 * noise
            })
            .collect()
    }

    fn mid(stereo: &[f32]) -> Vec<f32> {
        stereo.chunks(2).map(|f| f[0].midpoint(f[1])).collect()
    }

    #[test]
    fn mono_in_pieces_is_the_whole_resampled_bit_for_bit() {
        for (from, frames) in [
            (44_100, 30_001),
            (48_000, 20_000),
            (22_050, 5_000),
            (96_000, 40_000),
            (44_100, 3),
        ] {
            let stereo = music(frames);
            let whole = resample(&mid(&stereo), from, ANALYSIS_RATE);
            for piece in [1, 7, 1_000, 65_536, frames + 5] {
                let mut stream = MonoStream::new(from, if piece % 2 == 0 { frames } else { 0 });
                for part in stereo.chunks(2 * piece) {
                    stream.push(part);
                }
                let got = stream.finish();
                assert_eq!(got.len(), whole.len(), "{from} Hz in pieces of {piece}");
                assert!(
                    got.iter()
                        .zip(&whole)
                        .all(|(a, b)| a.to_bits() == b.to_bits()),
                    "{from} Hz in pieces of {piece}"
                );
            }
        }
    }

    #[test]
    fn the_mono_of_a_track_is_the_whole_resampled_bit_for_bit() {
        let stereo = music(200_000);
        let track = Track::from_stereo(44_100, stereo.clone());
        let got = mono(&track);
        let whole = resample(&mid(&stereo), 44_100, ANALYSIS_RATE);
        assert!(
            got.iter()
                .zip(&whole)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        assert_eq!(got.len(), whole.len());
    }

    #[test]
    fn a_stream_keeps_only_the_input_the_next_outputs_read() {
        let stereo = music(100_000);
        let mut stream = MonoStream::new(44_100, 0);
        for part in stereo.chunks(2 * 1_000) {
            stream.push(part);
            assert!(
                stream.pending.len() < 1_000 + 2_000,
                "{}",
                stream.pending.len()
            );
        }
    }
}
