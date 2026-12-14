//! How far the next cue is (or the track's end, with no cue ahead): in
//! beats on the grid, and in seconds at the current tempo; and when that
//! readout turns red.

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

/// The distance to the first of `cues_s` after `position_s`, the track's
/// end (`duration_s`) counting as the last cue: with no cue ahead, the
/// distance to the end; none once there.
pub fn to_next_or_end(
    cues_s: impl IntoIterator<Item = f64>,
    duration_s: f64,
    position_s: f64,
    grid: Option<&Grid>,
    tempo: f64,
) -> Option<Distance> {
    let ahead = cues_s.into_iter().chain(std::iter::once(duration_s));
    distance(ahead, position_s, grid, tempo)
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

/// The bars left under which the readout turns red, by default.
pub const DEFAULT_WARNING_BARS: u32 = 8;

/// The warnings the user picks from, in bars; 0 is off.
pub const WARNING_CHOICES_BARS: [u32; 5] = [0, 4, 8, 16, 32];

/// A stored warning as one of the choices: 0 is off; any other number of
/// bars gets the nearest choice (a tie takes the longer, past 32 is 32).
pub fn snap_warning_bars(bars: u32) -> u32 {
    if bars == 0 {
        return 0;
    }
    WARNING_CHOICES_BARS[1..]
        .iter()
        .copied()
        .min_by(|&a, &b| a.abs_diff(bars).cmp(&b.abs_diff(bars)).then(b.cmp(&a)))
        .unwrap_or(DEFAULT_WARNING_BARS)
}

/// The name of a warning choice.
pub fn warning_label(bars: u32) -> &'static str {
    match snap_warning_bars(bars) {
        0 => "Off",
        4 => "4 bars",
        8 => "8 bars",
        16 => "16 bars",
        _ => "32 bars",
    }
}

/// Whether the readout shows in red: the bars left are `limit_bars` or
/// fewer. Never with the warning off, nor without a grid (time alone).
pub fn warning(d: Distance, limit_bars: u32) -> bool {
    limit_bars > 0 && d.beats.is_some_and(|b| bars(b) <= f64::from(limit_bars))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn with_no_cue_ahead_the_track_s_end_counts() {
        let g = grid(120.0);
        let d = to_next_or_end([1.0], 60.0, 28.0, Some(&g), 1.0).unwrap();
        assert_eq!(d.beats, Some(64.0));
        assert!((d.seconds - 32.0).abs() < 1e-9);
        assert_eq!(text(d), "16 bars (00:32)");
        let none = to_next_or_end([], 60.0, 28.0, None, 2.0).unwrap();
        assert!((none.seconds - 16.0).abs() < 1e-9);
        assert_eq!(text(none), "› 00:16");
        assert_eq!(to_next_or_end([], 60.0, 60.0, Some(&g), 1.0), None);
    }

    #[test]
    fn a_cue_ahead_counts_before_the_end() {
        let g = grid(120.0);
        let d = to_next_or_end([30.0], 60.0, 28.0, Some(&g), 1.0).unwrap();
        assert_eq!(d.beats, Some(4.0));
    }

    fn at_bars(n: f64) -> Distance {
        Distance {
            beats: Some(n * 4.0),
            seconds: n * 2.0,
        }
    }

    #[test]
    fn the_readout_turns_red_at_the_limit_and_under() {
        assert!(warning(at_bars(8.0), 8));
        assert!(warning(at_bars(1.0), 8));
        assert!(!warning(at_bars(9.0), 8));
        let part = Distance {
            beats: Some(33.0),
            seconds: 16.0,
        };
        assert!(!warning(part, 8), "8 bars and a beat shows 9");
        assert!(warning(at_bars(16.0), 16));
    }

    #[test]
    fn no_red_with_the_warning_off_or_without_a_grid() {
        assert!(!warning(at_bars(1.0), 0));
        let time_only = Distance {
            beats: None,
            seconds: 1.0,
        };
        assert!(!warning(time_only, 32));
    }

    #[test]
    fn a_stored_warning_snaps_to_a_choice() {
        for (stored, snapped) in [
            (0, 0),
            (1, 4),
            (4, 4),
            (6, 8),
            (7, 8),
            (8, 8),
            (12, 16),
            (20, 16),
            (24, 32),
            (1000, 32),
        ] {
            assert_eq!(snap_warning_bars(stored), snapped, "{stored}");
        }
        for choice in WARNING_CHOICES_BARS {
            assert_eq!(snap_warning_bars(choice), choice);
        }
        assert_eq!(snap_warning_bars(DEFAULT_WARNING_BARS), 8);
        assert_eq!(warning_label(0), "Off");
        assert_eq!(warning_label(8), "8 bars");
        assert_eq!(warning_label(1000), "32 bars");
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
