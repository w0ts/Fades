//! Beat grids fitted to the playing: through points the user places on
//! the track (helpers), and over a whole track whose tempo changes.
//!
//! Both track the beats on the novelty curve ([`crate::tempo::novelty`])
//! by dynamic programming and turn them into a [`TempoMap`]. Grid lines go
//! where the analysis puts them: a little before each onset.

mod changes;
mod simplify;
mod track;

#[cfg(test)]
mod signals;
#[cfg(test)]
mod tests;

pub use changes::{
    CHANGE_TOLERANCE_S, Detection, MAX_PHASE, MAX_TEMPO_CHANGE, MISS_BARS, MISS_S, Verdict, detect,
    tempo_changes,
};

use fades_formats::tempo::{Anchor, BIN, Beats, TempoMap};

use crate::onset::{ENVELOPE_RATE, Envelopes, parabolic_offset};
use crate::tempo::GRID_LEAD_S;
use track::{Curve, Tracked};

/// How far a click on the waveform reaches for an onset to snap to, s.
pub const SNAP_S: f64 = 0.030;
/// A peak to snap to is at least this share of the strongest within reach
/// and this share of the track's strongest.
const SNAP_NEAR: f32 = 0.25;
const SNAP_TRACK: f32 = 0.1;
/// How far the beats may stray from the pins' lines when the grid follows
/// the playing, s.
pub const FOLLOW_TOLERANCE_S: f64 = 0.002;
/// The heard beats it takes before or after the helpers for that stretch
/// to get a tempo of its own (two bars).
const OWN_TEMPO_BEATS: usize = 8;
/// A Bar-helper count is taken when the tempo it gives is within this
/// factor of the grid's.
const COUNT_TRUST: f64 = 2.0;

/// The helpers are stored with the track's map: one type, from the map's
/// crate.
pub use fades_formats::tempo::{Helper, HelperKind};

/// How the grid goes between the helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// One tempo from helper to helper.
    #[default]
    Steady,
    /// Beat by beat with the playing, smoothed.
    Follow,
}

/// Where a click at `t_s` lands: the grid line of the nearest onset (a
/// novelty peak) within [`SNAP_S`], passing over peaks under a quarter of
/// the strongest within reach or under a tenth of the track's strongest.
/// `None` when there is none.
pub fn snap(novelty: &[f32], t_s: f64) -> Option<f64> {
    let centre = Envelopes::index_of(t_s + GRID_LEAD_S);
    let reach = SNAP_S * ENVELOPE_RATE;
    let lo = (centre - reach).floor().max(1.0) as usize;
    let hi = ((centre + reach).ceil().max(0.0) as usize).min(novelty.len().saturating_sub(2));
    let peaks: Vec<usize> = (lo..=hi)
        .filter(|&i| {
            novelty[i] > 0.0 && novelty[i] > novelty[i - 1] && novelty[i] >= novelty[i + 1]
        })
        .collect();
    let strongest = peaks.iter().map(|&i| novelty[i]).fold(0.0, f32::max);
    let loudest = novelty.iter().copied().fold(0.0, f32::max);
    let floor = (SNAP_NEAR * strongest).max(SNAP_TRACK * loudest);
    peaks
        .into_iter()
        .filter(|&i| novelty[i] >= floor)
        .map(|i| {
            let offset = parabolic_offset(novelty[i - 1], novelty[i], novelty[i + 1]);
            Envelopes::time_of(i as f64 + offset) - GRID_LEAD_S
        })
        .filter(|t| (t - t_s).abs() <= SNAP_S)
        .min_by(|a, b| (a - t_s).abs().total_cmp(&(b - t_s).abs()))
}

