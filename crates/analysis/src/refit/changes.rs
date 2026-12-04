//! Tempo changes found over a whole track.
//!
//! The track is read in windows of eight bars, four bars apart: in each,
//! the tempo (within ±5 % of the steady grid's) whose phase histogram is
//! sharpest, and how sharp it is ([`windows`]). A window is clear when its
//! histogram is sharp, both on its own and against the track's other
//! windows, and its tempo is not at the edge of the ones tried. A clear
//! window's tempo differs from the track's usual (median) one only when
//! its histogram at the usual tempo is clearly blurred ([`DIFFERS`]).
//! The tempo changes only when the track has a clear beat
//! ([`BEAT_SHARPNESS`]) and windows that differ, covering at least
//! [`MISS_BARS`] bars in a row, all lie more than [`CHANGE_SHARE`] on the
//! same side of the usual tempo: a stretch played at another tempo, not a
//! quiet or busy stretch, a fill or a slip of phase.
//!
//! Such a track gets a tempo map. Its beats are counted from window to
//! window (each window's beat, or the one half a beat on, whichever keeps
//! the count; the first on the steady grid's beats where the tempos
//! agree), then followed beat by beat from each counted beat to the next,
//! moved onto the onsets nearby, and thinned to pins. The map stands only
//! if the best steady grid misses its heard beats by more than [`MISS_S`],
//! its own stretches really differ in tempo, and its main tempo is within
//! [`MAX_TEMPO_CHANGE`] of the steady grid's. Otherwise the steady grid
//! stands as the analysis gave it.

mod windows;

use fades_formats::tempo::{Anchor, Beats, TempoMap};

use super::simplify::pins;
use super::track::{Curve, Tracked};
use crate::onset::Envelopes;
use crate::tempo::{Beatgrid, novelty};
use windows::{HOP_BEATS, WINDOW_BEATS, Window};

/// How far the best steady grid must miss the map's heard beats, s.
pub const MISS_S: f64 = 0.015;
/// How many bars in a row the other tempo must last (clear windows).
pub const MISS_BARS: usize = 16;
/// How far a stretch's tempo must lie from the usual one (a share).
pub const CHANGE_SHARE: f64 = 0.005;
/// How far the beats may stray from the found map's lines, s.
pub const CHANGE_TOLERANCE_S: f64 = 0.002;
/// How far, in beats, the first counted beat may sit from the steady
/// grid's beats (choosing between a window's beat and the one half a beat
/// on keeps it within a quarter).
pub const MAX_PHASE: f64 = 0.25;
/// How far the map's main tempo may be from the steady grid's (a share).
pub const MAX_TEMPO_CHANGE: f64 = 0.03;
/// A window's own tempo differs from the usual one only when its histogram
/// at the usual tempo is at most this share as sharp as at its own.
const DIFFERS: f32 = 0.8;
/// A clear window's histogram is at least this sharp (peak over mean)...
const CLEAR_SHARPNESS: f32 = 2.0;
/// ...and at least this share of the track's median window's.
const CLEAR_SHARE: f32 = 0.75;
/// Only a track with a clear beat (its median window this sharp) gets a
/// map: in a loose or ambient one the windows' tempos are not to be trusted.
pub const BEAT_SHARPNESS: f32 = 4.0;
/// How far, in frames, a beat moves to the onset nearby (about 23 ms).
const ONSET_REACH: usize = 4;
/// An onset that strong, against the counted beats' median, holds a beat.
const ONSET_FLOOR: f32 = 0.25;

/// What the detection decided for a track, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// No clear window.
    Untracked,
    /// The tempo holds (or the map found does not differ enough).
    Steady,
    /// The first counted beat sits off the steady grid's beats.
    OffPhase,
    /// The map's main tempo is too far from the steady grid's.
    OffTempo,
    /// The tempo changes: the map takes the grid's place.
    Changes,
}

