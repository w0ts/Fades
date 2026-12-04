//! Beat tracking by dynamic programming on the novelty curve: the path of
//! beats that collects the most novelty, each interval kept near the
//! expected period (score = Σ novelty − λ·Σ log²(interval / period), every
//! interval within ±20 % of the period).

use crate::onset::{Envelopes, mean, parabolic_offset};
use crate::tempo::GRID_LEAD_S;

/// How far an interval may stray from the expected period.
pub const WINDOW: f64 = 0.2;
/// How much the score holds to the expected period (λ), against novelty
/// scaled to a mean of one.
const TIGHTNESS: f32 = 100.0;
/// A beat counts as heard when its novelty reaches this share of the
/// median at the tracked beats.
const HEARD: f32 = 0.25;

/// The novelty curve, scaled to a mean of one.
pub struct Curve {
    values: Vec<f32>,
}

/// A tracked beat: its frame, its time (where its grid line goes) and
/// whether it is heard (not carried through a quiet stretch).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tracked {
    pub frame: usize,
    pub time_s: f64,
    pub heard: bool,
}

impl Curve {
    /// `None` for a silent curve.
    pub fn new(novelty: &[f32]) -> Option<Self> {
        let level = mean(novelty);
        (level > 0.0 && level.is_finite()).then(|| Self {
            values: novelty.iter().map(|v| v / level).collect(),
        })
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// The frame nearest the grid line at `time_s`, within the curve.
    pub fn frame_of(&self, time_s: f64) -> usize {
        let i = Envelopes::index_of(time_s + GRID_LEAD_S).round();
        (i.max(0.0) as usize).min(self.len().saturating_sub(1))
    }

    /// The grid line of the onset at frame `f`: on the highest point within
    /// a frame of it, between frames.
    pub fn time_at(&self, f: usize) -> f64 {
        let v = &self.values;
        let lo = f.saturating_sub(1);
        let hi = (f + 1).min(v.len() - 1);
        let peak = (lo..=hi).fold(f, |best, i| if v[i] > v[best] { i } else { best });
        let offset = if peak > 0 && peak + 1 < v.len() && v[peak] > 0.0 {
            parabolic_offset(v[peak - 1], v[peak], v[peak + 1])
        } else {
            0.0
        };
        Envelopes::time_of(peak as f64 + offset) - GRID_LEAD_S
    }

    pub fn values(&self) -> &[f32] {
        &self.values
    }

    /// The beats at `frames`, timed, not yet marked heard ([`Curve::hear`]).
    pub fn beats(&self, frames: &[usize]) -> Vec<Tracked> {
        frames
            .iter()
            .map(|&f| Tracked {
                frame: f,
                time_s: self.time_at(f),
                heard: false,
            })
            .collect()
    }

    /// Marks the beats of a whole run heard or not, against the median
    /// novelty at all of them.
    pub fn hear(&self, beats: &mut [Tracked]) {
        let mut levels: Vec<f32> = beats.iter().map(|b| self.peak_near(b.frame)).collect();
        levels.sort_by(f32::total_cmp);
        let floor = HEARD * levels.get(levels.len() / 2).copied().unwrap_or(0.0);
        for b in beats {
            b.heard = floor > 0.0 && self.peak_near(b.frame) >= floor;
        }
    }

    fn peak_near(&self, f: usize) -> f32 {
        let hi = (f + 1).min(self.len() - 1);
        self.values[f.saturating_sub(1)..=hi]
            .iter()
            .copied()
            .fold(0.0, f32::max)
    }
}

/// The intervals a beat may follow the one before at, in frames, and the
/// cost of each.
struct Steps {
    shortest: usize,
    cost: Vec<f32>,
}

impl Steps {
    fn new(period: f64) -> Self {
        let shortest = ((1.0 - WINDOW) * period).ceil().max(1.0) as usize;
        let longest = ((1.0 + WINDOW) * period).floor().max(shortest as f64) as usize;
        let cost = (shortest..=longest)
            .map(|d| {
                let log = (d as f64 / period).ln();
                TIGHTNESS * (log * log) as f32
            })
            .collect();
        Self { shortest, cost }
    }

