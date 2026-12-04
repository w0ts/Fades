use std::f64::consts::PI;

use fades_decode::Track;

pub const ANALYSIS_RATE: u32 = 22_050;

const ZERO_CROSSINGS: usize = 12;
const PHASES: usize = 256;
const CUTOFF: f64 = 0.92;

pub fn mono_at_analysis_rate(track: &Track) -> Vec<f32> {
    let (frames, _) = track.samples().as_chunks::<2>();
    let mono: Vec<f32> = frames.iter().map(|&[l, r]| l.midpoint(r)).collect();
    resample(&mono, track.sample_rate(), ANALYSIS_RATE)
}

pub fn resample_stereo(stereo: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return stereo.to_vec();
    }
    let channel = |c: usize| -> Vec<f32> { stereo.iter().skip(c).step_by(2).copied().collect() };
    let (l, r) = (
        resample(&channel(0), from, to),
        resample(&channel(1), from, to),
    );
    l.iter().zip(&r).flat_map(|(a, b)| [*a, *b]).collect()
}

pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let resampler = Resampler::new(from, to);
    (0..resampler.output_len(input.len()))
        .map(|n| resampler.at(input.len(), n, |i| input[i]))
        .collect()
}

/// A resampler that works by position: any stretch of its output, computed
/// on its own, equals the same stretch of the whole input resampled, sample
/// for sample. So a long signal can be resampled piece by piece as its parts
/// become known.
#[derive(Debug)]
pub struct Resampler {
    ratio: f64,
    half: isize,
    kernel: Option<Kernel>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        if from == to {
            return Self {
                ratio: 1.0,
                half: 0,
                kernel: None,
            };
        }
        let ratio = f64::from(to) / f64::from(from);
        let cutoff = CUTOFF * ratio.min(1.0);
        let half_width = (ZERO_CROSSINGS as f64 / cutoff).ceil() as usize;
        Self {
            ratio,
            half: isize::try_from(half_width).expect("kernel size fits isize"),
            kernel: Some(Kernel::new(half_width, cutoff)),
        }
    }

    /// How many output samples `len` input samples give.
    pub fn output_len(&self, len: usize) -> usize {
        if self.kernel.is_none() {
            return len;
        }
        (len as f64 * self.ratio).floor() as usize
    }

    /// The input samples that outputs `outputs` read (may reach outside the
    /// input: those samples count as absent).
    pub fn input_span(&self, outputs: std::ops::Range<usize>) -> std::ops::Range<isize> {
        if self.kernel.is_none() || outputs.is_empty() {
            let at = |n: usize| isize::try_from(n).expect("index fits isize");
            return at(outputs.start)..at(outputs.end);
        }
        let base = |n: usize| (n as f64 / self.ratio).floor() as isize;
        let first = base(outputs.start) - self.half + 1;
        let last = base(outputs.end - 1) + self.half;
        first..last + 1
    }

    /// Output sample `n` of an input `len` samples long, read through `x`.
    pub fn at(&self, len: usize, n: usize, x: impl Fn(usize) -> f32) -> f32 {
        let Some(kernel) = &self.kernel else {
            return x(n);
        };
        let len = isize::try_from(len).expect("input size fits isize");
        let t = n as f64 / self.ratio;
        let base = t.floor();
        let phase = (((t - base) * PHASES as f64).round() as usize).min(PHASES);
        let taps = kernel.taps(phase);
        let start = base as isize - self.half + 1;
        let mut acc = 0.0f32;
        for (k, &w) in taps.iter().enumerate() {
            let i = start + k as isize;
            if (0..len).contains(&i) {
                let x = x(i as usize);
                acc += x * w;
            }
        }
        acc
    }

    /// Output frames `frames` of interleaved stereo `stereo`, interleaved;
    /// frames past the end of the output are left out.
    pub fn stereo_frames(&self, stereo: &[f32], frames: std::ops::Range<usize>) -> Vec<f32> {
        let len = stereo.len() / 2;
        let end = frames.end.min(self.output_len(len));
        (frames.start.min(end)..end)
            .flat_map(|n| [0, 1].map(|c| self.at(len, n, |i| stereo[2 * i + c])))
            .collect()
    }
}

#[derive(Debug)]
struct Kernel {
    width: usize,
    table: Vec<f32>,
}