/// The detection's result with what it measured (for reports).
#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    pub verdict: Verdict,
    /// The map, when the verdict is [`Verdict::Changes`].
    pub map: Option<TempoMap>,
    /// The map's pins and main tempo, when one was built.
    pub pins: usize,
    pub main_bpm: Option<f64>,
    /// The farthest the best steady grid misses the map's heard beats, s.
    pub worst_miss_s: f64,
    /// Where the first counted beat sits against the steady grid, beats.
    pub phase: f64,
    /// Windows read, and how many of them are clear.
    pub windows: usize,
    pub clear: usize,
    /// How sharp the median window's histogram is (peak over mean).
    pub sharpness: f32,
    /// The track's usual tempo (median of the clear windows).
    pub usual_bpm: Option<f64>,
    /// The longest stretch at another tempo, bars, and how far its tempo
    /// lies from the usual one at most (a share).
    pub changed_bars: usize,
    pub change: f64,
}

/// The tempo map of a track whose tempo changes, from its envelopes and
/// the steady grid [`crate::tempo::estimate`] found for it. `None` when the
/// steady grid holds: it stays as it is.
pub fn tempo_changes(env: &Envelopes, grid: &Beatgrid) -> Option<TempoMap> {
    detect(env, grid).map
}

/// [`tempo_changes`], with the verdict and what it was decided on.
pub fn detect(env: &Envelopes, grid: &Beatgrid) -> Detection {
    let novelty = novelty(env);
    let all = windows::measure(&novelty, grid.bpm);
    let clear = clear(&all);
    let mut found = Detection {
        verdict: Verdict::Untracked,
        map: None,
        pins: 0,
        main_bpm: None,
        worst_miss_s: 0.0,
        phase: 0.0,
        windows: all.len(),
        clear: clear.iter().filter(|c| **c).count(),
        sharpness: median_sharpness(&all),
        usual_bpm: None,
        changed_bars: 0,
        change: 0.0,
    };
    let Some(usual) = median(all.iter().zip(&clear).filter(|w| *w.1).map(|w| w.0.bpm)) else {
        return found;
    };
    found.usual_bpm = Some(usual);
    let differs: Vec<bool> = all
        .iter()
        .zip(&clear)
        .map(|(w, &c)| c && windows::sharpness_at(&novelty, w, usual) <= DIFFERS * w.sharpness)
        .collect();
    (found.changed_bars, found.change) = changed_stretch(&all, &differs, usual);
    found.verdict = Verdict::Steady;
    if found.changed_bars < MISS_BARS || found.sharpness < BEAT_SHARPNESS {
        return found;
    }
    let Some(curve) = Curve::new(&novelty) else {
        return found;
    };
    let kept: Vec<Window> = all
        .iter()
        .zip(&clear)
        .filter(|w| *w.1)
        .map(|w| *w.0)
        .collect();
    let (counted, phase) = count(&kept, grid);
    let counted = to_the_ends(&counted, Envelopes::time_of((novelty.len() - 1) as f64));
    found.phase = phase;
    let (beats, first) = onsets(&curve, &counted);
    let Some(map) = map_of(&beats, first, grid.bpm) else {
        return found;
    };
    let end = beats[beats.len() - 1].time_s;
    let main = map.main_bpm(end);
    found.pins = map.anchors().len();
    found.main_bpm = Some(main);
    found.worst_miss_s = super::line(&beats).map_or(0.0, |line| worst_miss(&beats, line));
    found.verdict = if phase.abs() > MAX_PHASE {
        Verdict::OffPhase
    } else if found.worst_miss_s <= MISS_S || !stretches_differ(&map, &kept, main) {
        Verdict::Steady
    } else if (main / grid.bpm - 1.0).abs() > MAX_TEMPO_CHANGE {
        Verdict::OffTempo
    } else {
        Verdict::Changes
    };
    found.map = (found.verdict == Verdict::Changes).then_some(map);
    found
}

