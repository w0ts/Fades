//! The counted beats moved onto the onsets the analysis hears: the model
//! gives beats about 20 ms apart and a little late, the onset curve is
//! finer. Each beat goes to the grid line of the onset it snaps to
//! ([`crate::refit::snap`]); a beat without one is moved by the median
//! move of the others, so all beats keep one timing.

use crate::refit::snap;

/// The beats at `beats` (s) on the onsets of `novelty`
/// ([`crate::tempo::novelty`]), and the share of them that found an onset.
pub fn on_onsets(beats: &[f64], novelty: &[f32]) -> (Vec<f64>, f64) {
    let snapped: Vec<Option<f64>> = beats.iter().map(|&t| snap(novelty, t)).collect();
    let mut moves: Vec<f64> = beats
        .iter()
        .zip(&snapped)
        .filter_map(|(b, s)| s.map(|t| t - b))
        .collect();
    if moves.is_empty() {
        return (beats.to_vec(), 0.0);
    }
    let share = moves.len() as f64 / beats.len() as f64;
    moves.sort_by(f64::total_cmp);
    let usual = moves[moves.len() / 2];
    let moved = beats
        .iter()
        .zip(&snapped)
        .map(|(b, s)| s.unwrap_or(b + usual))
        .collect();
    (moved, share)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onset::Envelopes;
    use crate::tempo::GRID_LEAD_S;

    #[test]
    fn beats_move_onto_onsets_and_the_rest_by_the_usual_move() {
        // Onsets every 0.5 s from 1 s, none at 3 s.
        let mut novelty = vec![0.0f32; 2000];
        let onsets: Vec<f64> = (0..8).map(|k| 1.0 + 0.5 * f64::from(k)).collect();
        for (_, &t) in onsets.iter().enumerate().filter(|&(k, _)| k != 4) {
            let i = Envelopes::index_of(t).round() as usize;
            novelty[i] = 1.0;
            novelty[i - 1] = 0.5;
            novelty[i + 1] = 0.5;
        }
        // The model hears each 15 ms late.
        let beats: Vec<f64> = onsets.iter().map(|t| t + 0.015).collect();
        let (moved, share) = on_onsets(&beats, &novelty);
        assert!((share - 7.0 / 8.0).abs() < 1e-12);
        for (m, &t) in moved.iter().zip(&onsets) {
            let grid_line = Envelopes::time_of(Envelopes::index_of(t).round()) - GRID_LEAD_S;
            assert!((m - grid_line).abs() < 0.004, "{m:?} vs {t}");
        }
    }

    #[test]
    fn without_onsets_the_beats_stay() {
        assert_eq!(on_onsets(&[1.0], &[0.0; 500]), (vec![1.0], 0.0));
    }
}
