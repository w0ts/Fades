//! The spacing of the realtime windows: their normal overlap (a quarter of
//! a window), or an eighth while the separator can hardly keep up, so the
//! same stretch of the decks' tracks needs about 14 % fewer windows
//! (`fades_separate::Overlap`; the worker's side is
//! `stem_jobs::live::spacing`). The stems differ a little while the windows
//! are spaced out, and are the normal ones again once they are back.
//!
//! The rule looks at the separator's load: its recent seconds per window
//! over the seconds the decks allow a window at the normal overlap (one
//! window gives a deck a stride of its track, and the decks play through
//! their tracks at their speeds). A load of 1 just keeps up.
//! - It spaces the windows out from a load of [`REDUCE_LOAD`], or from
//!   [`LOW_LOAD`] when a deck's stems run short (under [`LOW_LEAD_S`] of
//!   playing time ahead).
//! - It goes back once the load is under [`LOW_LOAD`] and every deck has
//!   [`PACE_LEAD_S`] ahead (where pacing lets the separator rest).
//!
//! The two never hold at once, and between them the spacing stays as it is,
//! so it does not flap.

use fades_separate::Overlap;

use super::{DeckLead, PACE_LEAD_S};

/// From this load the windows are spaced out, however far ahead the decks
/// are: an iPad of the 10th generation at 0.66 s a window with four decks
/// (0.73 s allowed).
pub const REDUCE_LOAD: f64 = 0.9;

/// From this load, with a deck's stems short, the windows are spaced out
/// too; under it, and with every deck far ahead, they go back.
pub const LOW_LOAD: f64 = 0.8;

/// A deck with less than this ahead (playing time) has its stems running
/// short: where pacing gives the separator no rest at all.
pub const LOW_LEAD_S: f64 = PACE_LEAD_S / 2.0;

/// How much a new window's time weighs in the recent seconds per window
/// ([`recent_window_s`]): about the last four windows count.
const RECENT_WEIGHT: f64 = 0.25;

/// What the rule knows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margin {
    /// The least stems ahead of the decks, in playing time
    /// (`least_ahead`); `None` without decks.
    pub least_ahead_s: Option<f64>,
    /// The separator's recent seconds per window ([`recent_window_s`]);
    /// `None` before its first window.
    pub per_window_s: Option<f64>,
    /// How fast the decks still to separate use their tracks together
    /// ([`demand`]).
    pub demand: f64,
    /// Seconds of track one window gives at the normal overlap.
    pub stride_s: f64,
}

impl Margin {
    /// The separator's load at the normal overlap; `None` before its first
    /// window or when no deck needs windows.
    pub fn load(self) -> Option<f64> {
        let per_window = self.per_window_s?;
        (self.demand > 0.0 && self.stride_s > 0.0)
            .then_some(per_window * self.demand / self.stride_s)
    }
}

/// How fast the decks still to separate use their tracks together: a deck
/// with stems to the end of its track needs none, one that does not play
/// counts as playing at 1 (it may start any moment, as for pacing).
pub fn demand(leads: &[DeckLead]) -> f64 {
    leads
        .iter()
        .filter(|l| l.ahead_s().is_finite())
        .map(|l| if l.speed > 1e-3 { l.speed } else { 1.0 })
        .sum()
}

/// The recent seconds per window after a window that took `took_s`.
pub fn recent_window_s(before: Option<f64>, took_s: f64) -> f64 {
    before.map_or(took_s, |b| b + (took_s - b) * RECENT_WEIGHT)
}

/// The spacing to use, from `now`'s.
pub fn spacing(now: Overlap, margin: Margin) -> Overlap {
    let Some(load) = margin.load() else {
        // Nothing measured yet keeps the spacing; no deck needing windows
        // brings the normal one back.
        return if margin.demand > 0.0 {
            now
        } else {
            Overlap::Normal
        };
    };
    let least = margin.least_ahead_s.unwrap_or(f64::INFINITY);
    let reduce = load >= REDUCE_LOAD || (load >= LOW_LOAD && least < LOW_LEAD_S);
    let calm = load < LOW_LOAD && least >= PACE_LEAD_S;
    match now {
        Overlap::Normal if reduce => Overlap::Reduced,
        Overlap::Reduced if calm => Overlap::Normal,
        _ => now,
    }
}

