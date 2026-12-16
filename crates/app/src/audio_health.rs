//! The status bar's audio figures: the load, calmed down so it can be read,
//! and the dropouts since the User last cleared them. The engine's own
//! counters and the log keep counting; only what is shown starts again.

use std::time::{Duration, Instant};

use fades_engine::StatsSnapshot;

/// How long the load shown takes to follow a change most of the way.
const FOLLOW: Duration = Duration::from_secs(1);
/// How often the number shown may change.
const STEP: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
pub(crate) struct AudioHealth {
    /// The load followed, in thousandths, and when it was last read.
    load: Option<(f64, Instant)>,
    /// The load shown, in per cent, and since when.
    shown: Option<(u64, Instant)>,
    /// The engine's counters when they were last cleared.
    cleared: Dropouts,
}

/// The dropouts counted: by the device, and blocks that took too long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Dropouts {
    pub xruns: u64,
    pub overruns: u64,
}

impl Dropouts {
    fn of(stats: &StatsSnapshot) -> Self {
        Self {
            xruns: stats.xruns,
            overruns: stats.overruns,
        }
    }

    pub(crate) fn none(self) -> bool {
        self == Self::default()
    }
}

impl AudioHealth {
    /// The load to show, in whole per cent.
    pub(crate) fn load(&mut self, stats: &StatsSnapshot, now: Instant) -> u64 {
        let read = stats.load_permille as f64;
        let load = self.load.map_or(read, |(load, at)| {
            let passed = now.saturating_duration_since(at).as_secs_f64();
            read + (load - read) * (-passed / FOLLOW.as_secs_f64()).exp()
        });
        self.load = Some((load, now));
        match self.shown {
            Some((shown, at)) if now.saturating_duration_since(at) < STEP => shown,
            _ => {
                let shown = (load / 10.0).round() as u64;
                self.shown = Some((shown, now));
                shown
            }
        }
    }

    /// The dropouts since the last clearing. Counters that went down belong
    /// to a new engine, which counts from zero.
    pub(crate) fn dropouts(&mut self, stats: &StatsSnapshot) -> Dropouts {
        let now = Dropouts::of(stats);
        if now.xruns < self.cleared.xruns || now.overruns < self.cleared.overruns {
            self.cleared = Dropouts::default();
        }
        Dropouts {
            xruns: now.xruns - self.cleared.xruns,
            overruns: now.overruns - self.cleared.overruns,
        }
    }

    /// Shows no dropouts until the next one.
    pub(crate) fn clear(&mut self, stats: &StatsSnapshot) {
        self.cleared = Dropouts::of(stats);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(load_permille: u64, xruns: u64, overruns: u64) -> StatsSnapshot {
        StatsSnapshot {
            load_permille,
            xruns,
            overruns,
            ..StatsSnapshot::default()
        }
    }

    #[test]
    fn the_load_follows_calmly_and_changes_twice_a_second_at_most() {
        let mut health = AudioHealth::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(health.load(&stats(134, 0, 0), at(0)), 13);
        // One slow block does not jump, and the number holds for a while.
        assert_eq!(health.load(&stats(900, 0, 0), at(16)), 13);
        assert_eq!(health.load(&stats(134, 0, 0), at(32)), 13);
        let later = health.load(&stats(134, 0, 0), at(600));
        assert!((13..=15).contains(&later), "{later}");
        // A lasting change is followed.
        let mut last = 0;
        for n in 0..300 {
            last = health.load(&stats(500, 0, 0), at(700 + 16 * n));
        }
        assert!((49..=50).contains(&last), "{last}");
    }

    #[test]
    fn clearing_hides_the_dropouts_until_the_next_one() {
        let mut health = AudioHealth::default();
        let seen = health.dropouts(&stats(0, 1, 2));
        assert_eq!((seen.xruns, seen.overruns), (1, 2));
        assert!(!seen.none());
        health.clear(&stats(0, 1, 2));
        assert!(health.dropouts(&stats(0, 1, 2)).none());
        let next = health.dropouts(&stats(0, 1, 3));
        assert_eq!((next.xruns, next.overruns), (0, 1));
        // The sound started again: its counters are new.
        let fresh = health.dropouts(&stats(0, 1, 0));
        assert_eq!((fresh.xruns, fresh.overruns), (1, 0));
    }
}
