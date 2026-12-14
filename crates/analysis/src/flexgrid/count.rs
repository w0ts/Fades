//! Counting the found beats against one steady grid for the whole track:
//! the beat length and phase that most beats sit on, every beat numbered
//! by the grid beat nearest it. Off-beats and extra hits sit between grid
//! beats and are left out, so the count cannot slip; slow drift is
//! allowed as long as the beats stay well within half a beat of the grid.
//! Only when too few beats keep to one grid (the tempo really changes) is
//! the count left to [`follow`].

use super::follow::{follow, usual_interval};
use super::number::Numbered;

/// Beat lengths tried around the usual interval: ±1 % in steps of 0.02 %.
const SPAN: f64 = 0.01;
const STEPS: usize = 100;
/// Residuals past this share of a beat weigh nothing in the refit.
const REACH: f64 = 0.15;
const ROUNDS: usize = 5;
/// A beat is counted when it is within this share of a beat of the grid,
/// once the slow wander of the beats around the grid is taken off…
const KEEP: f64 = 0.1;
/// …and within this share of a beat of the grid itself.
const WANDER: f64 = 0.42;
/// Beats either side whose median residual is the wander at a beat.
const WANDER_BEATS: usize = 16;
/// The share of the found beats that must be counted for the steady
/// count to stand.
const ENOUGH: f64 = 0.85;
/// Found beats at either end that may go uncounted for the steady count
/// to stand.
const EDGE_BEATS: usize = 16;

/// The beats at `times` (s, rising) with their numbers: against one
/// steady grid when enough of them keep to it ([`holds`]), else followed
/// ([`follow`]).
pub fn count(times: &[f64]) -> Vec<Numbered> {
    match steady(times) {
        Some(counted) if holds(&counted, times) => counted,
        _ => follow(times),
    }
}

/// Whether the steady count stands: enough of the found beats counted,
/// counted to both ends (a drifting track loses its ends first), and no
/// gap between two counted beats a whole beat longer or shorter than its
/// count (where the beats drift half a beat off the grid, the count
/// slips).
fn holds(counted: &[Numbered], times: &[f64]) -> bool {
    let (Some(first), Some(last)) = (counted.first(), counted.last()) else {
        return false;
    };
    let period = (last.time_s - first.time_s) / (last.beat - first.beat).max(1) as f64;
    let slips = counted.windows(2).any(|w| {
        let beats = (w[1].time_s - w[0].time_s) / period;
        (beats - (w[1].beat - w[0].beat) as f64).abs() > 0.5
    });
    let edge = |t: f64| times.partition_point(|&x| x < t);
    !slips
        && counted.len() as f64 >= ENOUGH * times.len() as f64
        && edge(first.time_s) <= EDGE_BEATS
        && times.len() - edge(last.time_s) <= EDGE_BEATS + 1
}

/// The beats counted against the best steady grid.
fn steady(times: &[f64]) -> Option<Vec<Numbered>> {
    let usual = usual_interval(times)?;
    let (mut a, mut period) = (0..=STEPS)
        .map(|k| usual * (1.0 - SPAN + 2.0 * SPAN * k as f64 / STEPS as f64))
        .map(|p| {
            let (agree, phase) = phase(times, p);
            (agree, phase * p, p)
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, a, p)| (a, p))?;
    for _ in 0..ROUNDS {
        (a, period) = refit(times, a, period)?;
    }
    let residual: Vec<(i64, f64)> = times
        .iter()
        .map(|&t| {
            let k = ((t - a) / period).round();
            (k as i64, (t - a - k * period) / period)
        })
        .collect();
    let mut out: Vec<Numbered> = Vec::new();
    for (i, (&t, &(k, r))) in times.iter().zip(&residual).enumerate() {
        let lo = i.saturating_sub(WANDER_BEATS);
        let hi = (i + WANDER_BEATS + 1).min(times.len());
        let mut around: Vec<f64> = residual[lo..hi].iter().map(|&(_, r)| r).collect();
        around.sort_by(f64::total_cmp);
        let wander = around[around.len() / 2];
        if r.abs() > WANDER || (r - wander).abs() > KEEP {
            continue;
        }
        // Two beats on one grid beat: the nearer stays.
        match out.last_mut() {
            Some(last) if last.beat == k => {
                let last_r = (last.time_s - a) / period - k as f64;
                if r.abs() < last_r.abs() {
                    last.time_s = t;
                }
            }
            _ => out.push(Numbered { beat: k, time_s: t }),
        }
    }
    let first = out.first()?.beat;
    Some(
        out.into_iter()
            .map(|b| Numbered {
                beat: b.beat - first,
                ..b
            })
            .collect(),
    )
}

/// How much `times` agree on a phase of beat length `period` (mean
/// resultant length), and that phase as a share of a beat.
fn phase(times: &[f64], period: f64) -> (f64, f64) {
    let (mut c, mut s) = (0.0, 0.0);
    for &t in times {
        let angle = std::f64::consts::TAU * (t / period).fract();
        c += angle.cos();
        s += angle.sin();
    }
    let n = times.len().max(1) as f64;
    (
        c.hypot(s) / n,
        (s.atan2(c) / std::f64::consts::TAU).rem_euclid(1.0),
    )
}

/// The grid `(a, period)` refitted to `times`, the beats far from it
/// weighing nothing.
fn refit(times: &[f64], start: f64, period: f64) -> Option<(f64, f64)> {
    let reach = REACH * period;
    let (mut sw, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &t in times {
        let beat = ((t - start) / period).round();
        let scaled = (t - start - beat * period) / reach;
        let weight = if scaled.abs() < 1.0 {
            (1.0 - scaled * scaled).powi(2)
        } else {
            0.0
        };
        sw += weight;
        sx += weight * beat;
        sy += weight * t;
        sxx += weight * beat * beat;
        sxy += weight * beat * t;
    }
    let det = sw * sxx - sx * sx;
    (det.abs() > 1e-9).then(|| {
        let slope = (sw * sxy - sx * sy) / det;
        ((sy - slope * sx) / sw, slope)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_beats_and_extra_hits_do_not_move_the_count() {
        // 128 BPM; beats 200 to 280 heard on the off-beats, a hit a
        // quarter beat after every sixth beat and no beats from 400 to 440.
        let period = 60.0 / 128.0;
        let mut times: Vec<f64> = (0..600)
            .filter(|k| !(400..440).contains(k))
            .map(|k| {
                0.21 + period * f64::from(k)
                    + if (200..280).contains(&k) {
                        period / 2.0
                    } else {
                        0.0
                    }
            })
            .collect();
        times.extend((0..90).map(|k| 0.21 + period * (6.0 * f64::from(k) + 0.25)));
        times.sort_by(f64::total_cmp);
        let counted = count(&times);
        assert_eq!(counted.len(), 600 - 80 - 40);
        for b in &counted {
            let expected = 0.21 + period * b.beat as f64;
            assert!((b.time_s - expected).abs() < 1e-6, "{b:?}");
        }
    }

    #[test]
    fn a_slow_drift_keeps_the_count() {
        // 100 BPM slowing to 99 over 600 beats.
        let mut t = 0.5;
        let times: Vec<f64> = (0..600)
            .map(|k| {
                let now = t;
                t += 60.0 / (100.0 - f64::from(k) / 600.0);
                now
            })
            .collect();
        let counted = count(&times);
        assert_eq!(counted.len(), 600);
        assert!(counted.iter().enumerate().all(|(i, b)| b.beat == i as i64));
    }
}
