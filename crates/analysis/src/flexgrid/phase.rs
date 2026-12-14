//! The beat the track's grid sits on stays: a grid from the beat model
//! that counts the same beats as the grid the track has, but sits a share
//! of a beat away from it all along (the model can lock onto a strong
//! off-beat, as on a band whose accents fall just before the beat), is
//! moved onto the track's beat when the track's beats sit on the onsets
//! at least as well as the model's. Its tempo changes and bar one stay. Where
//! the track's beats miss the onsets the model's do hit, the model's stay.

use fades_formats::tempo::{Anchor, Beats as _, TempoMap};

use super::Curve;

/// A model grid further than this share of a beat from the track's grid,
/// all along, is moved onto it.
pub const PHASE_KEEP: f64 = 0.1;
/// Beats closer than this share in length count the same beat.
const SAME_LENGTH: f64 = 0.03;
/// How steadily the gap holds over the track for it to count (the length
/// of the mean of the gaps as unit vectors, 0 to 1): a grid that drifts
/// across the track's has no one gap.
const STEADY_GAP: f64 = 0.7;
/// Beats both grids count it takes to tell.
const MIN_BEATS: usize = 16;
/// The track's beats keep their place when they meet this share of the
/// onset strength the model's beats meet: at least as strong. A half-beat
/// gap where the model's beats meet the stronger onsets is the model
/// putting right a grid on the off-beats.
pub const ONSETS_KEPT: f64 = 1.0;
/// How far from a beat its onset is looked for, s.
const REACH_S: f64 = 0.02;

/// The strongest point of `curve` within [`REACH_S`] of `t_s`.
fn onset_near(curve: &Curve, t_s: f64) -> f64 {
    let from = ((t_s - REACH_S - curve.start_s) * curve.rate)
        .floor()
        .max(0.0) as usize;
    let to = ((t_s + REACH_S - curve.start_s) * curve.rate)
        .ceil()
        .max(0.0) as usize;
    curve
        .values
        .get(from..=to.min(curve.values.len().saturating_sub(1)))
        .unwrap_or_default()
        .iter()
        .fold(0.0, |m, &v| m.max(f64::from(v)))
}

/// The mean onset strength at the beats of `grid` up to `end_s`.
pub fn onset_strength(grid: &TempoMap, curve: &Curve, end_s: f64) -> f64 {
    let (sum, n) = grid
        .beats_in(0.0, end_s)
        .fold((0.0, 0usize), |(s, n), (t, _)| {
            (s + onset_near(curve, t), n + 1)
        });
    if n == 0 { 0.0 } else { sum / n as f64 }
}

/// The share of a beat (−0.5 to 0.5) the beats of `map` must move to sit
/// on those of `today`, where both count the same beat up to `end_s`;
/// `None` when they count other beats or the gap does not hold.
pub fn phase_gap(map: &TempoMap, today: &TempoMap, end_s: f64) -> Option<f64> {
    let gaps: Vec<f64> = today
        .beats_in(0.0, end_s)
        .map(|(t, _)| t)
        .filter(|&t| (map.period_at(t) / today.period_at(t) - 1.0).abs() <= SAME_LENGTH)
        .map(|t| map.beat_at(t).rem_euclid(1.0))
        .collect();
    if gaps.len() < MIN_BEATS {
        return None;
    }
    let (sin, cos) = gaps.iter().fold((0.0, 0.0), |(s, c), g| {
        let a = std::f64::consts::TAU * g;
        (s + a.sin(), c + a.cos())
    });
    let n = gaps.len() as f64;
    let steady = (sin * sin + cos * cos).sqrt() / n;
    (steady >= STEADY_GAP).then(|| sin.atan2(cos) / std::f64::consts::TAU)
}

