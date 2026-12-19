//! A beat grid fitted to the beats and downbeats the beat model finds
//! ([`crate::beats`]): one steady tempo where the beats keep to it within
//! [`TOLERANCE_S`], and stretches of their own tempo, from bar line to bar
//! line, only where the beats really move. Bar one is where most of the
//! found downbeats fall. The grid is a [`TempoMap`] whose beat 0 starts a
//! bar.
//!
//! The steps ([`analyse`]): the found beats moved onto the onsets
//! ([`on_onsets`]), numbered ([`count`]), brought to the shown beat level
//! ([`folded`]), fitted steady and with tempo changes ([`fit`]), and the
//! grid chosen ([`choose`]).

mod bar_one;
mod choose;
mod count;
mod fold;
mod follow;
mod half_beat;
mod harder;
mod measure;
mod number;
mod onsets;
mod phase;
mod segments;
mod stretches;
mod wrong_tempo;

pub use bar_one::{bar_one, bar_votes, bass_votes, settled};
pub use choose::{Choice, Judged, Kept, Source, choose};
pub use count::count;
pub use fold::folded;
pub use follow::{follow, usual_interval};
pub use half_beat::{kick_on_beat, model_on_beat, off_the_half_beat};
pub use harder::{Candidate, TIGHTER_S, adopt, harder};
pub use measure::{Curve, Drift, Flux, MIN_WINDOWS, Offset, drift, offsets, spread};
pub use number::{Numbered, bar_phase, without_strays};
pub use onsets::on_onsets;
pub use phase::{ONSETS_KEPT, PHASE_KEEP, in_phase_with, onset_strength, phase_gap};
pub use stretches::{JUMP, JUMP_GAIN, MIN_STRETCH_S, stretched};
pub use wrong_tempo::at_the_models_tempo;

use fades_formats::tempo::{Anchor, TempoMap};

use segments::{Bars, fit_knots, knots, with_beats};

/// How far the mean beat of any two bars in a row may sit from the
/// steady tempo's line before the tempo is taken to move there, s.
pub const TOLERANCE_S: f64 = 0.015;
/// Stretches shorter than this many bars count twice when the tempo
/// changes are chosen: the grid follows lasting changes, not every bar.
pub const MIN_BARS: usize = 8;
/// A beat this close to its grid beat is on the grid, s.
pub const ON_GRID_S: f64 = 0.05;
/// Beats it takes to fit a grid at all.
const MIN_BEATS: usize = 16;
/// A steady tempo this close to a whole number is rounded to it when the
/// beats still keep to the rounded tempo within [`TOLERANCE_S`].
const ROUND_BPM: f64 = 0.02;

/// `map`, a grid of the tempo analysis, with what the model's `beats` (s)
/// show to be wrong in it put right: its tempo first
/// ([`at_the_models_tempo`]), then its beats ([`off_the_half_beat`]). `None`
/// when both are fine.
pub fn put_right(map: &TempoMap, beats: &[f64], mono: &[f32]) -> Option<TempoMap> {
    let tempo = at_the_models_tempo(map, beats, mono);
    off_the_half_beat(tempo.as_ref().unwrap_or(map), beats, mono).or(tempo)
}

/// Where the onsets the beats are moved onto, and grids are judged on,
/// come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnsetSource {
    /// The track as it is.
    Mix,
    /// The track's drum stem: its hits without the other parts' onsets.
    Drums,
}

/// The audio the onsets come from: the drum stem when the track has one,
/// else the mix (both mono at the analysis rate).
pub fn onset_audio<'a>(mix: &'a [f32], drums: Option<&'a [f32]>) -> (&'a [f32], OnsetSource) {
    match drums {
        Some(d) => (d, OnsetSource::Drums),
        None => (mix, OnsetSource::Mix),
    }
}

/// The grid of a track from the beats and downbeats the model `found`, the
/// beats moved onto the onsets of `onsets` ([`onset_audio`]) and the
/// grids judged on them ([`choose`]). `today` is the grid the track has.
/// [`Kept`]: the track keeps it.
pub fn analyse(
    found: &crate::beats::Detected,
    onsets: &[f32],
    today: Option<&TempoMap>,
    range: crate::tempo::BpmRange,
) -> Result<Choice, Kept> {
    let envelopes = crate::onset::envelopes(onsets);
    let (timed, _) = on_onsets(&found.beats, &crate::tempo::novelty(&envelopes));
    let flux = Flux::new(&envelopes);
    choose(&timed, &found.downbeats, &flux.curve(), today, range)
}

/// A fitted grid and how it fits.
#[derive(Debug, Clone, PartialEq)]
pub struct FlexGrid {
    pub map: TempoMap,
    /// Stretches of steady tempo (1: one tempo for the whole track).
    pub segments: usize,
    /// The share of the found downbeats on the grid's bar ones.
    pub downbeat_share: f64,
    /// The beats the grid was fitted to.
    pub beats_used: usize,
    /// Of those, the beats within [`ON_GRID_S`] of the grid.
    pub beats_on: usize,
    /// Root mean square distance of the beats on the grid from it, s.
    pub rms_s: f64,
    /// The farthest any bar's mean beat (three beats or more) sits from
    /// the grid, s.
    pub worst_bar_s: f64,
}

/// The grid of the counted `beats` ([`count`]) and the
/// `downbeats` (s), as [`fit_with`] with the usual tolerance.
pub fn fit(beats: &[Numbered], downbeats: &[f64]) -> Option<FlexGrid> {
    fit_with(beats, downbeats, TOLERANCE_S, MIN_BARS)
}