/// The grid fitted again through `helpers` on the `novelty` curve
/// ([`crate::tempo::novelty`]), counting beats as `current` does where the
/// helpers leave it open. `current` as it is when nothing can be tracked.
///
/// - Between two helpers: the beats are counted (two Bar helpers: four per
///   bar; two bar starts: a multiple of four near the current count;
///   otherwise the current count, one less and one more tried) and tracked
///   with both ends on the helpers. Before the first helper and after the
///   last, tracked with one end on it.
/// - Beat numbers: a Bar helper's beat is 4·(n − 1), a downbeat's a
///   multiple of four; without either, the current bar phase stays.
/// - [`Mode::Steady`]: pins on the helpers (and on the outer heard beats
///   when the tempo there differs); [`Mode::Follow`]: beat by beat,
///   smoothed (median of five intervals) and thinned to pins within
///   [`FOLLOW_TOLERANCE_S`].
/// - No helpers: the whole track tracked, one tempo (Steady) or followed.
pub fn refit(novelty: &[f32], current: &TempoMap, helpers: &[Helper], mode: Mode) -> TempoMap {
    let Some(curve) = Curve::new(novelty) else {
        return current.clone();
    };
    let helpers = ordered(&curve, helpers);
    let run = if helpers.is_empty() {
        whole(&curve, current)
    } else {
        Some(through(&curve, current, &helpers))
    };
    let map = run.and_then(|run| match mode {
        Mode::Steady => run.steady(),
        Mode::Follow => run.follow(FOLLOW_TOLERANCE_S),
    });
    map.unwrap_or_else(|| current.clone())
}

/// The helpers in time order, one per frame, within the track.
fn ordered(curve: &Curve, helpers: &[Helper]) -> Vec<Helper> {
    let end = Envelopes::time_of(curve.len() as f64);
    let mut sorted: Vec<Helper> = helpers
        .iter()
        .copied()
        .filter(|h| h.time_s.is_finite() && (0.0..end).contains(&h.time_s))
        .collect();
    sorted.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    sorted.dedup_by_key(|h| curve.frame_of(h.time_s));
    sorted
}

/// Consecutive tracked beats, the number of the first, which of them are
/// on helpers, and the period they were tracked at.
struct Run {
    beats: Vec<Tracked>,
    first_beat: i64,
    pins: Vec<usize>,
    period_s: f64,
}

/// The whole track tracked at the current tempo, numbered as it counts.
fn whole(curve: &Curve, current: &TempoMap) -> Option<Run> {
    let end = Envelopes::time_of(curve.len() as f64);
    let period = 60.0 / current.main_bpm(end) * ENVELOPE_RATE;
    let frames = track::free(curve.values(), period, None);
    let mut beats = curve.beats(&frames);
    curve.hear(&mut beats);
    let first_beat = current.beat_at(beats.first()?.time_s).round() as i64;
    Some(Run {
        beats,
        first_beat,
        pins: Vec::new(),
        period_s: period / ENVELOPE_RATE,
    })
}

/// The beats from helper to helper, and before and after them.
fn through(curve: &Curve, current: &TempoMap, helpers: &[Helper]) -> Run {
    let frames: Vec<usize> = helpers.iter().map(|h| curve.frame_of(h.time_s)).collect();
    let pinned_beat = |h: &Helper| Tracked {
        frame: curve.frame_of(h.time_s),
        time_s: h.time_s,
        heard: true,
    };
    let mut middle = vec![pinned_beat(&helpers[0])];
    let mut pins = vec![0];
    let mut periods = Vec::new();
    for (i, pair) in helpers.windows(2).enumerate() {
        let span = span_beats(curve, current, pair, (frames[i], frames[i + 1]));
        periods.push((pair[1].time_s - pair[0].time_s) / (span.len() - 1) as f64);
        middle.extend(span.into_iter().skip(1));
        let end = middle.len() - 1;
        middle[end] = pinned_beat(&pair[1]);
        pins.push(middle.len() - 1);
    }
    let local = |i: usize, t: f64| periods.get(i).copied().unwrap_or(current.period_at(t));
    let first = (frames[0], local(0, helpers[0].time_s));
    let last_i = helpers.len() - 1;
    let last = (
        frames[last_i],
        local(last_i.saturating_sub(1), helpers[last_i].time_s),
    );
    let lead = outer(curve, first, true);
    let trail = outer(curve, last, false);
    let shift = lead.len();
    let pins: Vec<usize> = pins.into_iter().map(|p| p + shift).collect();
    let mut beats = lead;
    beats.extend(middle);
    beats.extend(trail);
    curve.hear(&mut beats);
    for &p in &pins {
        beats[p].heard = true;
    }
    let first_beat = number(current, helpers, &pins);
    Run {
        beats,
        first_beat,
        pins,
        period_s: first.1,
    }
}

