//! How far the next cue is: in beats on the grid, and in seconds at the
//! current tempo.

use fades_engine::Grid;

/// Cues this close after the playhead count as reached.
const REACHED_S: f64 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Distance {
    /// Whole beats left, rounded up; none without a grid.
    pub beats: Option<f64>,
    /// Seconds left at the current tempo.
    pub seconds: f64,
}

/// The distance from `position_s` to the first of `cues_s` after it.
pub fn distance(
    cues_s: impl IntoIterator<Item = f64>,
    position_s: f64,
    grid: Option<&Grid>,
    tempo: f64,
) -> Option<Distance> {
    let next = cues_s
        .into_iter()
        .filter(|&c| c > position_s + REACHED_S)
        .min_by(f64::total_cmp)?;
    let beats = grid.map(|g| (g.beat_at(next) - g.beat_at(position_s)).ceil().max(0.0));
    Some(Distance {
        beats,
        seconds: (next - position_s) / tempo.max(0.05),
    })
}

/// Beats in a bar, for the bars left.
const BEATS_PER_BAR: f64 = 4.0;

/// Whole bars left for `beats` beats, rounded up, at least one.
pub fn bars(beats: f64) -> f64 {
    (beats / BEATS_PER_BAR - 1e-6).ceil().max(1.0)
}

/// The distance as the deck shows it: the bars left with the time in
/// brackets, `4 bars (00:07)`; the time alone without a grid.
pub fn text(d: Distance) -> String {
    let clock = crate::deck_view::clock(d.seconds);
    d.beats.map_or_else(
        || format!("› {clock}"),
        |b| match bars(b) {
            n if n <= 1.0 => format!("1 bar ({clock})"),
            n => format!("{n:.0} bars ({clock})"),
        },
    )
}

/// The distance to the track's end as the deck shows it: `END 64b`, the
/// time without a grid, `END` alone once there.
pub fn end_text(d: Option<Distance>) -> String {
    match d {
        Some(Distance { beats: Some(b), .. }) => format!("END {b:.0}b"),
        Some(d) => format!("END {}", crate::deck_view::clock(d.seconds)),
        None => "END".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_shows_in_beats_or_in_time() {
        let g = grid(120.0);
        assert_eq!(end_text(distance([60.0], 28.0, Some(&g), 1.0)), "END 64b");
        assert_eq!(end_text(distance([60.0], 28.0, None, 1.0)), "END 00:32");
        assert_eq!(end_text(distance([60.0], 60.0, Some(&g), 1.0)), "END");
    }

    fn grid(bpm: f64) -> Grid {
        Grid::new(bpm, 0.0)
    }

    #[test]
    fn the_first_cue_ahead_counts() {
        let g = grid(120.0);
        let d = distance([1.0, 8.0, 4.0], 2.0, Some(&g), 1.0).unwrap();
        assert_eq!(d.beats, Some(4.0));
        assert!((d.seconds - 2.0).abs() < 1e-9);
        assert_eq!(distance([1.0], 2.0, Some(&g), 1.0), None, "all behind");
        assert_eq!(distance([], 2.0, Some(&g), 1.0), None);
    }

    #[test]
    fn a_cue_just_reached_is_behind_and_part_beats_round_up() {
        let g = grid(120.0);
        let d = distance([2.005, 3.2], 2.0, Some(&g), 1.0).unwrap();
        assert_eq!(d.beats, Some(3.0), "2.4 beats left shows 3");
    }

    #[test]
    fn time_follows_the_tempo() {
        let d = distance([10.0], 0.0, None, 2.0).unwrap();
        assert!((d.seconds - 5.0).abs() < 1e-9);
        assert_eq!(d.beats, None);
        assert_eq!(text(d), "› 00:05");
        let with_beats = Distance {
            beats: Some(16.0),
            seconds: 7.9,
        };
        assert_eq!(text(with_beats), "4 bars (00:07)");
    }

    #[test]
    fn bars_round_up_and_one_is_singular() {
        assert_eq!(bars(16.0), 4.0);
        assert_eq!(bars(17.0), 5.0);
        assert_eq!(bars(1.0), 1.0);
        let one = Distance {
            beats: Some(3.0),
            seconds: 1.5,
        };
        assert_eq!(text(one), "1 bar (00:01)");
    }
}