/// The grid of `beats` and `downbeats`: stray beats left out, bar one
/// taken from the downbeats, the tempo changes chosen on bar lines
/// (`tolerance_s`, `min_bars`: [`segments::knots`]) and the bar lines'
/// times fitted to all the beats.
/// `None` with too few beats.
pub fn fit_with(
    beats: &[Numbered],
    downbeats: &[f64],
    tolerance_s: f64,
    min_bars: usize,
) -> Option<FlexGrid> {
    let ready = Prepared::new(beats, downbeats)?;
    let (clean, bars) = (&ready.clean, &ready.bars);
    let lines: Vec<i64> = knots(bars, tolerance_s, min_bars)
        .into_iter()
        .map(|m| bars.line_beat(m))
        .collect();
    let lines = with_beats(clean, &lines);
    let map = if lines.len() == 2 {
        steady(bars, tolerance_s)?
    } else {
        let times = fit_knots(clean, &lines)?;
        let anchors = lines
            .iter()
            .zip(&times)
            .map(|(&beat, &time_s)| Anchor {
                time_s,
                beat: beat - lines[0],
            })
            .collect();
        TempoMap::new(
            anchors,
            60.0 * (lines[1] - lines[0]) as f64 / (times[1] - times[0]),
        )?
    };
    Some(ready.grid(map))
}

/// One steady grid at `bpm` through `beats`, bar one from `downbeats`
/// (as [`fit_with`]). `None` with too few beats.
pub fn fit_at(beats: &[Numbered], downbeats: &[f64], bpm: f64) -> Option<FlexGrid> {
    let ready = Prepared::new(beats, downbeats)?;
    let period = 60.0 / bpm;
    let a = ready.bars.intercept(period)?;
    let map = TempoMap::constant(bpm, a.rem_euclid(4.0 * period))?;
    Some(ready.grid(map))
}

/// The beats a grid is fitted to: strays left out, numbered from bar one
/// (by the downbeats' vote), and summed bar by bar.
struct Prepared {
    clean: Vec<Numbered>,
    bars: Bars,
    downbeat_share: f64,
}

impl Prepared {
    fn new(beats: &[Numbered], downbeats: &[f64]) -> Option<Self> {
        let kept = without_strays(beats);
        let (phase, downbeat_share) = bar_phase(&kept, downbeats);
        let clean: Vec<Numbered> = kept
            .iter()
            .map(|b| Numbered {
                beat: b.beat + phase,
                ..*b
            })
            .collect();
        if clean.len() < MIN_BEATS {
            return None;
        }
        let bars = Bars::new(&clean)?;
        Some(Self {
            clean,
            bars,
            downbeat_share,
        })
    }

    /// `map` with how it fits these beats.
    fn grid(&self, map: TempoMap) -> FlexGrid {
        let (beats_on, rms_s, worst_bar_s) = fit_error(&map, &self.clean);
        FlexGrid {
            segments: map.anchors().len().saturating_sub(1).max(1),
            map,
            downbeat_share: self.downbeat_share,
            beats_used: self.clean.len(),
            beats_on,
            rms_s,
            worst_bar_s,
        }
    }
}

/// One tempo for all of `bars`, rounded to a whole BPM when that still
/// holds; beat 0 on the first bar line at or after the track's start.
fn steady(bars: &Bars, tolerance_s: f64) -> Option<TempoMap> {
    let (a, period) = bars.line(0, bars.len())?;
    let bpm = 60.0 / period;
    let whole = bpm.round();
    let (a, period) = if (bpm - whole).abs() <= ROUND_BPM {
        let rounded = 60.0 / whole;
        let line = (bars.intercept(rounded)?, rounded);
        if bars.worst_bar(0, bars.len(), line) <= tolerance_s {
            line
        } else {
            (a, period)
        }
    } else {
        (a, period)
    };
    let bar = 4.0 * period;
    let first = a.rem_euclid(bar);
    TempoMap::constant(60.0 / period, first)
}

/// How `beats` (numbered from bar one) sit on `map`: how many are within
/// [`ON_GRID_S`] of their grid beat, the root mean square distance of those
/// (one beat counted wrong does not make a grid bad), and the farthest a
/// bar's mean beat sits from it, s.
fn fit_error(map: &TempoMap, beats: &[Numbered]) -> (usize, f64, f64) {
    use fades_formats::tempo::Beats as _;
    let Some(first) = beats.first() else {
        return (0, 0.0, 0.0);
    };
    // The map's beat numbers start at its first pin's bar.
    let shift = (map.beat_at(first.time_s) - first.beat as f64).round();
    let miss = |b: &Numbered| b.time_s - map.time_of(b.beat as f64 + shift);
    let on: Vec<f64> = beats
        .iter()
        .map(miss)
        .filter(|m| m.abs() <= ON_GRID_S)
        .collect();
    let rms = (on.iter().map(|m| m * m).sum::<f64>() / on.len().max(1) as f64).sqrt();
    let mut worst: f64 = 0.0;
    for bar in beats.chunk_by(|x, y| x.beat.div_euclid(4) == y.beat.div_euclid(4)) {
        if bar.len() >= 3 {
            let mean = bar.iter().map(miss).sum::<f64>() / bar.len() as f64;
            worst = worst.max(mean.abs());
        }
    }
    (on.len(), rms, worst)
}

#[cfg(test)]
mod tests;
