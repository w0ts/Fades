//! Every waveform the analysis files need, from one decode of the audio
//!: a 400-column overview, the 150-a-second detail
//! heights (RMS per column, scaled to the loudest) and a colour per detail column from the
//! low, mid and high energy of a short FFT.

use std::path::Path;

use realfft::RealFftPlanner;

/// Analysis entries per second of the detail waveforms.
pub const DETAIL_RATE: f64 = 150.0;
/// Raised whenever the analysis would give different numbers for the same audio.
pub const WAVEFORM_VERSION: u32 = 1;
/// Band edges in Hz for the colour split.
pub const BAND_EDGES: (f64, f64) = (200.0, 2000.0);

/// Heights are 0–31, colour channels 0–7. `detail` and `colour` are as long as each other.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Waveform {
    pub preview: Vec<i32>,
    pub detail: Vec<i32>,
    pub colour: Vec<(i32, i32, i32)>,
}

/// The waveforms of the audio at `path`; `None` when it cannot be decoded.
pub fn analyse_file(path: &Path) -> Option<Waveform> {
    let track = match fades_decode::decode_file(path) {
        Ok(t) => t,
        Err(e) => {
            log::debug!("waveform: cannot read {}: {e}", path.display());
            return None;
        }
    };
    let mono: Vec<f32> = track
        .samples()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[left, right]| f32::midpoint(left, right))
        .collect();
    analyse(&mono, track.sample_rate())
}

/// The waveforms of mono samples at `rate`.
pub fn analyse(signal: &[f32], rate: u32) -> Option<Waveform> {
    if signal.is_empty() || rate == 0 {
        return None;
    }
    let seconds = signal.len() as f64 / f64::from(rate);
    let columns = ((seconds * DETAIL_RATE).ceil() as usize).max(1);
    let preview = scale_heights(&column_levels(signal, 400));
    let detail = scale_heights(&column_levels(signal, columns));
    let (low, mid, high) = band_energies(signal, rate, columns);
    let n = low.len().min(detail.len());
    if n == 0 {
        return Some(Waveform {
            preview,
            detail,
            colour: Vec::new(),
        });
    }
    let loudest = [&low, &mid, &high]
        .iter()
        .flat_map(|b| b.iter().copied())
        .fold(f64::NEG_INFINITY, f64::max);
    let colour = if loudest <= 0.0 {
        vec![(0, 0, 0); n]
    } else {
        colour_columns(&low[..n], &mid[..n], &high[..n], loudest)
    };
    Some(Waveform {
        preview,
        detail: detail[..n].to_vec(),
        colour,
    })
}

/// RMS of each of `columns` equal slices of `signal`.
pub fn column_levels(signal: &[f32], columns: usize) -> Vec<f64> {
    if columns == 0 || signal.is_empty() {
        return vec![0.0; columns];
    }
    let mut energy = Vec::with_capacity(signal.len() + 1);
    energy.push(0.0f64);
    let mut acc = 0.0f64;
    for &s in signal {
        let v = f64::from(s);
        acc += v * v;
        energy.push(acc);
    }
    let len = signal.len();
    let step = len as f64 / columns as f64;
    let edge = |i: usize| -> usize {
        if i == columns {
            len
        } else {
            ((i as f64) * step) as usize
        }
    };
    (0..columns)
        .map(|i| {
            let (a, b) = (edge(i), edge(i + 1));
            let width = b.saturating_sub(a).max(1) as f64;
            ((energy[b] - energy[a]) / width).sqrt()
        })
        .collect()
}

/// Column levels to 0–31, normalised to the loudest column.
pub fn scale_heights(levels: &[f64]) -> Vec<i32> {
    let loudest = levels.iter().copied().fold(0.0f64, f64::max);
    if loudest <= 0.0 {
        return vec![0; levels.len()];
    }
    levels
        .iter()
        .map(|v| ((v / loudest) * 31.0).round_ties_even() as i32)
        .collect()
}