/// The beat number of the run's first beat, given where its helpers are.
fn number(current: &TempoMap, helpers: &[Helper], pins: &[usize]) -> i64 {
    let bar = helpers.iter().zip(pins).find_map(|(h, &p)| match h.kind {
        HelperKind::Bar(n) => Some(4 * (n - 1) - p as i64),
        _ => None,
    });
    let downbeat = || {
        helpers
            .iter()
            .zip(pins)
            .find(|(h, _)| h.starts_bar())
            .map(|(h, &p)| {
                let beat = (current.beat_at(h.time_s) / 4.0).round() as i64 * 4;
                beat - p as i64
            })
    };
    bar.or_else(downbeat)
        .unwrap_or_else(|| current.beat_at(helpers[0].time_s).round() as i64 - pins[0] as i64)
}

/// The beats from one helper to the next, both included: the count that
/// tracks best of those allowed, else evenly spaced at the current count.
fn span_beats(
    curve: &Curve,
    current: &TempoMap,
    pair: &[Helper],
    (from, to): (usize, usize),
) -> Vec<Tracked> {
    let (a, b) = (pair[0], pair[1]);
    let guess = (current.beat_at(b.time_s) - current.beat_at(a.time_s)).max(1.0);
    let counts = counts(a, b, guess);
    let best = counts
        .iter()
        .filter_map(|&c| track::pinned(curve.values(), from, to, c))
        .reduce(|best, next| if next.1 > best.1 { next } else { best });
    if let Some((path, _)) = best {
        let mut beats = curve.beats(&path);
        let last = beats.len() - 1;
        beats[0].time_s = a.time_s;
        beats[last].time_s = b.time_s;
        return beats;
    }
    let (count, span_s) = (counts[0], b.time_s - a.time_s);
    (0..=count)
        .map(|k| {
            let time_s = a.time_s + span_s * k as f64 / count as f64;
            Tracked {
                frame: curve.frame_of(time_s),
                time_s,
                heard: false,
            }
        })
        .collect()
}

/// The beat counts tried between two helpers, the likeliest first.
fn counts(a: Helper, b: Helper, guess: f64) -> Vec<usize> {
    if let (HelperKind::Bar(n), HelperKind::Bar(m)) = (a.kind, b.kind) {
        let count = 4 * (m - n);
        let ratio = count as f64 / guess;
        if count >= 1 && (1.0 / COUNT_TRUST..=COUNT_TRUST).contains(&ratio) {
            return vec![count as usize];
        }
    }
    let unit = if a.starts_bar() && b.starts_bar() {
        4
    } else {
        1
    };
    let likeliest = ((guess / unit as f64).round().max(1.0) as usize) * unit;
    let mut counts = vec![likeliest];
    if likeliest > unit {
        counts.push(likeliest - unit);
    }
    counts.push(likeliest + unit);
    counts
}

/// The beats tracked from a helper at frame `from` (not included) to the
/// start of the track (`backwards`) or its end, at about `period_s`.
fn outer(curve: &Curve, (from, period_s): (usize, f64), backwards: bool) -> Vec<Tracked> {
    let period = period_s * ENVELOPE_RATE;
    let values = curve.values();
    let frames: Vec<usize> = if backwards {
        let reversed: Vec<f32> = values[..=from].iter().rev().copied().collect();
        let mut frames: Vec<usize> = track::free(&reversed, period, Some(0))
            .into_iter()
            .skip(1)
            .map(|r| from - r)
            .collect();
        frames.reverse();
        frames
    } else {
        track::free(&values[from..], period, Some(0))
            .into_iter()
            .skip(1)
            .map(|r| from + r)
            .collect()
    };
    curve.beats(&frames)
}

/// The period of beats `range` of the run, by least squares through the
/// time of beat `pin`, when enough of them are heard.
fn period_through(beats: &[Tracked], pin: usize, range: std::ops::Range<usize>) -> Option<f64> {
    let t = beats[pin].time_s;
    let (mut num, mut den, mut heard) = (0.0, 0.0, 0);
    for k in range.filter(|&k| beats[k].heard && k != pin) {
        let m = k as f64 - pin as f64;
        num += m * (beats[k].time_s - t);
        den += m * m;
        heard += 1;
    }
    (heard >= OWN_TEMPO_BEATS && den > 0.0).then_some(num / den)
}

