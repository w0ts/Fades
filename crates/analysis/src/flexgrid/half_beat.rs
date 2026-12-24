//! The tempo analysis can take a strong off-beat for the beat: its grid then
//! sits half a beat off all along. The beat model's beats tell
//! ([`model_on_beat`]), unless the kick is clearly on the grid's beats
//! ([`kick_on_beat`]): the model takes an off-beat for the beat now and then too.

use fades_formats::tempo::{Anchor, Beats as _, TempoMap};

use crate::signal::ANALYSIS_RATE;

/// A model beat is on a grid's beat, or halfway between two, this close (a
/// share of a beat).
const NEAR_BEAT: f64 = 0.12;
/// How many of the model's beats it takes to tell.
const MIN_BEATS: usize = 16;
/// With no more than this share of the model's beats on the grid's, and the
/// others halfway between, the grid is half a beat off …
const MODEL_OFF: f64 = 0.25;
/// … unless this share of the kick is on the grid's beats. Measured on 802 of
/// the User's tracks against Traktor's beats: 35 got right and 3 wrong, against
/// 37 and 7 without the kick; anything from 0.6 to 0.7 does the same.
const KICK_STAYS: f64 = 0.65;
/// The kick is looked for below this, Hz …
const KICK_BELOW_HZ: f32 = 120.0;
/// … in steps of this many samples, fine enough to tell the places apart.
const STEP: usize = 256;

/// `map`, a grid of the tempo analysis, half a beat on when the model's
/// `beats` (s) are halfway between its beats: the tempo analysis can take a
/// strong off-beat for the beat. `None` when its beats are fine, or the kick
/// in `mono` (at the analysis rate) is on them whatever the model says.
pub fn off_the_half_beat(map: &TempoMap, beats: &[f64], mono: &[f32]) -> Option<TempoMap> {
    if model_on_beat(map, beats)? > MODEL_OFF
        || kick_on_beat(map, mono).is_some_and(|on| on >= KICK_STAYS)
    {
        return None;
    }
    if map.is_constant() {
        let half = map.period_at(0.0) / 2.0;
        let first = map.anchors()[0].time_s;
        let lead = crate::tempo::GRID_LEAD_S;
        let moved = if first - half >= -lead {
            first - half
        } else {
            first + half
        };
        return TempoMap::constant(map.bpm(), moved.max(0.0))
            .map(|m| m.with_helpers(map.helpers().to_vec()));
    }
    let anchors = map
        .anchors()
        .iter()
        .map(|a| Anchor {
            time_s: map.time_of(a.beat as f64 + 0.5),
            beat: a.beat,
        })
        .collect();
    TempoMap::new(anchors, map.bpm()).map(|m| m.with_helpers(map.helpers().to_vec()))
}

/// Of the model's beats on `grid`'s beats or halfway between them, the share
/// on the beats; `None` with few on either.
pub fn model_on_beat(grid: &TempoMap, beats: &[f64]) -> Option<f64> {
    let near = |shift: f64| {
        let off = |b: &&f64| {
            let at = grid.beat_at(**b) + shift;
            (at - at.round()).abs() <= NEAR_BEAT
        };
        beats.iter().filter(off).count()
    };
    let (on, half) = (near(0.0), near(0.5));
    (on + half >= MIN_BEATS && 2 * (on + half) >= beats.len())
        .then(|| on as f64 / (on + half) as f64)
}

/// Of the low end's rises at `grid`'s beats and halfway between them, the
/// share at the beats; `None` without a low end.
pub fn kick_on_beat(grid: &TempoMap, mono: &[f32]) -> Option<f64> {
    let low = low_pass(mono);
    let level: Vec<f32> = low
        .chunks(STEP)
        .map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    let rise = |t: f64| {
        let at = (t * f64::from(ANALYSIS_RATE) / STEP as f64).round() as usize;
        let before = level.get(at.saturating_sub(4)).copied().unwrap_or(0.0);
        let after = level.iter().skip(at).take(5).copied().fold(0.0, f32::max);
        f64::from((after - before).max(0.0))
    };
    let end = grid.beat_at(mono.len() as f64 / f64::from(ANALYSIS_RATE)) as i64;
    let (mut on, mut half) = (0.0, 0.0);
    for beat in 1..end {
        on += rise(grid.time_of(beat as f64));
        half += rise(grid.time_of(beat as f64 + 0.5));
    }
    (on + half > 1.0).then_some(on / (on + half))
}

