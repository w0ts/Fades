//! How a track is built, measured in bars: how closely a phrase repeats, how
//! much it sounds the same much later, how far the texture travels, and how
//! many section changes it has. Every window is a number of bars, so the
//! phrasing is respected whatever the tempo.

use super::onsets::{PeakRule, pick_peaks};

/// Bars between the frames compared for the loop measures.
const LOOP_BARS: [f64; 2] = [1.0, 4.0];
/// Bars between the frames compared for "sounds the same later".
const SAMENESS_BARS: f64 = 32.0;
/// Bars on each side of a candidate section change.
const KERNEL_BARS: f64 = 16.0;
/// Fewest bars between two section changes.
const MIN_GAP_BARS: f64 = 8.0;
/// How far a change must stand above its neighbourhood (scaled novelty).
const PEAK_DELTA: f32 = 0.12;
/// Below this the two halves around every point sound alike: no changes.
const MIN_CONTRAST: f32 = 0.01;

/// The shape of a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Structure {
    /// Likeness of frames one bar apart.
    pub loop_1: f64,
    /// Likeness of frames four bars apart.
    pub loop_4: f64,
    /// Likeness of frames 32 bars apart.
    pub sameness: f64,
    /// Mean distance between consecutive 16-bar blocks.
    pub evolution: f64,
    /// Section changes per minute.
    pub sections_per_min: f64,
}

/// Each frame of `features` (frames of values, `fps` per second) with every
/// value standardised over time and the frame scaled to unit length.
fn unit_frames(features: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let (n, dims) = (features.len(), features[0].len());
    let mut m: Vec<Vec<f32>> = features.to_vec();
    for d in 0..dims {
        let mean = (m.iter().map(|f| f64::from(f[d])).sum::<f64>() / n as f64) as f32;
        for f in &mut m {
            f[d] -= mean;
        }
        let std = (m.iter().map(|f| f64::from(f[d]).powi(2)).sum::<f64>() / n as f64).sqrt();
        let scale = (std + 1e-9) as f32;
        for f in &mut m {
            f[d] /= scale;
        }
    }
    for f in &mut m {
        let norm = (f.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt() + 1e-9) as f32;
        for v in f.iter_mut() {
            *v /= norm;
        }
    }
    m
}

fn dot(a: &[f32], b: &[f32]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum()
}

/// Mean likeness of frames `lag` apart.
fn lag_likeness(norm: &[Vec<f32>], lag: usize) -> f64 {
    let n = norm.len();
    if lag == 0 || lag + 2 >= n {
        return 0.0;
    }
    let total: f64 = (0..n - lag).map(|i| dot(&norm[i], &norm[i + lag])).sum();
    total / (n - lag) as f64
}

/// Mean distance between consecutive blocks of `block` frames.
fn evolution(norm: &[Vec<f32>], block: usize) -> f64 {
    let (n, dims) = (norm.len(), norm[0].len());
    if block < 2 || n < block * 2 {
        return 0.0;
    }
    let means: Vec<Vec<f64>> = (0..=n - block)
        .step_by(block)
        .map(|start| {
            (0..dims)
                .map(|d| {
                    norm[start..start + block]
                        .iter()
                        .map(|f| f64::from(f[d]))
                        .sum::<f64>()
                        / block as f64
                })
                .collect()
        })
        .collect();
    if means.len() < 2 {
        return 0.0;
    }
    let scale = (dims as f64).sqrt();
    let steps: Vec<f64> = means
        .windows(2)
        .map(|w| {
            w[0].iter()
                .zip(&w[1])
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                .sqrt()
                / scale
        })
        .collect();
    steps.iter().sum::<f64>() / steps.len() as f64
}

