//! How well a grid sits on the audio: for every two bars, the shift of the
//! grid's beats that lines them up best with an onset curve (the spectral
//! flux, or the beat model's activation), and from those shifts the drift
//! from the start to the end of the track, and how evenly it sits
//! ([`spread`]).

use fades_formats::tempo::Beats;

use super::number::median;
use crate::onset::{ENVELOPE_RATE, Envelopes};

/// Grid beats per measured window (two bars), and beats between windows.
const WINDOW_BEATS: usize = 8;
const STEP_BEATS: usize = 4;
/// Shifts tried either way, s, and their step.
const REACH_S: f64 = 0.070;
const STEP_S: f64 = 0.001;
/// A window counts when its best shift scores at least this much more than
/// the average shift: the beats there stand out of the curve.
const CLEAR: f64 = 1.5;
/// Windows whose median shift [`Drift::max_s`] follows.
const SMOOTH: usize = 5;
/// The start and the end compared for the drift, s.
const EDGE_S: f64 = 60.0;
/// Fewest clear windows for [`spread`] to judge a grid.
pub const MIN_WINDOWS: usize = 8;

/// An onset curve: `values[i]` at `start_s + i / rate`, none negative.
#[derive(Debug, Clone, Copy)]
pub struct Curve<'a> {
    pub values: &'a [f32],
    pub start_s: f64,
    pub rate: f64,
}

impl Curve<'_> {
    /// The curve at `t_s`, read between its points; 0 outside.
    fn at(&self, t_s: f64) -> f64 {
        let at = (t_s - self.start_s) * self.rate;
        if at < 0.0 {
            return 0.0;
        }
        let i = at.floor() as usize;
        let (Some(&here), Some(&next)) = (self.values.get(i), self.values.get(i + 1)) else {
            return 0.0;
        };
        let frac = at - i as f64;
        f64::from(here) * (1.0 - frac) + f64::from(next) * frac
    }

    fn end_s(&self) -> f64 {
        self.start_s + self.values.len() as f64 / self.rate
    }
}

/// The shift of the grid's beats around `time_s` that best meets the
/// audio, s (positive: the audio is later than the grid).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Offset {
    pub time_s: f64,
    pub shift_s: f64,
}

/// The [`Offset`] of every two bars of `grid` over `curve` where the
/// beats stand out clearly enough to tell.
pub fn offsets(grid: &impl Beats, curve: &Curve) -> Vec<Offset> {
    let beats: Vec<f64> = grid.beats_in(0.0, curve.end_s()).map(|(t, _)| t).collect();
    let steps = (2.0 * REACH_S / STEP_S).round() as usize;
    let shift = |k: usize| -REACH_S + k as f64 * STEP_S;
    let mut out = Vec::new();
    let mut from = 0;
    while from + WINDOW_BEATS <= beats.len() {
        let window = &beats[from..from + WINDOW_BEATS];
        let scores: Vec<f64> = (0..=steps)
            .map(|k| window.iter().map(|&t| curve.at(t + shift(k))).sum())
            .collect();
        let mean = scores.iter().sum::<f64>() / scores.len() as f64;
        let (best, &top) = scores
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .expect("shifts to try");
        if top > 0.0 && top >= CLEAR * mean && best > 0 && best < steps {
            let fine = crate::onset::parabolic_offset(
                scores[best - 1] as f32,
                top as f32,
                scores[best + 1] as f32,
            );
            out.push(Offset {
                time_s: f64::midpoint(window[0], window[WINDOW_BEATS - 1]),
                shift_s: shift(best) + fine * STEP_S,
            });
        }
        from += STEP_BEATS;
    }
    out
}

/// The spectral flux of all bands with its slow trend taken off: the onset
/// curve grids are judged against.
#[derive(Debug, Clone, PartialEq)]
pub struct Flux(Vec<f32>);

/// The trend taken off the flux: a quarter of a second either way.
const TREND_S: f64 = 0.25;

impl Flux {
    pub fn new(envelopes: &Envelopes) -> Self {
        let radius = (TREND_S * ENVELOPE_RATE) as usize;
        Self(
            crate::onset::detrend(&envelopes.full, radius)
                .into_iter()
                .map(|v| v.max(0.0))
                .collect(),
        )
    }

    pub fn curve(&self) -> Curve<'_> {
        Curve {
            values: &self.0,
            start_s: Envelopes::time_of(0.0),
            rate: ENVELOPE_RATE,
        }
    }
}

/// How unevenly `grid` sits on `curve`: nine windows in ten have their
/// shift within this of the median shift, s. A grid whose tempo is off, or
/// that misses where the tempo moves, spreads its shifts. `None` with
/// fewer than [`MIN_WINDOWS`] windows clear enough to tell.
pub fn spread(grid: &impl Beats, curve: &Curve) -> Option<f64> {
    let shifts: Vec<f64> = offsets(grid, curve).iter().map(|o| o.shift_s).collect();
    if shifts.len() < MIN_WINDOWS {
        return None;
    }
    let all = median(shifts.clone())?;
    let mut apart: Vec<f64> = shifts.iter().map(|s| (s - all).abs()).collect();
    apart.sort_by(f64::total_cmp);
    Some(apart[(apart.len() * 9 / 10).min(apart.len() - 1)])
}