/// `mono` below [`KICK_BELOW_HZ`] (two one-pole filters in a row).
fn low_pass(mono: &[f32]) -> Vec<f32> {
    let k = 1.0 - (-2.0 * std::f32::consts::PI * KICK_BELOW_HZ / ANALYSIS_RATE as f32).exp();
    let (mut a, mut b) = (0.0f32, 0.0f32);
    mono.iter()
        .map(|&x| {
            a += k * (x - a);
            b += k * (a - b);
            b
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kick twice a second from 0.1 s on, for 20 s.
    fn kicks() -> Vec<f32> {
        let rate = f64::from(ANALYSIS_RATE);
        (0..(20.0 * rate) as usize)
            .map(|i| {
                let since = (i as f64 / rate - 0.1).rem_euclid(0.5);
                let wave = (2.0 * std::f64::consts::PI * 55.0 * since).sin();
                (wave * (-since * 18.0).exp()) as f32
            })
            .collect()
    }

    #[test]
    fn the_kick_and_the_model_tell_the_beats_from_the_places_between() {
        let mono = kicks();
        let beats: Vec<f64> = (0..39).map(|k| 0.1 + 0.5 * f64::from(k)).collect();
        let on = TempoMap::constant(120.0, 0.1).unwrap();
        let between = TempoMap::constant(120.0, 0.35).unwrap();
        assert!(kick_on_beat(&on, &mono).unwrap() > 0.8);
        assert!(kick_on_beat(&between, &mono).unwrap() < 0.2);
        assert_eq!(model_on_beat(&on, &beats), Some(1.0));
        assert_eq!(model_on_beat(&between, &beats), Some(0.0));
        assert_eq!(model_on_beat(&on, &beats[..5]), None);
        assert_eq!(kick_on_beat(&on, &vec![0.0; 1 << 18]), None);
    }

    #[test]
    fn a_grid_with_the_kick_on_its_beats_stays_whatever_the_model_says() {
        let mono = kicks();
        let between: Vec<f64> = (0..39).map(|k| 0.35 + 0.5 * f64::from(k)).collect();
        let on = TempoMap::constant(120.0, 0.1).unwrap();
        assert_eq!(off_the_half_beat(&on, &between, &mono), None);
        assert!(off_the_half_beat(&on, &between, &[]).is_some(), "no kick");
        let off = TempoMap::constant(120.0, 0.35).unwrap();
        let beats: Vec<f64> = between.iter().map(|b| b - 0.25).collect();
        assert!(off_the_half_beat(&off, &beats, &mono).is_some());
    }

    #[test]
    fn a_grid_on_the_off_beat_moves_half_a_beat_onto_the_models() {
        let beats: Vec<f64> = (0..60).map(|k| 0.1 + 0.5 * f64::from(k)).collect();
        let late = TempoMap::constant(120.0, 0.35).unwrap();
        let moved = off_the_half_beat(&late, &beats, &[]).expect("all between");
        assert!((moved.anchors()[0].time_s - 0.1).abs() < 1e-9);
        let early = TempoMap::constant(120.0, 0.1).unwrap();
        let later: Vec<f64> = beats.iter().map(|b| b + 0.25).collect();
        let moved = off_the_half_beat(&early, &later, &[]).expect("all between");
        assert!((moved.anchors()[0].time_s - 0.35).abs() < 1e-9);
        assert_eq!(off_the_half_beat(&early, &beats, &[]), None, "on them");
        // The model counts twice as fast: as many on the beats as between.
        let both = [beats.clone(), later.clone()].concat();
        assert_eq!(off_the_half_beat(&early, &both, &[]), None);
        assert_eq!(
            off_the_half_beat(&early, &later[..10], &[]),
            None,
            "too few"
        );
        let pin = |time_s, beat| Anchor { time_s, beat };
        let map = TempoMap::new(vec![pin(0.1, 0), pin(16.1, 32), pin(31.1, 64)], 120.0).unwrap();
        let between: Vec<f64> = (0..60).map(|k| map.time_of(f64::from(k) + 0.5)).collect();
        let moved = off_the_half_beat(&map, &between, &[]).expect("all between");
        let at = moved.beat_at(between[7]);
        assert!((at - at.round()).abs() < 0.02, "{at}");
    }
}