/// Section changes: points where the frames of the `KERNEL_BARS` after
/// differ most from those before, at least `MIN_GAP_BARS` apart.
fn boundaries(norm: &[Vec<f32>], bar_frames: f64) -> usize {
    let (n, dims) = (norm.len(), norm[0].len());
    let k = (KERNEL_BARS * bar_frames) as usize;
    if k < 2 || n <= 2 * k {
        return 0;
    }
    let step = ((bar_frames / 4.0) as usize).max(1);
    let centres: Vec<usize> = (k..n - k).step_by(step).collect();
    if centres.is_empty() {
        return 0;
    }
    let mut running = vec![vec![0.0f64; dims]; n + 1];
    for i in 0..n {
        for d in 0..dims {
            running[i + 1][d] = running[i][d] + f64::from(norm[i][d]);
        }
    }
    let scale = ((2 * k) as f64).powi(2);
    let novelty: Vec<f32> = centres
        .iter()
        .map(|&c| {
            let diff: f64 = (0..dims)
                .map(|d| {
                    let before = running[c][d] - running[c - k][d];
                    let after = running[c + k][d] - running[c][d];
                    (after - before).powi(2)
                })
                .sum();
            (diff / scale) as f32
        })
        .collect();
    let peak = novelty.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if peak < MIN_CONTRAST {
        return 0;
    }
    let scaled: Vec<f32> = novelty.iter().map(|v| (v / peak).clamp(0.0, 1.0)).collect();
    let gap = ((MIN_GAP_BARS * bar_frames / step as f64) as usize).max(1);
    pick_peaks(
        &scaled,
        PeakRule {
            pre_max: gap,
            post_max: gap,
            pre_avg: gap,
            post_avg: gap,
            delta: PEAK_DELTA,
            wait: gap,
        },
    )
    .len()
}

/// The shape of a track from frame-wise features (frames of values, `fps`
/// frames a second); `None` without a tempo or with too few frames.
pub fn analyse(features: &[Vec<f32>], bpm: f64, fps: f64) -> Option<Structure> {
    if bpm <= 0.0 || fps <= 0.0 || features.len() < 4 || features[0].is_empty() {
        return None;
    }
    let norm = unit_frames(features);
    let bar_frames = 240.0 / bpm * fps;
    let lag = |bars: f64| (bars * bar_frames) as usize;
    let minutes = features.len() as f64 / fps / 60.0;
    Some(Structure {
        loop_1: lag_likeness(&norm, lag(LOOP_BARS[0])),
        loop_4: lag_likeness(&norm, lag(LOOP_BARS[1])),
        sameness: lag_likeness(&norm, lag(SAMENESS_BARS)),
        evolution: evolution(&norm, lag(KERNEL_BARS)),
        sections_per_min: boundaries(&norm, bar_frames) as f64 / minutes.max(1e-9),
    })
}

/// Onsets per bar, on average, over `frames` frames at `fps`.
pub fn onsets_per_bar(onsets: usize, frames: usize, bpm: f64, fps: f64) -> Option<f64> {
    if bpm <= 0.0 || fps <= 0.0 || frames == 0 {
        return None;
    }
    let bars = frames as f64 / fps / (240.0 / bpm);
    Some(if bars > 0.0 {
        onsets as f64 / bars
    } else {
        0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames of a texture that repeats every `period` frames.
    fn looping(n: usize, period: usize) -> Vec<Vec<f32>> {
        (0..n)
            .map(|i| {
                let phase = (i % period) as f32 / period as f32;
                (0..6)
                    .map(|d| (phase * std::f32::consts::TAU * (d + 1) as f32).sin())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_loop_of_one_bar_repeats_at_every_bar() {
        // 120 BPM at 10 frames a second: a bar is 20 frames.
        let s = analyse(&looping(4000, 20), 120.0, 10.0).unwrap();
        assert!(
            s.loop_1 > 0.99 && s.loop_4 > 0.99 && s.sameness > 0.99,
            "{s:?}"
        );
        assert!(s.evolution < 0.05, "{s:?}");
        assert_eq!(s.sections_per_min, 0.0, "nothing changes");
    }

    #[test]
    fn two_halves_make_a_section_change() {
        let mut frames = looping(2000, 20);
        for f in &mut frames[1000..] {
            for v in f.iter_mut() {
                *v = -*v + 0.5;
            }
        }
        let s = analyse(&frames, 120.0, 10.0).unwrap();
        assert!(s.sections_per_min > 0.0, "{s:?}");
    }

    #[test]
    fn no_tempo_no_shape() {
        assert!(analyse(&looping(100, 20), 0.0, 10.0).is_none());
        assert_eq!(onsets_per_bar(8, 40, 120.0, 10.0), Some(4.0));
        assert_eq!(onsets_per_bar(8, 20, 0.0, 10.0), None);
    }
}