/// How a grid moves against the audio over a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drift {
    /// Median shift over the first and over the last minute, s.
    pub first_s: f64,
    pub last_s: f64,
    /// The farthest the shift gets from the median of all, s, each
    /// window's shift taken as the median of it and its neighbours
    /// ([`SMOOTH`] windows: one window alone is often a fill or a break).
    pub max_s: f64,
    /// Nine windows in ten are within this of that median, s.
    pub p90_s: f64,
    /// Windows measured, and windows in the track.
    pub windows: usize,
}

/// The [`Drift`] of `offsets` over a track of `duration_s`. `None`
/// without offsets at both ends.
pub fn drift(offsets: &[Offset], duration_s: f64) -> Option<Drift> {
    let median_of = |pick: &dyn Fn(&Offset) -> bool| {
        let v: Vec<f64> = offsets
            .iter()
            .filter(|o| pick(o))
            .map(|o| o.shift_s)
            .collect();
        median(v)
    };
    let first_s = median_of(&|o| o.time_s < EDGE_S)?;
    let last_s = median_of(&|o| o.time_s > duration_s - EDGE_S)?;
    let all = median_of(&|_| true)?;
    let mut spread: Vec<f64> = offsets.iter().map(|o| (o.shift_s - all).abs()).collect();
    spread.sort_by(f64::total_cmp);
    let shifts: Vec<f64> = offsets.iter().map(|o| o.shift_s).collect();
    let max_s = shifts
        .windows(SMOOTH.min(shifts.len()))
        .filter_map(|w| median(w.to_vec()))
        .map(|m| (m - all).abs())
        .fold(0.0, f64::max);
    let p90_s = spread[(spread.len() * 9 / 10).min(spread.len() - 1)];
    Some(Drift {
        first_s,
        last_s,
        max_s,
        p90_s,
        windows: offsets.len(),
    })
}

#[cfg(test)]
mod tests {
    use fades_formats::tempo::TempoMap;

    use super::*;

    /// A click curve at `rate` with a click at every time of `beats`.
    fn clicks(beats: impl Iterator<Item = f64>, len_s: f64, rate: f64) -> Vec<f32> {
        let mut v = vec![0.0f32; (len_s * rate) as usize];
        for t in beats {
            let i = (t * rate).round() as usize;
            if let Some(x) = v.get_mut(i) {
                *x = 1.0;
            }
        }
        v
    }

    #[test]
    fn a_grid_on_the_clicks_has_no_shift() {
        let rate = 1000.0;
        let grid = TempoMap::constant(120.0, 0.25).unwrap();
        let v = clicks((0..400).map(|k| 0.25 + 0.5 * f64::from(k)), 200.0, rate);
        let curve = Curve {
            values: &v,
            start_s: 0.0,
            rate,
        };
        let found = offsets(&grid, &curve);
        assert!(found.len() > 90);
        assert!(found.iter().all(|o| o.shift_s.abs() < 0.0015), "{found:?}");
    }

    #[test]
    fn a_slower_track_drifts_late() {
        // The audio at 119.98 BPM under a 120 BPM grid: 200 s later it is
        // about 33 ms late.
        let rate = 1000.0;
        let grid = TempoMap::constant(120.0, 0.0).unwrap();
        let period = 60.0 / 119.98;
        let v = clicks((0..400).map(|k| f64::from(k) * period), 200.0, rate);
        let curve = Curve {
            values: &v,
            start_s: 0.0,
            rate,
        };
        let d = drift(&offsets(&grid, &curve), 200.0).unwrap();
        assert!(d.first_s.abs() < 0.008, "{d:?}");
        assert!((d.last_s - 0.029).abs() < 0.008, "{d:?}");
        assert!(d.max_s > 0.012 && d.max_s < 0.025, "{d:?}");
    }

    #[test]
    fn a_grid_off_the_tempo_spreads_more_than_one_on_it() {
        let rate = 1000.0;
        let period = 60.0 / 119.9;
        let v = clicks((0..400).map(|k| f64::from(k) * period), 200.0, rate);
        let curve = Curve {
            values: &v,
            start_s: 0.0,
            rate,
        };
        let on = TempoMap::constant(119.9, 0.0).unwrap();
        let off = TempoMap::constant(120.0, 0.0).unwrap();
        let (on, off) = (spread(&on, &curve).unwrap(), spread(&off, &curve).unwrap());
        assert!(on < 0.002, "{on}");
        assert!(off > 0.02, "{off}");
    }

    #[test]
    fn silence_measures_nothing() {
        let v = vec![0.0f32; 10_000];
        let curve = Curve {
            values: &v,
            start_s: 0.0,
            rate: 100.0,
        };
        let grid = TempoMap::constant(120.0, 0.0).unwrap();
        assert_eq!(offsets(&grid, &curve), Vec::new());
        assert_eq!(drift(&[], 100.0), None);
        assert_eq!(spread(&grid, &curve), None);
    }
}