    fn longest(&self) -> usize {
        self.shortest + self.cost.len() - 1
    }
}

/// The best path of beats through `values` at about `period` frames,
/// starting at frame `start` when given (else anywhere in the first
/// period), ending anywhere in the last period.
pub fn free(values: &[f32], period: f64, start: Option<usize>) -> Vec<usize> {
    let n = values.len();
    let steps = Steps::new(period);
    if n == 0 || period < 1.0 {
        return Vec::new();
    }
    let mut score = vec![f32::NEG_INFINITY; n];
    let mut back = vec![usize::MAX; n];
    match start {
        Some(s) if s < n => score[s] = values[s],
        Some(_) => return Vec::new(),
        None => score[..steps.longest().min(n)].copy_from_slice(&values[..steps.longest().min(n)]),
    }
    for f in steps.shortest..n {
        let mut best = (f32::NEG_INFINITY, usize::MAX);
        for (k, cost) in steps.cost.iter().enumerate() {
            let Some(g) = f.checked_sub(steps.shortest + k) else {
                break;
            };
            let s = score[g] - cost;
            if s > best.0 {
                best = (s, g);
            }
        }
        if best.1 != usize::MAX && best.0 + values[f] > score[f] {
            score[f] = best.0 + values[f];
            back[f] = best.1;
        }
    }
    let tail = n.saturating_sub(steps.longest());
    let Some(end) = (tail..n)
        .filter(|&f| score[f].is_finite())
        .max_by(|&a, &b| score[a].total_cmp(&score[b]))
    else {
        return Vec::new();
    };
    trace(&back, end)
}

fn trace(back: &[usize], end: usize) -> Vec<usize> {
    let mut path = vec![end];
    let mut f = end;
    while back[f] != usize::MAX {
        f = back[f];
        path.push(f);
    }
    path.reverse();
    path
}

/// The best path of exactly `count` intervals from frame `start` to frame
/// `end` of `values`, and its score per beat. `None` when no such path
/// keeps its intervals within the window.
pub fn pinned(values: &[f32], start: usize, end: usize, count: usize) -> Option<(Vec<usize>, f32)> {
    if count == 0 || end <= start || end >= values.len() {
        return None;
    }
    let period = (end - start) as f64 / count as f64;
    let steps = Steps::new(period);
    let (short, long) = (steps.shortest, steps.longest());
    // Beat k lies where k intervals from the start and count − k from the
    // end can both reach.
    let window = |k: usize| {
        let lo = (start + k * short).max(end.saturating_sub((count - k) * long));
        let hi = (start + k * long).min(end.checked_sub((count - k) * short)?);
        (lo <= hi).then_some((lo, hi))
    };
    let mut rows: Vec<(usize, Vec<f32>, Vec<u32>)> = vec![(start, vec![values[start]], vec![0])];
    for k in 1..=count {
        let (lo, hi) = window(k)?;
        let (prev_lo, prev) = (rows[k - 1].0, &rows[k - 1].1);
        let mut score = vec![f32::NEG_INFINITY; hi - lo + 1];
        let mut back = vec![u32::MAX; hi - lo + 1];
        for f in lo..=hi {
            for (d, cost) in steps.cost.iter().enumerate() {
                let Some(g) = f.checked_sub(short + d) else {
                    break;
                };
                let Some(&s) = g.checked_sub(prev_lo).and_then(|i| prev.get(i)) else {
                    continue;
                };
                if s - cost > score[f - lo] {
                    score[f - lo] = s - cost;
                    back[f - lo] = (g - prev_lo) as u32;
                }
            }
            score[f - lo] += values[f];
        }
        rows.push((lo, score, back));
    }
    let last = &rows[count];
    let total = *last.1.last()?;
    if !total.is_finite() || last.0 + last.1.len() - 1 != end {
        return None;
    }
    let mut path = vec![end];
    let mut i = last.1.len() - 1;
    for k in (1..=count).rev() {
        i = rows[k].2[i] as usize;
        path.push(rows[k - 1].0 + i);
    }
    path.reverse();
    Some((path, total / (count + 1) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pulses every `every` frames from `first`, and a weaker one between.
    fn pulses(n: usize, first: usize, every: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                if i >= first && (i - first).is_multiple_of(every) {
                    10.0
                } else if i >= first && (i - first) % every == every / 2 {
                    3.0
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn the_free_path_follows_the_pulses_on_the_beat() {
        let v = pulses(1000, 7, 50);
        let path = free(&v, 52.0, None);
        let expected: Vec<usize> = (0..20).map(|k| 7 + 50 * k).collect();
        assert_eq!(path, expected);
        let from = free(&v, 50.0, Some(107));
        assert_eq!(from[0], 107);
        assert_eq!(from.len(), 18);
    }

    #[test]
    fn a_pinned_path_has_its_count_and_ends() {
        let v = pulses(1000, 7, 50);
        let (path, score) = pinned(&v, 107, 907, 16).unwrap();
        assert_eq!(path, (0..=16).map(|k| 107 + 50 * k).collect::<Vec<_>>());
        assert!(score > 9.0, "{score}");
        let (_, off) = pinned(&v, 107, 907, 17).unwrap();
        assert!(off < score, "{off} vs {score}");
        assert_eq!(pinned(&v, 107, 110, 2), None, "no whole frames between");
        assert_eq!(pinned(&v, 107, 107, 1), None);
    }

    #[test]
    fn silence_has_no_curve() {
        assert!(Curve::new(&[0.0; 100]).is_none());
        assert!(Curve::new(&[]).is_none());
    }
}
