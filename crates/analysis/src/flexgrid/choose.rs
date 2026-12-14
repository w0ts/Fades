//! Which grid a track gets: steady unless a flexible one is clearly
//! better. Every track with enough beats gets a steady grid, its bar one
//! and phase from the beat model; a grid with tempo changes replaces it
//! only where it sits measurably more evenly on the audio ([`spread`]),
//! a grid cut where the tempo jumps ([`stretched`]) only where it holds
//! the beats one steady grid cannot, and the grid the track has already stays where both of the model's sit
//! worse than it.

use fades_formats::tempo::{Anchor, Beats as _, TempoMap};

use super::count::count;
use super::fold::folded;
use super::measure::{Curve, spread};
use super::number::Numbered;
use super::phase::in_phase_with;
use super::stretches::{JUMP_GAIN, stretched};
use super::{FlexGrid, fit, fit_at, fit_with};
use crate::tempo::BpmRange;

/// The beats on a grid further than this from it on average (root mean
/// square, s): the grid does not hold them. When neither the steady nor the flexible
/// grid holds, the track keeps the grid it has.
pub const BROKEN_RMS_S: f64 = 0.025;
/// Fewer of the found beats on a grid (within [`super::ON_GRID_S`]) than
/// this share: the grid does not hold them.
pub const MIN_KEPT: f64 = 0.5;
/// A flexible grid is taken when the steady one does not hold, or when its
/// spread is at least this much smaller
/// than the steady grid's, s, …
pub const GAIN_S: f64 = 0.005;
/// … and at most this share of it.
pub const GAIN_SHARE: f64 = 0.75;
/// The grid the track has stays when the model's sits this much more
/// unevenly on the audio than it, s.
pub const KEEP_S: f64 = 0.005;
/// Tempos this close (as a share) count the same beats: the track's grid
/// and the model's are compared, and the track's tempo is tried for the
/// steady grid.
const SAME_BEAT: f64 = 0.01;
/// Downbeats within this of a beat of the track's grid vote for its bar
/// one, s.
const DOWNBEAT_REACH_S: f64 = 0.035;

/// Where the chosen grid comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// One tempo through the model's beats.
    Steady,
    /// Tempo changes on bar lines where the model's beats move.
    Flexible,
    /// Stretches of their own steady tempo where the tempo jumps.
    Stretches,
    /// The grid the track had, bar one moved to the model's downbeats.
    Today,
}

/// Why a track keeps the grid it has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kept {
    /// Too few beats found (of `found`) to count and fit.
    TooFewBeats { found: usize },
    /// Neither grid holds the beats: each grid's distance from the beats
    /// on it (root mean square, s) and the share of the found beats on it.
    Loose {
        steady: (f64, f64),
        flexible: Option<(f64, f64)>,
        stretches: Option<(f64, f64)>,
    },
}

/// A grid and how evenly it sits on the audio ([`spread`], s).
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    pub grid: FlexGrid,
    pub spread_s: Option<f64>,
}

/// The chosen grid, and the ones it was chosen from.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub map: TempoMap,
    pub source: Source,
    pub steady: Judged,
    /// The grid with tempo changes, when the beats asked for any.
    pub flexible: Option<Judged>,
    /// The grid cut where the tempo jumps, when it does.
    pub stretches: Option<Judged>,
    /// How evenly the track's own grid sits, when it has one.
    pub today_spread_s: Option<f64>,
    /// The share of a beat the model's grid was moved by to sit on the
    /// beat of the track's grid ([`in_phase_with`]).
    pub phase_moved: Option<f64>,
}

