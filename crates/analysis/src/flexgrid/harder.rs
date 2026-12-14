//! "Analyse harder": the beat model run on a track's stems (drums and
//! bass together, and the drums alone) instead of the whole mix. Each
//! gives a grid by the usual rule ([`super::analyse`]), and a grid is
//! taken only when it counts the same beat as the grid the track has and
//! sits clearly tighter on the mix's onsets ([`adopt`]); otherwise the
//! track keeps its grid.

use fades_formats::tempo::TempoMap;

use super::{Flux, spread};
use crate::beats::Detected;
use crate::tempo::BpmRange;

/// A stem grid is taken when its spread on the mix's onsets is at least
/// this much lower than the track's grid's, s.
pub const TIGHTER_S: f64 = 0.005;
/// Grids whose main tempos are within this share of each other count the
/// same beat.
const SAME_LEVEL: f64 = 0.03;

/// A grid found on a stem, with its spread on the mix's onsets.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub map: TempoMap,
    pub spread_s: Option<f64>,
}

/// The candidate the track takes, if any: of those at the beat level of
/// `today` (main tempo over `end_s`) and at least [`TIGHTER_S`] tighter
/// than `today_spread_s`, the tightest. Without a spread for the track's
/// grid nothing shows a candidate is tighter: none is taken.
pub fn adopt(
    today: &TempoMap,
    today_spread_s: Option<f64>,
    candidates: Vec<Candidate>,
    end_s: f64,
) -> Option<TempoMap> {
    let baseline = today_spread_s?;
    let level = today.main_bpm(end_s);
    candidates
        .into_iter()
        .filter(|c| (c.map.main_bpm(end_s) / level - 1.0).abs() <= SAME_LEVEL)
        .filter_map(|c| Some((c.spread_s?, c.map)))
        .filter(|(s, _)| *s <= baseline - TIGHTER_S)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, map)| map)
}

/// The grid "Analyse harder" gives the track whose mix (mono at the
/// analysis rate) is `mix` and whose grid is `today`, from the beats the
/// model `found` in each stem input; `None`: it keeps its grid.
pub fn harder(mix: &[f32], found: &[Detected], today: &TempoMap) -> Option<TempoMap> {
    let flux = Flux::new(&crate::onset::envelopes(mix));
    let curve = flux.curve();
    let end_s = mix.len() as f64 / f64::from(crate::signal::ANALYSIS_RATE);
    let candidates = found
        .iter()
        .filter_map(|f| super::analyse(f, mix, Some(today), BpmRange::AUTOMATIC_SHOWN).ok())
        .map(|choice| Candidate {
            spread_s: spread(&choice.map, &curve),
            map: choice.map,
        })
        .collect();
    adopt(today, spread(today, &curve), candidates, end_s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(bpm: f64, spread_s: Option<f64>) -> Candidate {
        Candidate {
            map: TempoMap::constant(bpm, 0.1).unwrap(),
            spread_s,
        }
    }

    #[test]
    fn the_tightest_stem_grid_at_the_same_beat_is_taken_when_clearly_tighter() {
        let today = TempoMap::constant(151.0, 0.0).unwrap();
        let taken = adopt(
            &today,
            Some(0.0589),
            vec![
                candidate(151.0, Some(0.0456)),
                candidate(150.9, Some(0.0386)),
            ],
            400.0,
        );
        assert_eq!(taken, Some(TempoMap::constant(150.9, 0.1).unwrap()));
    }

    #[test]
    fn a_grid_at_another_beat_level_or_not_tighter_enough_is_left() {
        let today = TempoMap::constant(140.0, 0.0).unwrap();
        let other_level = candidate(105.0, Some(0.0127));
        let barely = candidate(140.0, Some(0.0560));
        let unmeasured = candidate(140.0, None);
        assert_eq!(
            adopt(
                &today,
                Some(0.0592),
                vec![other_level, barely, unmeasured],
                300.0
            ),
            None
        );
    }

    #[test]
    fn without_a_spread_for_the_track_s_grid_nothing_is_taken() {
        let today = TempoMap::constant(120.0, 0.0).unwrap();
        assert_eq!(
            adopt(&today, None, vec![candidate(120.0, Some(0.001))], 300.0),
            None
        );
    }
}
