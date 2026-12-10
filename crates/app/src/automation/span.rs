//! Where the transition shows on the decks' waveforms: the plan's bars of
//! the outgoing track as seconds on its beat grid, and where the incoming
//! one comes in.

use fades_engine::Grid;

use super::plan::MixPlan;

/// A transition on the outgoing track, in its seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub start: f64,
    /// The bass swap.
    pub swap: f64,
    pub end: f64,
}

/// What a deck's waveforms show of the transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MixMark {
    /// The deck mixed out.
    Out(Span),
    /// The waiting deck: the second it comes in from.
    In(f64),
}

/// `plan` on the outgoing track of `grid`, lasting `duration_s`.
pub fn span(plan: &MixPlan, grid: &Grid, duration_s: f64) -> Span {
    let at = |bar: f64| grid.time_of(bar * 4.0).clamp(0.0, duration_s.max(0.0));
    Span {
        start: at(plan.start),
        swap: at(plan.swap),
        end: at(plan.swap + plan.tail),
    }
}

#[cfg(test)]
mod tests {
    use super::super::plan::Style;
    use super::*;

    fn plan(start: f64, swap: f64, tail: f64) -> MixPlan {
        MixPlan {
            style: Style::LongBlend,
            bars: 8,
            cue_bar: Some(0.0),
            start,
            rise_from: start,
            swap,
            tail,
            filter: false,
            why: "",
        }
    }

    #[test]
    fn the_bars_of_the_plan_become_seconds_on_the_grid() {
        // 120 BPM from 0.5 s: a bar is 2 s.
        let grid = Grid::new(120.0, 0.5);
        let s = span(&plan(16.0, 24.0, 4.0), &grid, 300.0);
        assert!((s.start - 32.5).abs() < 1e-9, "{s:?}");
        assert!((s.swap - 48.5).abs() < 1e-9, "{s:?}");
        assert!((s.end - 56.5).abs() < 1e-9, "{s:?}");
    }

    #[test]
    fn the_span_stays_inside_the_track() {
        let grid = Grid::new(120.0, 0.0);
        let s = span(&plan(-2.0, 24.0, 8.0), &grid, 50.0);
        assert!(s.start.abs() < 1e-9, "{s:?}");
        assert!((s.end - 50.0).abs() < 1e-9, "{s:?}");
    }
}