/// Hann window of `size` points, as `numpy.hanning`.
fn hanning(size: usize) -> Vec<f32> {
    if size == 1 {
        return vec![1.0];
    }
    let m = size as f64;
    (0..size)
        .map(|i| {
            let n = 1.0 - m + 2.0 * i as f64;
            (0.5 + 0.5 * (std::f64::consts::PI * n / (m - 1.0)).cos()) as f32
        })
        .collect()
}

/// Low, mid and high energy per column: one short FFT per column, summed over each band.
pub fn band_energies(mono: &[f32], rate: u32, columns: usize) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let size = (mono.len() / columns.max(1)).max(16);
    let mut columns = columns;
    if size * columns > mono.len() {
        columns = mono.len() / size;
    }
    if columns == 0 {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let val = 1.0 / (size as f64 * (1.0 / f64::from(rate)));
    let band = |k: usize| -> usize {
        let f = k as f64 * val;
        if f < BAND_EDGES.0 {
            0
        } else if f < BAND_EDGES.1 {
            1
        } else {
            2
        }
    };
    let window = hanning(size);
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(size);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let mut out = [vec![0.0; columns], vec![0.0; columns], vec![0.0; columns]];
    for c in 0..columns {
        let frame = &mono[c * size..(c + 1) * size];
        for ((x, &s), &w) in input.iter_mut().zip(frame).zip(&window) {
            *x = f64::from(s * w);
        }
        if fft.process(&mut input, &mut spectrum).is_err() {
            continue;
        }
        for (k, v) in spectrum.iter().enumerate() {
            out[band(k)][c] += v.norm();
        }
    }
    let [low, mid, high] = out;
    (low, mid, high)
}

/// One (red, green, blue) per column, 0–7 each: red from the lows, blue from the highs.
pub fn colour_columns(
    low: &[f64],
    mid: &[f64],
    high: &[f64],
    loudest: f64,
) -> Vec<(i32, i32, i32)> {
    let scale = |v: f64| ((v / loudest).sqrt() * 7.0).round_ties_even() as i32;
    low.iter()
        .zip(mid)
        .zip(high)
        .map(|((&l, &m), &h)| (scale(l), scale(m), scale(h)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f64, rate: u32, seconds: f64) -> Vec<f32> {
        let n = (f64::from(rate) * seconds) as usize;
        (0..n)
            .map(|i| {
                (0.5 * (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate)).sin())
                    as f32
            })
            .collect()
    }

    #[test]
    fn columns_follow_the_length_and_colour_the_band() {
        let w = analyse(&tone(100.0, 44_100, 2.0), 44_100).expect("analysed");
        assert_eq!(w.preview.len(), 400);
        assert_eq!(w.detail.len(), 300);
        assert_eq!(w.colour.len(), 300);
        // The values the reference analysis gives for the same tones.
        let range = |w: &Waveform| {
            (
                w.detail.iter().min().copied(),
                w.detail.iter().max().copied(),
            )
        };
        assert_eq!(range(&w), (Some(27), Some(31)));
        assert_eq!(w.colour[150], (7, 3, 0), "a bass tone draws red");
        let mid = analyse(&tone(1000.0, 44_100, 2.0), 44_100).expect("analysed");
        assert_eq!(
            (range(&mid), mid.colour[150]),
            ((Some(30), Some(31)), (0, 7, 0))
        );
        let hi = analyse(&tone(5000.0, 44_100, 2.0), 44_100).expect("analysed");
        assert_eq!(
            (range(&hi), hi.colour[150]),
            ((Some(31), Some(31)), (0, 0, 7))
        );
    }

    #[test]
    fn silence_and_nothing() {
        assert_eq!(analyse(&[], 44_100), None);
        let w = analyse(&vec![0.0; 4410], 44_100).expect("silence");
        assert!(w.detail.iter().all(|&h| h == 0));
        assert!(w.colour.iter().all(|&c| c == (0, 0, 0)));
        assert_eq!(hanning(3), vec![0.0, 1.0, 0.0]);
    }
}