impl Kernel {
    fn new(half_width: usize, cutoff: f64) -> Self {
        let width = 2 * half_width;
        let mut table = Vec::with_capacity((PHASES + 1) * width);
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            for k in 0..width {
                let x = (k as f64 - half_width as f64 + 1.0) - frac;
                let window_pos = (x / half_width as f64).clamp(-1.0, 1.0);
                let window =
                    0.42 + 0.5 * (PI * window_pos).cos() + 0.08 * (2.0 * PI * window_pos).cos();
                table.push((cutoff * sinc(cutoff * x) * window) as f32);
            }
        }
        Self { width, table }
    }

    fn taps(&self, phase: usize) -> &[f32] {
        &self.table[phase * self.width..(phase + 1) * self.width]
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: u32, seconds: f64) -> Vec<f32> {
        let n = (seconds * f64::from(rate)) as usize;
        (0..n)
            .map(|i| (2.0 * PI * freq * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn keeps_passband_and_length() {
        for from in [44_100, 48_000, 96_000] {
            let out = resample(&sine(1_000.0, from, 1.0), from, ANALYSIS_RATE);
            assert_eq!(out.len(), 22_050);
            let body = &out[1_000..21_000];
            let expected = sine(1_000.0, ANALYSIS_RATE, 1.0);
            let err: Vec<f32> = body
                .iter()
                .zip(&expected[1_000..21_000])
                .map(|(a, b)| a - b)
                .collect();
            assert!(rms(&err) < 0.01, "{from} Hz: rms error {}", rms(&err));
        }
    }

    #[test]
    fn rejects_aliases() {
        let out = resample(&sine(15_000.0, 44_100, 1.0), 44_100, ANALYSIS_RATE);
        assert!(rms(&out[1_000..21_000]) < 0.01);
    }

    #[test]
    fn identity_when_rates_match() {
        let x = vec![0.1, 0.2, 0.3];
        assert_eq!(resample(&x, 22_050, 22_050), x);
    }

    #[test]
    fn stereo_keeps_channels_apart_and_scales_length() {
        let stereo: Vec<f32> = (0..48_000).flat_map(|_| [0.5, -0.25]).collect();
        let out = resample_stereo(&stereo, 48_000, 44_100);
        let frames = out.len() / 2;
        assert!((frames as i64 - 44_100).abs() <= 2, "{frames}");
        let mid = frames / 2;
        assert!((out[mid * 2] - 0.5).abs() < 1e-3);
        assert!((out[mid * 2 + 1] + 0.25).abs() < 1e-3);
        assert_eq!(resample_stereo(&stereo, 44_100, 44_100), stereo);
    }

    #[test]
    fn pieces_equal_the_whole_resampled_bit_for_bit() {
        let stereo: Vec<f32> = (0..9_001)
            .flat_map(|i| {
                let t = i as f32;
                [(t * 0.013).sin(), (t * 0.031).cos() * 0.5]
            })
            .collect();
        for (from, to) in [
            (48_000, 44_100),
            (44_100, 48_000),
            (44_100, 44_100),
            (96_000, 44_100),
        ] {
            let whole = resample_stereo(&stereo, from, to);
            let r = Resampler::new(from, to);
            assert_eq!(r.output_len(stereo.len() / 2), whole.len() / 2);
            let mut pieces = Vec::new();
            for start in (0..whole.len() / 2 + 500).step_by(1_000) {
                pieces.extend(r.stereo_frames(&stereo, start..start + 1_000));
            }
            assert_eq!(
                pieces.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                whole.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                "{from} -> {to}"
            );
        }
    }

    #[test]
    fn the_input_span_holds_every_sample_read() {
        let input: Vec<f32> = (0..5_000).map(|i| (i as f32 * 0.1).sin()).collect();
        for (from, to) in [(48_000, 44_100), (44_100, 48_000), (44_100, 44_100)] {
            let r = Resampler::new(from, to);
            let outputs = 1_000..1_200;
            let span = r.input_span(outputs.clone());
            let inside = |i: usize| {
                let i = isize::try_from(i).unwrap();
                assert!(span.contains(&i), "{from} -> {to}: {i} outside {span:?}");
                input[i as usize]
            };
            for n in outputs {
                r.at(input.len(), n, inside);
            }
        }
    }
}