/// `map` moved onto the beat of `today` when it sits more than
/// [`PHASE_KEEP`] of a beat away from it ([`phase_gap`]) and today's beats
/// meet [`ONSETS_KEPT`] of the onsets of `curve` that the model's meet;
/// with how much it moved (a share of a beat).
pub fn in_phase_with(
    map: &TempoMap,
    today: &TempoMap,
    curve: &Curve,
    end_s: f64,
) -> Option<(TempoMap, f64)> {
    let gap = phase_gap(map, today, end_s)?;
    let kept =
        onset_strength(today, curve, end_s) >= ONSETS_KEPT * onset_strength(map, curve, end_s);
    if gap.abs() <= PHASE_KEEP || !kept {
        return None;
    }
    let anchors = map
        .anchors()
        .iter()
        .map(|a| Anchor {
            time_s: map.time_of(a.beat as f64 + gap),
            beat: a.beat,
        })
        .collect();
    let moved = TempoMap::new(anchors, map.bpm())?.with_helpers(map.helpers().to_vec());
    Some((moved, gap))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(time_s: f64, beat: i64) -> Anchor {
        Anchor { time_s, beat }
    }

    const RATE: f64 = 200.0;

    /// An onset curve with a peak on each beat of `grid`.
    fn peaks_on(grid: &TempoMap, end_s: f64) -> Vec<f32> {
        let mut v = vec![0.0; (end_s * RATE) as usize + 1];
        for (t, _) in grid.beats_in(0.0, end_s) {
            if let Some(x) = v.get_mut((t * RATE).round() as usize) {
                *x = 1.0;
            }
        }
        v
    }

    fn curve(values: &[f32]) -> Curve<'_> {
        Curve {
            values,
            start_s: 0.0,
            rate: RATE,
        }
    }

    #[test]
    fn a_grid_a_quarter_beat_off_the_track_s_moves_onto_it_and_keeps_its_tempo_changes() {
        let today = TempoMap::constant(89.1, 0.11).unwrap();
        let beat = 60.0 / 89.1;
        // The model's grid: 0.75 of a beat after today's, a slight change
        // of tempo half way.
        let off = 0.11 + 0.75 * beat;
        let model = TempoMap::new(
            vec![
                pin(off, 0),
                pin(off + 200.0 * beat, 200),
                pin(off + 400.0 * beat * 0.9995, 400),
            ],
            89.1,
        )
        .unwrap();
        let on_today = peaks_on(&today, 280.0);
        let gap = phase_gap(&model, &today, 280.0).unwrap();
        // A quarter of a beat in the first half, a little more as the
        // second runs ahead.
        assert!(gap > 0.25 && gap < 0.35, "{gap}");
        let (moved, by) = in_phase_with(&model, &today, &curve(&on_today), 280.0).unwrap();
        assert!((by - gap).abs() < 1e-12);
        for t in [5.0, 100.0] {
            let off_beat = moved.beat_at(today.time_of(today.beat_at(t).round()));
            let rest = off_beat - off_beat.round();
            assert!(rest.abs() < 0.1, "{t}: {rest}");
        }
        for t in [5.0, 100.0, 250.0] {
            let same = (moved.period_at(t) - model.period_at(t)).abs() < 1e-3;
            assert!(same, "the tempo stays at {t}");
        }
        assert_eq!(moved.anchors().len(), model.anchors().len());
        // Where the onsets fall on the model's beats, it stays.
        let on_model = peaks_on(&model, 280.0);
        assert!(in_phase_with(&model, &today, &curve(&on_model), 280.0).is_none());
    }

    #[test]
    fn a_grid_on_the_track_s_beat_or_at_another_level_stays() {
        let today = TempoMap::constant(120.0, 0.2).unwrap();
        let near = TempoMap::constant(120.0, 0.23).unwrap();
        let onsets = peaks_on(&today, 200.0);
        assert!(
            in_phase_with(&near, &today, &curve(&onsets), 200.0).is_none(),
            "6 % of a beat"
        );
        let half = TempoMap::constant(60.0, 0.7).unwrap();
        assert_eq!(phase_gap(&half, &today, 200.0), None, "another beat level");
        // Drifting across the track's grid: no one gap.
        let drifting = TempoMap::constant(120.5, 0.2).unwrap();
        assert_eq!(phase_gap(&drifting, &today, 200.0), None);
    }
}
