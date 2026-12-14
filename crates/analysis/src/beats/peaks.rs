//! Beats and downbeats picked from the model's activations: frames whose
//! logit is positive and the highest within ±3 frames (±60 ms), neighbours
//! one frame apart merged into their mean, each beat placed between frames
//! by a parabola through its logits, and every downbeat moved onto the
//! nearest beat.

use super::features::FPS;
use super::windows::Activations;
use crate::onset::parabolic_offset;

/// Frames either side a peak must be the highest over.
const REACH: usize = 3;

/// Beat and downbeat times, s, rising. Every downbeat is also a beat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detected {
    pub beats: Vec<f64>,
    pub downbeats: Vec<f64>,
}

/// The beats and downbeats in `act`.
pub fn detect(act: &Activations) -> Detected {
    let beats: Vec<f64> = merged(&peaks(&act.beat))
        .into_iter()
        .map(|f| refined(&act.beat, f) / FPS)
        .collect();
    let mut downbeats: Vec<f64> = merged(&peaks(&act.downbeat))
        .into_iter()
        .filter_map(|f| nearest(&beats, f / FPS))
        .collect();
    downbeats.dedup();
    Detected { beats, downbeats }
}

/// Frames whose logit is positive and the highest within [`REACH`].
fn peaks(logits: &[f32]) -> Vec<usize> {
    (0..logits.len())
        .filter(|&i| {
            let lo = i.saturating_sub(REACH);
            let hi = (i + REACH + 1).min(logits.len());
            logits[i] > 0.0 && logits[lo..hi].iter().all(|&v| v <= logits[i])
        })
        .collect()
}

/// Runs of peaks one frame apart replaced by their mean frame.
fn merged(peaks: &[usize]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    for &p in peaks {
        if run.last().is_some_and(|&last| p - last > 1) {
            out.push(mean(&run));
            run.clear();
        }
        run.push(p);
    }
    if !run.is_empty() {
        out.push(mean(&run));
    }
    out
}

fn mean(frames: &[usize]) -> f64 {
    frames.iter().sum::<usize>() as f64 / frames.len() as f64
}

/// A peak at a whole frame moved to the top of the parabola through it and
/// its neighbours; a merged peak (between frames) as it is.
fn refined(logits: &[f32], frame: f64) -> f64 {
    let i = frame as usize;
    if frame.fract() != 0.0 || i == 0 || i + 1 >= logits.len() {
        return frame;
    }
    frame + parabolic_offset(logits[i - 1], logits[i], logits[i + 1])
}

/// The beat nearest `t`.
fn nearest(beats: &[f64], t: f64) -> Option<f64> {
    beats
        .iter()
        .copied()
        .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logits(len: usize, peaks: &[(usize, f32)]) -> Vec<f32> {
        let mut v = vec![-5.0; len];
        for &(i, h) in peaks {
            v[i] = h;
        }
        v
    }

    #[test]
    fn picks_positive_maxima_and_skips_weaker_neighbours() {
        let v = logits(40, &[(5, 2.0), (7, 1.0), (20, -0.5), (30, 3.0)]);
        assert_eq!(peaks(&v), vec![5, 30]);
    }

    #[test]
    fn adjacent_equal_peaks_merge_into_their_middle() {
        assert_eq!(merged(&[4, 5, 9, 20, 21, 22]), vec![4.5, 9.0, 21.0]);
        assert_eq!(merged(&[]), Vec::<f64>::new());
    }

    #[test]
    fn a_peak_moves_towards_its_stronger_neighbour() {
        let mut v = logits(20, &[(10, 4.0)]);
        v[11] = 2.0;
        v[9] = 0.0;
        let t = refined(&v, 10.0);
        assert!(t > 10.0 && t < 10.5, "{t}");
        assert!((refined(&v, 10.5) - 10.5).abs() < 1e-12);
    }

    #[test]
    fn downbeats_land_on_beats() {
        let beat = logits(
            200,
            &[(10, 3.0), (35, 3.0), (60, 3.0), (85, 3.0), (110, 3.0)],
        );
        let downbeat = logits(200, &[(11, 1.0), (109, 1.0)]);
        let found = detect(&Activations { beat, downbeat });
        assert_eq!(found.beats, vec![0.2, 0.7, 1.2, 1.7, 2.2]);
        assert_eq!(found.downbeats, vec![0.2, 2.2]);
    }

    #[test]
    fn no_beats_no_downbeats() {
        let act = Activations {
            beat: vec![-1.0; 50],
            downbeat: logits(50, &[(20, 2.0)]),
        };
        assert_eq!(detect(&act), Detected::default());
    }
}