/// The log line when the spacing changes to `to`.
pub fn spacing_line(to: Overlap, margin: Margin) -> String {
    let load = margin
        .load()
        .map_or_else(|| "none".to_owned(), |l| format!("{l:.2}"));
    let least = match margin.least_ahead_s {
        Some(s) if s.is_finite() => format!("{s:.1} s"),
        Some(_) => "to the end of its track".to_owned(),
        None => "none".to_owned(),
    };
    let what = match to {
        Overlap::Reduced => "windows overlap an eighth while the separator can hardly keep up",
        Overlap::Normal => "windows overlap a quarter again",
    };
    format!("realtime stems: {what} (load {load}, least ahead {least})")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four decks at speed 1 on the short windows (2.925 s a window).
    fn four(per_window_s: f64, least_ahead_s: f64) -> Margin {
        Margin {
            least_ahead_s: Some(least_ahead_s),
            per_window_s: Some(per_window_s),
            demand: 4.0,
            stride_s: 2.925,
        }
    }

    #[test]
    fn a_throttled_ipad_with_four_decks_spaces_the_windows_out() {
        assert!((four(0.731, 20.0).load().unwrap() - 1.0).abs() < 1e-3);
        assert_eq!(spacing(Overlap::Normal, four(0.57, 20.0)), Overlap::Normal);
        assert_eq!(
            spacing(Overlap::Normal, four(0.66, 20.0)),
            Overlap::Reduced,
            "0.9 of what four decks need, however far ahead"
        );
        assert_eq!(
            spacing(Overlap::Normal, four(0.60, 3.0)),
            Overlap::Reduced,
            "0.82 with a deck running short"
        );
        assert_eq!(
            spacing(Overlap::Normal, four(0.55, 3.0)),
            Overlap::Normal,
            "a deck short after a jump, with time to spare: it catches up"
        );
    }

    #[test]
    fn the_windows_go_back_only_with_margin_on_both_counts() {
        let reduced = |m| spacing(Overlap::Reduced, m);
        assert_eq!(reduced(four(0.55, 12.0)), Overlap::Normal);
        assert_eq!(reduced(four(0.62, 12.0)), Overlap::Reduced, "load 0.85");
        assert_eq!(reduced(four(0.55, 8.0)), Overlap::Reduced, "not far ahead");
        assert_eq!(
            spacing(Overlap::Normal, four(0.62, 8.0)),
            Overlap::Normal,
            "the same margin keeps the normal spacing too: no flapping"
        );
    }

    #[test]
    fn without_decks_to_serve_or_a_measure_the_spacing_settles_safely() {
        let mut m = four(0.7, 1.0);
        m.per_window_s = None;
        assert_eq!(spacing(Overlap::Reduced, m), Overlap::Reduced, "unknown");
        assert_eq!(spacing(Overlap::Normal, m), Overlap::Normal);
        m.demand = 0.0;
        assert_eq!(
            spacing(Overlap::Reduced, m),
            Overlap::Normal,
            "nothing to do"
        );
    }

    #[test]
    fn the_demand_counts_the_decks_still_to_separate_at_their_speed() {
        let deck = |lead_s, speed, rest_s| DeckLead {
            lead_s,
            speed,
            rest_s,
        };
        let leads = [
            deck(10.0, 1.08, 200.0),
            deck(0.0, 0.0, 300.0),
            deck(50.0, 1.0, 50.0),
        ];
        assert!((demand(&leads) - 2.08).abs() < 1e-9, "the third is done");
        assert!(demand(&[]).abs() < f64::EPSILON);
    }

    #[test]
    fn the_recent_time_follows_the_last_few_windows() {
        assert!((recent_window_s(None, 0.6) - 0.6).abs() < 1e-12);
        let mut recent = Some(0.57);
        for _ in 0..8 {
            recent = Some(recent_window_s(recent, 0.75));
        }
        let r = recent.unwrap();
        assert!(r > 0.73 && r < 0.75, "{r}");
    }

    #[test]
    fn the_log_says_which_way_and_why() {
        assert_eq!(
            spacing_line(Overlap::Reduced, four(0.66, 3.04)),
            "realtime stems: windows overlap an eighth while the separator can hardly keep up (load 0.90, least ahead 3.0 s)"
        );
        let mut m = four(0.5, f64::INFINITY);
        m.per_window_s = None;
        assert_eq!(
            spacing_line(Overlap::Normal, m),
            "realtime stems: windows overlap a quarter again (load none, least ahead to the end of its track)"
        );
    }
}
