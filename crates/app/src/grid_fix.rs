//! Fixing a wrong beat grid from what the phase meter says.
//!
//! A track whose grid is off sounds wrong when the decks' grids agree. The
//! DJ nudges it until it sounds right, which leaves the two grids standing
//! apart: the sync's phase, a fraction of a beat in −0.5 … +0.5. With the
//! tempos locked that number holds still; with them apart it runs and
//! wraps, and means nothing. So only a settled reading is used
//! ([`PhaseTracker`]).
//!
//! The deck's FIX button moves the grid by the settled phase.
//!
//! There is no cap on a reading: ±0.5 looks ambiguous (half a beat early
//! or late?) but the two differ by a whole beat, and a grid moved by a
//! whole beat is the same grid.

use fades_formats::tempo::{Beats, TempoMap};

/// How long a reading must hold, how many samples that needs, and how far
/// it may wander meanwhile (in beats). Sampled about once a second.
pub const SETTLE_SECONDS: f64 = 3.0;
pub const SETTLE_SAMPLES: usize = 3;
pub const SETTLE_TOLERANCE: f64 = 0.01;
/// A reading older than this says nothing about now.
pub const STALE_SECONDS: f64 = 5.0;
/// How often the phase is sampled.
pub const SAMPLE_SECONDS: f64 = 1.0;

/// A phase in beats as seconds at `bpm`; `None` without a tempo.
pub fn phase_to_s(phase: f64, bpm: f64) -> Option<f64> {
    (bpm > 0.0).then_some(phase * 60.0 / bpm)
}

/// The map moved by `phase` beats at `bpm`: one tempo moves its anchor
/// ([`shifted_anchor`]); otherwise the stretch at `at_s` moves.
pub fn fixed_map(map: &TempoMap, at_s: f64, phase: f64, bpm: f64) -> Option<TempoMap> {
    if map.is_constant() {
        let anchor_s = shifted_anchor(map.anchors()[0].time_s, phase, bpm)?;
        return map.with_anchor_moved(0, anchor_s);
    }
    map.with_stretch_shifted(at_s, phase_to_s(phase, bpm)?)
}

/// The grid anchor moved by `phase` beats at `bpm`, never before the
/// file's start. `None` without a tempo.
pub fn shifted_anchor(anchor_s: f64, phase: f64, bpm: f64) -> Option<f64> {
    let offset = phase_to_s(phase, bpm)?;
    let beat = 60.0 / bpm;
    let mut moved = anchor_s + offset;
    while moved < 0.0 {
        moved += beat;
    }
    Some(moved)
}

/// The recent phase readings of each deck, and whether one has settled.
#[derive(Debug, Clone, Default)]
pub struct PhaseTracker {
    decks: [Vec<(f64, f64)>; 4],
}

impl PhaseTracker {
    pub fn add(&mut self, deck: usize, phase: f64, at: f64) {
        let Some(samples) = self.decks.get_mut(deck) else {
            return;
        };
        samples.push((at, phase));
        samples.retain(|&(t, _)| t >= at - STALE_SECONDS * 2.0);
    }

    pub fn clear(&mut self, deck: usize) {
        if let Some(samples) = self.decks.get_mut(deck) {
            samples.clear();
        }
    }

    pub fn latest(&self, deck: usize) -> Option<f64> {
        self.decks.get(deck)?.last().map(|&(_, p)| p)
    }

    /// Whether the deck's phase held still long enough to be the grid's
    /// error: a drifting phase (tempos apart) is not settled, nor a wrap.
    pub fn settled(&self, deck: usize, now: f64) -> bool {
        let Some(samples) = self.decks.get(deck) else {
            return false;
        };
        let Some(&(last, _)) = samples.last() else {
            return false;
        };
        if samples.len() < SETTLE_SAMPLES || now - last > STALE_SECONDS {
            return false;
        }
        let window: Vec<(f64, f64)> = samples
            .iter()
            .copied()
            .filter(|&(t, _)| now - t <= SETTLE_SECONDS)
            .collect();
        if window.len() < SETTLE_SAMPLES
            || window[window.len() - 1].0 - window[0].0 < SETTLE_SECONDS - 1.5
        {
            return false;
        }
        let (lo, hi) = window
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), &(_, p)| {
                (lo.min(p), hi.max(p))
            });
        hi - lo <= SETTLE_TOLERANCE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_moves_the_anchor_by_that_much_of_a_beat() {
        let anchor = |anchor_s, phase, bpm| {
            let map = TempoMap::constant(120.0, anchor_s).unwrap();
            fixed_map(&map, anchor_s, phase, bpm).map(|m| m.anchors()[0].time_s)
        };
        assert!((anchor(1.0, 0.25, 120.0).unwrap() - 1.125).abs() < 1e-12);
        // Before the start: a whole beat later.
        assert!((anchor(0.1, -0.4, 120.0).unwrap() - 0.4).abs() < 1e-12);
        assert_eq!(anchor(1.0, 0.1, 0.0), None);
    }

    #[test]
    fn a_phase_that_holds_still_settles() {
        let mut t = PhaseTracker::default();
        for s in 0..4 {
            t.add(1, 0.12 + f64::from(s) * 0.001, f64::from(s));
        }
        assert!(t.settled(1, 3.0));
        assert_eq!(t.latest(1), Some(0.123));
        // Gone quiet.
        assert!(!t.settled(1, 9.0));
        assert!(!t.settled(0, 3.0));
    }

    #[test]
    fn a_drifting_phase_does_not_settle() {
        let mut t = PhaseTracker::default();
        for s in 0..5 {
            t.add(0, f64::from(s) * 0.05, f64::from(s));
        }
        assert!(!t.settled(0, 4.0));
        let mut short = PhaseTracker::default();
        short.add(0, 0.1, 0.0);
        short.add(0, 0.1, 0.5);
        assert!(!short.settled(0, 0.5));
    }
}