/// The grid of a track from the beats the model found (s, on the onsets:
/// [`super::on_onsets`]) and its `downbeats` (s), judged on `curve`
/// ([`super::Flux`]), at the beat level of `range`. `today` is the grid
/// the track has. [`Kept`] when the model's beats give no usable grid:
/// the track keeps the grid it has.
pub fn choose(
    beats: &[f64],
    downbeats: &[f64],
    curve: &Curve,
    today: Option<&TempoMap>,
    range: BpmRange,
) -> Result<Choice, Kept> {
    let numbered = count(beats);
    let counted = folded(&numbered, downbeats, range);
    let judge = |grid: FlexGrid| Judged {
        spread_s: spread(&grid.map, curve),
        grid,
    };
    let steady = steady(&counted, downbeats, today, &judge)
        .ok_or(Kept::TooFewBeats { found: beats.len() })?;
    let flexible = fit(&counted, downbeats)
        .filter(|g| g.segments > 1)
        .map(judge);
    // The share of the found beats a grid keeps to, counted at the
    // model's beat level.
    let level = numbered.len() as f64 / counted.len().max(1) as f64;
    let share = |j: &Judged| j.grid.beats_on as f64 * level / beats.len() as f64;
    let holds = |j: &Judged| j.grid.rms_s <= BROKEN_RMS_S && share(j) >= MIN_KEPT;
    // The stretches count their found beats themselves.
    let stretches = stretched(beats, downbeats, range).map(judge);
    let stretch_share = |j: &Judged| j.grid.beats_on as f64 / beats.len() as f64;
    let stretches = stretches
        .filter(|j| j.grid.rms_s <= BROKEN_RMS_S && stretch_share(j) >= share(&steady) + JUMP_GAIN);
    let stretch_rms = stretches.as_ref().map(|j| (j.grid.rms_s, stretch_share(j)));
    let today_spread_s = today.and_then(|t| spread(t, curve));
    let mut chosen = holds(&steady).then_some((&steady, Source::Steady));
    for (candidate, source) in [
        (flexible.as_ref().filter(|f| holds(f)), Source::Flexible),
        (stretches.as_ref(), Source::Stretches),
    ] {
        if let Some(c) = candidate
            && chosen.is_none_or(|(best, _)| better(c, best))
        {
            chosen = Some((c, source));
        }
    }
    let Some((chosen, source)) = chosen else {
        return Err(Kept::Loose {
            steady: (steady.grid.rms_s, share(&steady)),
            flexible: flexible.as_ref().map(|f| (f.grid.rms_s, share(f))),
            stretches: stretch_rms,
        });
    };
    let (mut map, mut chosen_spread) = (chosen.grid.map.clone(), chosen.spread_s);
    // The beat the track's grid sits on stays.
    let end = beats.last().copied().unwrap_or(0.0);
    let phase_moved = today
        .and_then(|t| in_phase_with(&map, t, curve, end))
        .map(|(moved, by)| {
            chosen_spread = spread(&moved, curve);
            map = moved;
            by
        });
    let (map, source) = match today {
        Some(t) if keeps(t, &map, today_spread_s, chosen_spread) => {
            (with_bar_one(t, downbeats), Source::Today)
        }
        _ => (map, source),
    };
    Ok(Choice {
        map,
        source,
        steady,
        flexible,
        stretches,
        today_spread_s,
        phase_moved,
    })
}

/// The steady grid through `counted` that sits most evenly on the audio:
/// at the model's tempo, or at the track's own when the two are within
/// [`SAME_BEAT`] (the model's beats wobble; the track's tempo was measured
/// on the whole track).
fn steady(
    counted: &[Numbered],
    downbeats: &[f64],
    today: Option<&TempoMap>,
    judge: &dyn Fn(FlexGrid) -> Judged,
) -> Option<Judged> {
    let model = judge(fit_with(counted, downbeats, f64::INFINITY, 1)?);
    let end = counted.last()?.time_s;
    let own = today
        .map(|t| t.main_bpm(end))
        .filter(|&bpm| same_beat(bpm, model.grid.map.bpm()))
        .and_then(|bpm| fit_at(counted, downbeats, bpm))
        .map(judge);
    Some(match own {
        Some(own) if evener(own.spread_s, model.spread_s) => own,
        _ => model,
    })
}

/// Whether the flexible grid sits clearly more evenly than the steady one
/// ([`GAIN_S`], [`GAIN_SHARE`]).
fn better(flexible: &Judged, steady: &Judged) -> bool {
    let (Some(f), Some(s)) = (flexible.spread_s, steady.spread_s) else {
        return false;
    };
    f + GAIN_S <= s && f <= GAIN_SHARE * s
}

/// Whether the track keeps its grid `today` rather than `chosen`: both
/// count the same beats and the chosen one sits [`KEEP_S`] more unevenly.
fn keeps(today: &TempoMap, chosen: &TempoMap, today_s: Option<f64>, chosen_s: Option<f64>) -> bool {
    let (Some(t), Some(c)) = (today_s, chosen_s) else {
        return false;
    };
    let at = chosen.anchors()[0].time_s.max(0.0) + 30.0;
    same_beat(60.0 / today.period_at(at), 60.0 / chosen.period_at(at)) && c > t + KEEP_S
}

/// Whether spread `a` is smaller than `b`; a grid that cannot be judged
/// is not.
fn evener(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a < b,
        (Some(_), None) => true,
        _ => false,
    }
}

fn same_beat(a: f64, b: f64) -> bool {
    (a / b - 1.0).abs() <= SAME_BEAT
}

/// `map` numbered so its bar ones fall where most `downbeats` are; as it
/// is without downbeats near its beats.
pub fn with_bar_one(map: &TempoMap, downbeats: &[f64]) -> TempoMap {
    let mut votes = [0usize; 4];
    for &d in downbeats {
        let beat = map.beat_at(d);
        let nearest = beat.round();
        if (map.time_of(nearest) - d).abs() <= DOWNBEAT_REACH_S {
            votes[nearest.rem_euclid(4.0) as usize] += 1;
        }
    }
    let Some(shift) = (0..4).filter(|&r| votes[r] > 0).max_by_key(|&r| votes[r]) else {
        return map.clone();
    };
    let anchors = map
        .anchors()
        .iter()
        .map(|a| Anchor {
            beat: a.beat - shift as i64,
            ..*a
        })
        .collect();
    TempoMap::new(anchors, map.bpm())
        .map_or_else(|| map.clone(), |m| m.with_helpers(map.helpers().to_vec()))
}

#[cfg(test)]
mod tests;