/// Least-squares line through the heard beats: (time of beat 0 of the run,
/// period).
fn line(beats: &[Tracked]) -> Option<(f64, f64)> {
    let heard: Vec<(f64, f64)> = beats
        .iter()
        .enumerate()
        .filter(|(_, b)| b.heard)
        .map(|(k, b)| (k as f64, b.time_s))
        .collect();
    let n = heard.len() as f64;
    if heard.len() < 2 {
        return None;
    }
    let (mk, mt) = heard
        .iter()
        .fold((0.0, 0.0), |(a, b), (k, t)| (a + k / n, b + t / n));
    let (num, den) = heard.iter().fold((0.0, 0.0), |(num, den), (k, t)| {
        (num + (k - mk) * (t - mt), den + (k - mk) * (k - mk))
    });
    let period = num / den;
    Some((mt - period * mk, period))
}

impl Run {
    fn anchor(&self, k: usize, time_s: f64) -> Anchor {
        Anchor {
            time_s,
            beat: self.first_beat + k as i64,
        }
    }

    fn steady(&self) -> Option<TempoMap> {
        let n = self.beats.len();
        let Some((&first, &last)) = self.pins.first().zip(self.pins.last()) else {
            let (start, period) = line(&self.beats)?;
            return TempoMap::constant(60.0 / period, start - period * self.first_beat as f64);
        };
        if first == last {
            let period = period_through(&self.beats, first, 0..n).unwrap_or(self.period_s);
            let pin = self.anchor(first, self.beats[first].time_s);
            return TempoMap::new(vec![pin], 60.0 / period);
        }
        let span_period =
            |a: usize, b: usize| (self.beats[b].time_s - self.beats[a].time_s) / (b - a) as f64;
        let mut anchors = Vec::new();
        let differs = |p: f64, q: f64| (p / q - 1.0).abs() > BIN;
        let lead = self.outermost(0..first, true);
        if let (Some(k), Some(p)) = (lead, period_through(&self.beats, first, 0..first))
            && differs(p, span_period(first, self.pins[1]))
        {
            let t = self.beats[first].time_s - (first - k) as f64 * p;
            anchors.push(self.anchor(k, t));
        }
        anchors.extend(
            self.pins
                .iter()
                .map(|&p| self.anchor(p, self.beats[p].time_s)),
        );
        let before = self.pins[self.pins.len() - 2];
        let trail = self.outermost(last + 1..n, false);
        if let (Some(k), Some(p)) = (trail, period_through(&self.beats, last, last + 1..n))
            && differs(p, span_period(before, last))
        {
            let t = self.beats[last].time_s + (k - last) as f64 * p;
            anchors.push(self.anchor(k, t));
        }
        TempoMap::new(anchors, 60.0 / span_period(first, last))
    }

    /// The heard beat of `range` farthest from the helpers: its first
    /// (`earliest`) or its last.
    fn outermost(&self, range: std::ops::Range<usize>, earliest: bool) -> Option<usize> {
        let mut heard = range.filter(|&k| self.beats[k].heard);
        if earliest {
            heard.next()
        } else {
            heard.next_back()
        }
    }

    fn follow(&self, tolerance_s: f64) -> Option<TempoMap> {
        let is_pin = |k: usize| self.pins.contains(&k);
        let heard = |k: &usize| self.beats[*k].heard || is_pin(*k);
        let lo = (0..self.beats.len()).find(heard)?;
        let hi = (0..self.beats.len()).rev().find(heard)?;
        let beats = &self.beats[lo..=hi];
        let times: Vec<f64> = beats.iter().map(|b| b.time_s).collect();
        let heard: Vec<bool> = beats.iter().map(|b| b.heard).collect();
        let fixed: Vec<bool> = (lo..=hi).map(is_pin).collect();
        let anchors: Vec<Anchor> = simplify::pins(&times, &heard, &fixed, tolerance_s)
            .into_iter()
            .map(|(k, t)| self.anchor(lo + k, t))
            .collect();
        let span = hi - lo;
        let bpm = 60.0 * span.max(1) as f64 / (times[span] - times[0]).max(f64::EPSILON);
        TempoMap::new(anchors, bpm)
    }
}
