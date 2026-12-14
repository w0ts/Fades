//! Tempo jumps: a track whose tempo changes at once (and with it, often,
//! the beat the model counts) is cut at downbeats into stretches, each
//! with its own steady grid and bar one, joined at the new stretch's first
//! bar one. A cut is made only where the two stretches together hold
//! clearly more of the found beats than one grid through both
//! ([`JUMP_GAIN`]) and their tempos really differ ([`JUMP`]).

use fades_formats::tempo::{Anchor, Beats as _, TempoMap};

use super::count::count;
use super::fold::folded;
use super::{FlexGrid, fit_with};
use crate::tempo::BpmRange;

/// Neighbour stretches whose tempos are closer than this share are one
/// stretch: smaller changes are drift, for the flexible grid.
pub const JUMP: f64 = 0.03;
/// The share of a stretch's found beats a cut must bring onto the grid.
pub const JUMP_GAIN: f64 = 0.1;
/// The shortest stretch, s.
pub const MIN_STRETCH_S: f64 = 30.0;
/// At most this many stretches.
const MAX_STRETCHES: usize = 16;

/// One stretch: its span (s), its steady grid, and the found beats on it.
#[derive(Debug, Clone)]
struct Stretch {
    from_s: f64,
    grid: FlexGrid,
    /// Found beats in the stretch, and of them on its grid (counted at
    /// the model's beat level).
    found: usize,
    on: f64,
}

impl Stretch {
    fn bpm(&self) -> f64 {
        self.grid.map.bpm()
    }
}

/// The grid of `beats` (s, rising) and `downbeats` (s) in stretches of
/// their own steady tempo, at the beat level of `range`, when the beats
/// jump from one tempo to another. `None` when one stretch fits as well.
/// The grid's `beats_on` counts the found beats on it.
pub fn stretched(beats: &[f64], downbeats: &[f64], range: BpmRange) -> Option<FlexGrid> {
    let end = beats.last()? + 1.0;
    let whole = fit_span(beats, downbeats, 0.0, end, range)?;
    let mut parts = Vec::new();
    cut(beats, downbeats, range, whole, end, &mut parts);
    if parts.len() < 2 {
        return None;
    }
    joined(&parts, beats)
}

/// Cuts `stretch` (to `to_s`) where it gains the most, and its halves
/// again, into `out`.
fn cut(
    beats: &[f64],
    downbeats: &[f64],
    range: BpmRange,
    stretch: Stretch,
    to_s: f64,
    out: &mut Vec<Stretch>,
) {
    let best = (out.len() + 2 <= MAX_STRETCHES)
        .then(|| best_cut(beats, downbeats, range, &stretch, to_s))
        .flatten();
    match best {
        Some((left, right, at)) => {
            cut(beats, downbeats, range, left, at, out);
            cut(beats, downbeats, range, right, to_s, out);
        }
        None => out.push(stretch),
    }
}

/// The cut at a downbeat of `stretch` (to `to_s`) whose two halves hold
/// the most found beats, when it gains [`JUMP_GAIN`] and the halves'
/// tempos differ by [`JUMP`].
fn best_cut(
    beats: &[f64],
    downbeats: &[f64],
    range: BpmRange,
    stretch: &Stretch,
    to_s: f64,
) -> Option<(Stretch, Stretch, f64)> {
    let from_s = stretch.from_s;
    downbeats
        .iter()
        .copied()
        .filter(|&d| d >= from_s + MIN_STRETCH_S && d <= to_s - MIN_STRETCH_S)
        .filter_map(|d| {
            let left = fit_span(beats, downbeats, from_s, d, range)?;
            let right = fit_span(beats, downbeats, d, to_s, range)?;
            Some((left, right, d))
        })
        .filter(|(l, r, _)| holds(l) && holds(r) && !same_tempo(l.bpm(), r.bpm()))
        .max_by(|a, b| (a.0.on + a.1.on).total_cmp(&(b.0.on + b.1.on)))
        .filter(|(l, r, _)| l.on + r.on >= stretch.on + JUMP_GAIN * stretch.found as f64)
}

/// The steady grid of the beats from `from_s` to `to_s`, counted at the
/// level of `range`. The shown range spans less than an octave, so each
/// stretch has one level in it: the beat level of every stretch follows
/// from its own tempo, the same way for all.
fn fit_span(
    beats: &[f64],
    downbeats: &[f64],
    from_s: f64,
    to_s: f64,
    range: BpmRange,
) -> Option<Stretch> {
    let inside = |t: &f64| (from_s..to_s).contains(t);
    let part: Vec<f64> = beats.iter().copied().filter(inside).collect();
    let downs: Vec<f64> = downbeats.iter().copied().filter(inside).collect();
    let numbered = count(&part);
    let counted = folded(&numbered, &downs, range);
    let grid = fit_with(&counted, &downs, f64::INFINITY, 1)?;
    let per_counted = numbered.len() as f64 / counted.len().max(1) as f64;
    Some(Stretch {
        from_s,
        on: grid.beats_on as f64 * per_counted,
        found: part.len(),
        grid,
    })
}

fn holds(s: &Stretch) -> bool {
    s.grid.rms_s <= super::choose::BROKEN_RMS_S && s.on >= super::choose::MIN_KEPT * s.found as f64
}

