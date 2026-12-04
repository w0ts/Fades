//! The tempo and beat of a track stretch by stretch: in each window of a
//! few bars, the tempo near the steady grid's whose phase histogram of the
//! novelty is sharpest, how sharp it is, and the beat nearest the window's
//! middle. Nothing here counts beats from one window to the next, so a
//! quiet or busy stretch cannot throw the count off.

use crate::onset::{ENVELOPE_RATE, Envelopes, mean, parabolic_offset};
use crate::tempo::{GRID_LEAD_S, PHASE_BINS, phase_histogram};

/// The window, in beats of the steady grid (eight bars), and the step from
/// one window to the next (four bars).
pub const WINDOW_BEATS: f64 = 32.0;
pub const HOP_BEATS: f64 = 16.0;
/// The tempos tried: ±5 % around the steady grid's in steps of 0.25 %,
/// then ±0.25 % around the best in steps of 0.05 %.
const COARSE_STEP: f64 = 0.0025;
const COARSE_STEPS: i32 = 20;
const FINE_STEP: f64 = 0.0005;
const FINE_STEPS: i32 = 5;

/// One window's measure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// The window's middle, s.
    pub centre_s: f64,
    /// Its tempo.
    pub bpm: f64,
    /// How sharp its phase histogram is at that tempo (peak over mean).
    pub sharpness: f32,
    /// The grid line of its beat nearest the middle, s.
    pub beat_s: f64,
    /// Whether its tempo lies at the edge of the tempos tried (none of
    /// them fits).
    pub at_edge: bool,
    /// Its first frame of novelty.
    pub start: usize,
}

impl Window {
    pub fn period_s(&self) -> f64 {
        60.0 / self.bpm
    }
}

/// How sharp window `w`'s phase histogram is at `bpm` instead of its own.
pub fn sharpness_at(novelty: &[f32], w: &Window, bpm: f64) -> f32 {
    let len = (WINDOW_BEATS * 60.0 * ENVELOPE_RATE / bpm) as usize;
    novelty
        .get(w.start..(w.start + len).min(novelty.len()))
        .map_or(0.0, |slice| sharpness(&phase_histogram(slice, bpm)))
}

/// The windows of `novelty` ([`crate::tempo::novelty`]) around `bpm`.
pub fn measure(novelty: &[f32], bpm: f64) -> Vec<Window> {
    let period = 60.0 * ENVELOPE_RATE / bpm;
    let (len, hop) = (
        (WINDOW_BEATS * period) as usize,
        (HOP_BEATS * period) as usize,
    );
    if len == 0 || hop == 0 || novelty.len() < len {
        return Vec::new();
    }
    (0..=novelty.len() - len)
        .step_by(hop)
        .map(|start| window(&novelty[start..start + len], start, bpm))
        .collect()
}

fn sharpness(hist: &[f32]) -> f32 {
    let peak = hist.iter().copied().fold(0.0, f32::max);
    peak / mean(hist).max(f32::EPSILON)
}

fn sharpest(slice: &[f32], around: f64, step: f64, steps: i32) -> (f64, f32) {
    (-steps..=steps)
        .map(|j| {
            let bpm = around * (1.0 + step * f64::from(j));
            (bpm, sharpness(&phase_histogram(slice, bpm)))
        })
        .fold((around, f32::MIN), |best, next| {
            if next.1 > best.1 { next } else { best }
        })
}

fn window(slice: &[f32], start: usize, bpm: f64) -> Window {
    let (coarse, _) = sharpest(slice, bpm, COARSE_STEP, COARSE_STEPS);
    let reach = COARSE_STEP * f64::from(COARSE_STEPS);
    let at_edge = ((coarse / bpm - 1.0).abs() - reach).abs() < COARSE_STEP / 2.0;
    let (bpm, sharpness) = sharpest(slice, coarse, FINE_STEP, FINE_STEPS);
    let hist = phase_histogram(slice, bpm);
    let n = hist.len();
    let peak = (0..n).fold(0, |best, i| if hist[i] > hist[best] { i } else { best });
    let offset = parabolic_offset(hist[(peak + n - 1) % n], hist[peak], hist[(peak + 1) % n]);
    let period = 60.0 * ENVELOPE_RATE / bpm;
    let phase = (peak as f64 + 0.5 + offset) * period / PHASE_BINS as f64;
    let middle = slice.len() as f64 / 2.0;
    let beat = phase + ((middle - phase) / period).round() * period;
    Window {
        centre_s: Envelopes::time_of(start as f64 + middle),
        bpm,
        sharpness,
        beat_s: Envelopes::time_of(start as f64 + beat) - GRID_LEAD_S,
        at_edge,
        start,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pulses at `bpm` from frame `first`.
    fn pulses(n: usize, first: f64, bpm: f64) -> Vec<f32> {
        let period = 60.0 * ENVELOPE_RATE / bpm;
        let mut v = vec![0.0f32; n];
        let mut t = first;
        while (t as usize) < n {
            v[t.round() as usize % n] = 10.0;
            t += period;
        }
        v
    }

    #[test]
    fn each_window_reads_its_own_tempo_and_beat() {
        let v = pulses(20_000, 30.0, 126.0);
        let windows = measure(&v, 124.0);
        assert!(windows.len() > 5);
        for w in &windows {
            assert!((w.bpm / 126.0 - 1.0).abs() < 0.001, "{w:?}");
            assert!(w.sharpness > 10.0, "{w:?}");
            assert!(!w.at_edge);
            assert!(sharpness_at(&v, w, 124.0) < 0.5 * w.sharpness, "{w:?}");
            let period = 60.0 / 126.0;
            let since = w.beat_s + GRID_LEAD_S - Envelopes::time_of(30.0);
            let off = since / period - (since / period).round();
            assert!(off.abs() < 0.02, "{w:?}");
            assert!((w.beat_s - w.centre_s).abs() <= period / 2.0 + 0.01);
        }
        assert_eq!(measure(&v[..100], 124.0), Vec::new());
    }
}
