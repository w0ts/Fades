//! The tempo analysis can take a rhythm across the beat for the beat: a
//! pattern every three quarters of a beat makes a 128 BPM track 170.67, shown
//! as 85.33. The beat model's beats tell: its tempo is then a simple ratio
//! away ([`ACROSS`]), and the grid is found again at the tempo it gives.

use fades_formats::tempo::{Beats as _, TempoMap};

use super::follow::usual_interval;
use crate::tempo::{self, BpmRange};

/// The tempos a rhythm across the beat gives, as shares of the real one,
/// octaves aside (4/3 is 2/3 and 3/2 is 3/4). Halves and doubles are left
/// out: they are the same beat, shown folded.
const ACROSS: [f64; 2] = [2.0 / 3.0, 3.0 / 4.0];
/// The model's tempo is at one of them within this share of itself.
const NEAR: f64 = 0.02;
/// The model is heard when at least this share of the intervals between its
/// beats are its usual one. Measured on 865 of the User's tracks against
/// Traktor's tempos: 20 got right and none wrong; without it 21 and 4.
const STEADY: f64 = 0.5;
/// An interval is the usual one within this share of it.
const USUAL: f64 = 0.08;
/// A tempo this close (a share) to the one the analysis finds is its own.
const ITS_OWN: f64 = 0.001;
/// How many of the model's beats it takes to tell.
const MIN_BEATS: usize = 32;

/// The grid of `mono` (at the analysis rate) at the tempo the model's `beats`
/// (s) give, when `map`, a steady grid of the tempo analysis, is at a simple
/// ratio of it. `None` when its tempo is fine, the beats do not tell, or the
/// tempo is not the one the analysis finds. (That says the tempo is not the
/// analysis's, not that an equal one is: the caller leaves out the grids it
/// knows to come from elsewhere.)
pub fn at_the_models_tempo(map: &TempoMap, beats: &[f64], mono: &[f32]) -> Option<TempoMap> {
    if !map.is_constant() {
        return None;
    }
    let (range, shown) = (BpmRange::AUTOMATIC, BpmRange::AUTOMATIC_SHOWN);
    let bpm = shown.fold(real_tempo(map.bpm(), steady_tempo(beats)?)?);
    let envelopes = crate::onset::envelopes(mono);
    let found = tempo::estimate(&envelopes, range)?.folded(shown);
    if (found.bpm / map.bpm() - 1.0).abs() > ITS_OWN {
        return None;
    }
    let grid = tempo::near(&envelopes, bpm)?;
    TempoMap::constant(grid.bpm, grid.anchor_s).map(|m| m.with_helpers(map.helpers().to_vec()))
}

/// The tempo of `beats` when most of them are evenly apart.
fn steady_tempo(beats: &[f64]) -> Option<f64> {
    if beats.len() < MIN_BEATS {
        return None;
    }
    let usual = usual_interval(beats)?;
    let near: Vec<f64> = beats
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|gap| (gap / usual - 1.0).abs() <= USUAL)
        .collect();
    (near.len() as f64 >= STEADY * (beats.len() - 1) as f64)
        .then(|| 60.0 * near.len() as f64 / near.iter().sum::<f64>())
}

/// What `bpm` is once the ratio between it and the `model`'s tempo, octaves
/// aside, is taken off; `None` when there is none.
fn real_tempo(bpm: f64, model: f64) -> Option<f64> {
    let ratio = BpmRange { min: 0.6, max: 1.2 }.fold(bpm / model);
    ACROSS
        .into_iter()
        .find(|across| (ratio / across - 1.0).abs() <= NEAR)
        .map(|across| bpm / across)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onset::tests::kicks;

    fn beats(bpm: f64, count: u32) -> Vec<f64> {
        (0..count)
            .map(|k| 0.1 + f64::from(k) * 60.0 / bpm)
            .collect()
    }

    #[test]
    fn a_tempo_across_the_beat_is_told_from_the_models() {
        let real = |bpm, model| real_tempo(bpm, model).map(|b| BpmRange::AUTOMATIC_SHOWN.fold(b));
        for (found, model, bpm) in [
            (85.33, 128.1, 128.0),
            (85.33, 64.0, 128.0),
            (85.33, 256.0, 128.0),
            (133.33, 100.0, 100.0),
            (136.0, 90.7, 90.67),
            (78.5, 104.7, 104.67),
        ] {
            let got = real(found, model).unwrap_or_else(|| panic!("{found} against {model}"));
            assert!((got - bpm).abs() < 0.05, "{found} against {model}: {got}");
        }
        for (found, model) in [(128.0, 128.3), (87.0, 174.0), (140.0, 70.0), (128.0, 110.0)] {
            assert_eq!(real(found, model), None, "{found} against {model}");
        }
    }

    /// A kick on the beats of 128 BPM from 0.1 s on, and louder hits every
    /// three quarters of a beat: the tempo analysis takes those for the beat.
    fn across_the_beat() -> Vec<f32> {
        let loud = kicks(&beats(128.0 * 4.0 / 3.0, 155), 57.0);
        let beat = kicks(&beats(128.0, 118), 57.0);
        loud.iter().zip(beat).map(|(l, b)| l + 0.5 * b).collect()
    }

    fn analysed(mono: &[f32]) -> TempoMap {
        let grid = tempo::estimate(&crate::onset::envelopes(mono), BpmRange::AUTOMATIC)
            .unwrap()
            .folded(BpmRange::AUTOMATIC_SHOWN);
        TempoMap::constant(grid.bpm, grid.anchor_s).unwrap()
    }

    #[test]
    fn the_grid_is_found_again_at_the_models_tempo() {
        let mono = across_the_beat();
        let wrong = analysed(&mono);
        assert!((wrong.bpm() - 85.33).abs() < 0.05, "{}", wrong.bpm());
        let right = at_the_models_tempo(&wrong, &beats(128.0, 118), &mono).expect("off");
        assert!((right.bpm() - 128.0).abs() < 0.05, "{}", right.bpm());
        let beat = 60.0 / 128.0;
        let off = (right.first_bar_s() - 0.1).rem_euclid(beat);
        assert!(off.min(beat - off) < 0.01, "on the kicks: {off}");
        let again = at_the_models_tempo(&right, &beats(128.0, 118), &mono);
        assert_eq!(again, None, "once");
    }

    #[test]
    fn beats_that_do_not_tell_leave_the_grid() {
        let mono = across_the_beat();
        let wrong = analysed(&mono);
        let few = beats(128.0, 20);
        assert_eq!(at_the_models_tempo(&wrong, &few, &mono), None, "few");
        // Gaps of one, two, three and four fifths in turn: no usual one.
        let mut at = 0.0;
        let uneven: Vec<f64> = (0..120)
            .map(|k| {
                at += 0.2 * f64::from(1 + k % 4);
                at
            })
            .collect();
        assert_eq!(at_the_models_tempo(&wrong, &uneven, &mono), None, "uneven");
    }

    #[test]
    fn a_tempo_the_analysis_does_not_find_stays() {
        let mono = across_the_beat();
        // A simple ratio from the model's too, but not what the analysis finds.
        let theirs = TempoMap::constant(96.0, 0.1).unwrap();
        assert!(real_tempo(96.0, 128.0).is_some());
        let beats = beats(128.0, 118);
        assert_eq!(at_the_models_tempo(&theirs, &beats, &mono), None);
    }
}