fn median(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

fn median_sharpness(windows: &[Window]) -> f32 {
    let mut sharp: Vec<f32> = windows.iter().map(|w| w.sharpness).collect();
    sharp.sort_by(f32::total_cmp);
    sharp.get(sharp.len() / 2).copied().unwrap_or(0.0)
}

/// Which windows are clear: sharp on their own and against the others,
/// and at a tempo inside the ones tried.
fn clear(windows: &[Window]) -> Vec<bool> {
    let floor = (CLEAR_SHARE * median_sharpness(windows)).max(CLEAR_SHARPNESS);
    windows
        .iter()
        .map(|w| w.sharpness >= floor && !w.at_edge)
        .collect()
}

/// The longest run of windows in a row that `differ` (clear, and sharper
/// at their own tempo than at the usual one) whose tempos all lie more
/// than [`CHANGE_SHARE`] on the same side of `usual`: the bars it covers,
/// and how far it strays at most.
fn changed_stretch(windows: &[Window], differ: &[bool], usual: f64) -> (usize, f64) {
    let (mut best, mut run, mut side, mut most, mut best_most) = (0usize, 0, 0i8, 0.0f64, 0.0);
    for (w, &c) in windows.iter().zip(differ) {
        let off = w.bpm / usual - 1.0;
        let s = match (c && off.abs() > CHANGE_SHARE, off > 0.0) {
            (false, _) => 0,
            (true, true) => 1,
            (true, false) => -1,
        };
        if s != 0 && s == side {
            run += 1;
            most = most.max(off.abs());
        } else {
            (run, most) = if s == 0 { (0, 0.0) } else { (1, off.abs()) };
        }
        side = s;
        if run > best {
            (best, best_most) = (run, most);
        }
    }
    let bars = if best == 0 {
        0
    } else {
        ((best - 1) as f64 * HOP_BEATS + WINDOW_BEATS) as usize / 4
    };
    (bars, best_most)
}

/// A counted window beat: its beat number on the steady grid's count, its
/// time and the window's period.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Counted {
    beat: i64,
    time_s: f64,
    period_s: f64,
}

/// The window beats counted from the window whose tempo is nearest the
/// steady grid's (on its beats: its own beat or the one half a beat on),
/// each next one at the count its neighbour's and its own tempo give; and
/// where that first beat sits against the steady grid, beats.
fn count(windows: &[Window], grid: &Beatgrid) -> (Vec<Counted>, f64) {
    let Some(first) = (0..windows.len()).min_by(|&a, &b| {
        let off = |w: &Window| (w.bpm / grid.bpm - 1.0).abs();
        off(&windows[a]).total_cmp(&off(&windows[b]))
    }) else {
        return (Vec::new(), 0.0);
    };
    let w = windows[first];
    let on_grid = |t: f64| (t - grid.anchor_s) / grid.period_s();
    let start = choices(&w)
        .into_iter()
        .min_by(|a, b| frac(on_grid(*a)).abs().total_cmp(&frac(on_grid(*b)).abs()))
        .unwrap_or(w.beat_s);
    let phase = frac(on_grid(start));
    let seed = Counted {
        beat: on_grid(start).round() as i64,
        time_s: start,
        period_s: w.period_s(),
    };
    let mut counted = vec![seed];
    let mut prev = seed;
    for w in windows[..first].iter().rev() {
        prev = next(prev, w);
        counted.push(prev);
    }
    counted.reverse();
    prev = seed;
    for w in &windows[first + 1..] {
        prev = next(prev, w);
        counted.push(prev);
    }
    counted.dedup_by(|b, a| b.beat <= a.beat || b.time_s <= a.time_s);
    (counted, phase)
}

/// `counted` with a beat added before the first and after the last, a
/// whole number of their periods away and as near the track's start and
/// `end_s` as fits, so the beats reach the whole track.
fn to_the_ends(counted: &[Counted], end_s: f64) -> Vec<Counted> {
    let (Some(&first), Some(&last)) = (counted.first(), counted.last()) else {
        return Vec::new();
    };
    let before = ((first.time_s - first.period_s / 2.0) / first.period_s).floor() as i64;
    let after = ((end_s - last.time_s - last.period_s / 2.0) / last.period_s).floor() as i64;
    let moved = |c: Counted, n: i64| Counted {
        beat: c.beat + n,
        time_s: c.time_s + n as f64 * c.period_s,
        period_s: c.period_s,
    };
    let mut all = Vec::with_capacity(counted.len() + 2);
    all.extend((before > 0).then(|| moved(first, -before)));
    all.extend_from_slice(counted);
    all.extend((after > 0).then(|| moved(last, after)));
    all
}