fn same_tempo(a: f64, b: f64) -> bool {
    (a / b - 1.0).abs() <= JUMP
}

/// The stretches as one map: each from its bar one at or after its cut,
/// the last bar of the stretch before running to it.
fn joined(parts: &[Stretch], beats: &[f64]) -> Option<FlexGrid> {
    let mut anchors: Vec<Anchor> = Vec::new();
    let mut beat = 0i64;
    for (i, part) in parts.iter().enumerate() {
        let map = &part.grid.map;
        let start = if i == 0 {
            bar_one_before(map, beats.first().copied().unwrap_or(0.0))
        } else {
            bar_one_after(map, part.from_s)
        };
        if let Some(last) = anchors.last().copied() {
            // The stretch before, on its own grid, to its last bar one
            // at least half a bar before this one; one bar on to here.
            let before = &parts[i - 1].grid.map;
            let bar = 4.0 * before.period_at(last.time_s);
            let bars = ((start - last.time_s) / bar - 0.5).floor().max(0.0) as i64;
            if bars > 0 {
                beat += 4 * bars;
                anchors.push(Anchor {
                    time_s: before.time_of(before.beat_at(last.time_s) + 4.0 * bars as f64),
                    beat,
                });
            }
            beat += 4;
        }
        anchors.push(Anchor {
            time_s: start,
            beat,
        });
    }
    // The last stretch's tempo runs on after its last pin.
    let last = parts.last()?;
    let first = anchors.last().copied()?;
    let to = beats.last().copied().unwrap_or(first.time_s);
    let bar = 240.0 / last.bpm();
    let bars = ((to - first.time_s) / bar).floor().max(1.0) as i64;
    anchors.push(Anchor {
        time_s: last
            .grid
            .map
            .time_of(last.grid.map.beat_at(first.time_s) + 4.0 * bars as f64),
        beat: first.beat + 4 * bars,
    });
    let map = TempoMap::new(anchors, parts[0].bpm())?;
    let found: usize = parts.iter().map(|p| p.found).sum();
    let on: f64 = parts.iter().map(|p| p.on).sum();
    let rms = (parts
        .iter()
        .map(|p| p.grid.rms_s.powi(2) * p.on)
        .sum::<f64>()
        / on.max(1.0))
    .sqrt();
    Some(FlexGrid {
        map,
        segments: parts.len(),
        downbeat_share: parts
            .iter()
            .map(|p| p.grid.downbeat_share * p.found as f64)
            .sum::<f64>()
            / found.max(1) as f64,
        beats_used: found,
        beats_on: on.round() as usize,
        rms_s: rms,
        worst_bar_s: parts.iter().map(|p| p.grid.worst_bar_s).fold(0.0, f64::max),
    })
}

/// The bar one of `map` at or before `t_s`.
fn bar_one_before(map: &TempoMap, t_s: f64) -> f64 {
    map.time_of((map.beat_at(t_s) / 4.0).floor() * 4.0)
}

/// The bar one of `map` nearest `t_s`.
fn bar_one_after(map: &TempoMap, t_s: f64) -> f64 {
    map.time_of((map.beat_at(t_s) / 4.0).round() * 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: BpmRange = BpmRange::AUTOMATIC_SHOWN;

    /// Beats at `bpm` from `from_s` for `n` beats, and every fourth a
    /// downbeat.
    fn run(bpm: f64, from_s: f64, n: usize) -> (Vec<f64>, Vec<f64>) {
        let t: Vec<f64> = (0..n).map(|i| from_s + i as f64 * 60.0 / bpm).collect();
        let d = t.iter().step_by(4).copied().collect();
        (t, d)
    }

    #[test]
    fn a_jump_cuts_the_grid_at_the_downbeat_and_each_side_keeps_its_tempo() {
        let (mut beats, mut downs) = run(135.0, 0.5, 4 * 68);
        let change = 0.5 + 4.0 * 68.0 * 60.0 / 135.0;
        let (b, d) = run(160.0, change, 4 * 80);
        beats.extend(b);
        downs.extend(d);
        let grid = stretched(&beats, &downs, SHOWN).expect("a jump");
        assert_eq!(grid.segments, 2);
        let map = &grid.map;
        assert!(
            (map.local_bpm(30.0) - 135.0).abs() < 0.05,
            "{}",
            map.local_bpm(30.0)
        );
        // 160 is past the shown range: the second stretch counts 80.
        assert!((map.local_bpm(change + 40.0) - 80.0).abs() < 0.05);
        let bar = map.beat_at(change);
        assert!(
            (bar - (bar / 4.0).round() * 4.0).abs() < 0.01,
            "cut on a bar one: {bar}"
        );
        assert!(grid.beats_on as f64 >= 0.95 * beats.len() as f64 * 0.75);
    }

    #[test]
    fn a_steady_track_or_a_small_change_is_not_cut() {
        let (beats, downs) = run(124.0, 0.3, 600);
        assert!(stretched(&beats, &downs, SHOWN).is_none());
        let (mut beats, mut downs) = run(124.0, 0.3, 300);
        let (b, d) = run(125.0, beats[299] + 60.0 / 124.0, 300);
        beats.extend(b);
        downs.extend(d);
        assert!(
            stretched(&beats, &downs, SHOWN).is_none(),
            "drift, not a jump"
        );
    }
}