fn frac(x: f64) -> f64 {
    x - x.round()
}

fn choices(w: &Window) -> [f64; 3] {
    let half = w.period_s() / 2.0;
    [w.beat_s, w.beat_s - half, w.beat_s + half]
}

/// Window `w`'s beat counted on from `prev`: of its beat and the ones half
/// a beat either side, the one that lands nearest a whole count at the
/// mean of the two periods.
fn next(prev: Counted, w: &Window) -> Counted {
    let period = f64::midpoint(prev.period_s, w.period_s());
    let beats = |t: f64| (t - prev.time_s) / period;
    let time_s = choices(w)
        .into_iter()
        .min_by(|a, b| frac(beats(*a)).abs().total_cmp(&frac(beats(*b)).abs()))
        .unwrap_or(w.beat_s);
    Counted {
        beat: prev.beat + beats(time_s).round() as i64,
        time_s,
        period_s: w.period_s(),
    }
}

/// Every beat from the first counted one to the last, and the first's
/// number. The counted ones move onto the strongest onset within
/// [`ONSET_REACH`] frames; each beat between follows the one before by the
/// period (moving from one counted beat's to the next's) and moves onto
/// the onset nearby when it is strong enough. Never further than that, so
/// loud off-beats cannot pull the beats between the beats.
fn onsets(curve: &Curve, counted: &[Counted]) -> (Vec<Tracked>, i64) {
    let Some(first) = counted.first() else {
        return (Vec::new(), 0);
    };
    let ends: Vec<usize> = counted
        .iter()
        .map(|c| onset_near(curve, curve.frame_of(c.time_s)))
        .collect();
    let values = curve.values();
    let mut strengths: Vec<f32> = ends.iter().map(|&f| values[f]).collect();
    strengths.sort_by(f32::total_cmp);
    let floor = ONSET_FLOOR * strengths.get(strengths.len() / 2).copied().unwrap_or(0.0);
    let mut frames = Vec::new();
    let mut laid = Vec::new();
    for (pair, &end) in counted.windows(2).zip(&ends) {
        let (from, to) = (pair[0], pair[1]);
        let count = (to.beat - from.beat) as usize;
        let mut time = curve.time_at(end);
        frames.push(end);
        laid.push(time);
        for k in 1..count {
            let share = (k as f64 - 0.5) / count as f64;
            let predicted = time + from.period_s + share * (to.period_s - from.period_s);
            let near = onset_near(curve, curve.frame_of(predicted));
            time = if values[near] >= floor {
                curve.time_at(near)
            } else {
                predicted
            };
            frames.push(curve.frame_of(time));
            laid.push(time);
        }
    }
    if let Some(&f) = ends.last() {
        laid.push(curve.time_at(f));
        frames.push(f);
    }
    let mut beats = curve.beats(&frames);
    curve.hear(&mut beats);
    for (b, t) in beats.iter_mut().zip(laid) {
        if !b.heard {
            b.time_s = t;
        }
    }
    (beats, first.beat)
}

fn onset_near(curve: &Curve, f: usize) -> usize {
    let v = curve.values();
    let lo = f.saturating_sub(ONSET_REACH);
    let hi = (f + ONSET_REACH).min(v.len().saturating_sub(1));
    (lo..=hi).fold(f.min(hi), |best, i| if v[i] > v[best] { i } else { best })
}

/// The map of consecutive `beats` (the first numbered `first`): smoothed,
/// thinned to pins and fitted. `None` for fewer than two pins.
fn map_of(beats: &[Tracked], first: i64, bpm: f64) -> Option<TempoMap> {
    let times: Vec<f64> = beats.iter().map(|b| b.time_s).collect();
    let heard: Vec<bool> = beats.iter().map(|b| b.heard).collect();
    let free = vec![false; times.len()];
    let anchors = pins(&times, &heard, &free, CHANGE_TOLERANCE_S)
        .into_iter()
        .map(|(k, time_s)| Anchor {
            time_s,
            beat: first + k as i64,
        })
        .collect();
    TempoMap::new(anchors, bpm).filter(|m| !m.is_constant())
}

fn worst_miss(beats: &[Tracked], (start, period): (f64, f64)) -> f64 {
    beats
        .iter()
        .enumerate()
        .filter(|(_, b)| b.heard)
        .map(|(k, b)| (b.time_s - (start + period * k as f64)).abs())
        .fold(0.0, f64::max)
}

/// Whether the map's tempo, averaged over each window's span, lies more
/// than [`CHANGE_SHARE`] from its main tempo somewhere.
fn stretches_differ(map: &TempoMap, windows: &[Window], main: f64) -> bool {
    windows.iter().any(|w| {
        let half = 0.5 * WINDOW_BEATS * w.period_s();
        let beats = map.beat_at(w.centre_s + half) - map.beat_at(w.centre_s - half);
        let bpm = 60.0 * beats / (2.0 * half);
        (bpm / main - 1.0).abs() > CHANGE_SHARE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(centre_s: f64, bpm: f64) -> Window {
        Window {
            centre_s,
            bpm,
            sharpness: 5.0,
            beat_s: centre_s,
            at_edge: false,
            start: 0,
        }
    }

    #[test]
    fn only_a_long_stretch_on_one_side_is_a_change() {
        let usual = 124.0;
        let tempos = [124.0, 124.1, 125.0, 125.2, 125.1, 124.0, 123.9];
        let windows: Vec<Window> = tempos.iter().map(|&b| window(0.0, b)).collect();
        let all_clear = vec![true; windows.len()];
        let (bars, most) = changed_stretch(&windows, &all_clear, usual);
        assert_eq!(bars, 16, "three windows: 8 + 2 × 4 bars");
        assert!((most - 1.2 / 124.0).abs() < 1e-9);
        let mut gap = all_clear.clone();
        gap[3] = false;
        assert_eq!(changed_stretch(&windows, &gap, usual).0, 8);
        let zigzag: Vec<Window> = [125.0, 123.0, 125.0, 123.0]
            .iter()
            .map(|&b| window(0.0, b))
            .collect();
        assert_eq!(changed_stretch(&zigzag, &[true; 4], usual).0, 8);
    }

    #[test]
    fn blurred_windows_are_not_clear() {
        let mut windows: Vec<Window> = (0..6).map(|_| window(0.0, 124.0)).collect();
        windows[2].sharpness = 3.0;
        windows[4].sharpness = 1.5;
        assert_eq!(clear(&windows), [true, true, false, true, false, true]);
        windows[1].at_edge = true;
        assert_eq!(clear(&windows), [true, false, false, true, false, true]);
        let flat: Vec<Window> = (0..4)
            .map(|_| Window {
                sharpness: 1.6,
                ..window(0.0, 124.0)
            })
            .collect();
        assert_eq!(clear(&flat), [false; 4], "an ambient track");
    }

    #[test]
    fn window_beats_are_counted_across_a_half_beat_slip() {
        let grid = Beatgrid {
            bpm: 120.0,
            anchor_s: 0.0,
        };
        // Beats every 0.5 s; the second window heard the off-beat.
        let windows = [
            window(8.0, 120.0),
            Window {
                beat_s: 16.25,
                ..window(16.0, 120.0)
            },
            window(24.0, 120.0),
        ];
        let (counted, phase) = count(&windows, &grid);
        assert_eq!(phase, 0.0);
        let beats: Vec<(i64, f64)> = counted.iter().map(|c| (c.beat, c.time_s)).collect();
        assert_eq!(beats.len(), 3);
        assert_eq!(beats[0], (16, 8.0));
        assert_eq!(beats[2], (48, 24.0));
        assert!(beats[1].0 == 32 || beats[1].0 == 33, "{beats:?}");
        assert!((beats[1].1 - 16.0).abs() < 1e-9 || (beats[1].1 - 16.5).abs() < 1e-9);
    }
}
