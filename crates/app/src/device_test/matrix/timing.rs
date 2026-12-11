//! How long a scenario is given, and the time the page promises before the
//! test starts. Pure: the runner reads the durations from here, so a test can
//! inject small ones.

use std::time::Duration;

use fades_capability::StemMode;

/// The stem bench of the Best model: its load and its warm and scored
/// windows (4 of them), on a typical device.
const BENCH_BEST_S: f32 = 15.0;
/// The Fast model's bench: a smaller model, half the hop, 4 windows.
const BENCH_FAST_S: f32 = 8.0;
/// Loading the model in use again, when the Fast one was benched after it
/// (one model is resident at a time).
const BENCH_RELOAD_S: f32 = 7.0;
/// The stem bench of both models, on a typical device.
const BENCH_TYPICAL_S: f32 = BENCH_BEST_S + BENCH_FAST_S + BENCH_RELOAD_S;
/// The scenarios a typical device runs: the dearest one that passes settles
/// the cheaper ones, and a device that does not pass it walks down the
/// frontier: a couple in each stem mode.
const TYPICAL_PER_MODE: f32 = 2.0;

/// The durations of one scenario run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// Before counting, with no live separation.
    pub settle: Duration,
    /// Before counting, with live separation (the first window loads).
    pub settle_live: Duration,
    /// Counted, with no live separation.
    pub count: Duration,
    /// Counted at least this long with live separation.
    pub count_live_min: Duration,
    /// And at least this many hops of the model.
    pub live_hops: u32,
    /// Seconds of material the decks play, where it is fixed (tests); none:
    /// by the memory there is.
    pub material_s: Option<u32>,
}

impl Timing {
    /// What a real run uses.
    pub const REAL: Self = Self {
        settle: Duration::from_secs(1),
        settle_live: Duration::from_secs(2),
        count: Duration::from_secs(8),
        count_live_min: Duration::from_secs(24),
        live_hops: 3,
        material_s: None,
    };

    /// Tiny durations for tests that really render.
    #[cfg(test)]
    pub const QUICK: Self = Self {
        settle: Duration::from_millis(20),
        settle_live: Duration::from_millis(20),
        count: Duration::from_millis(60),
        count_live_min: Duration::from_millis(60),
        live_hops: 0,
        material_s: Some(2),
    };

    pub fn settle_for(&self, stems: StemMode) -> Duration {
        match stems {
            StemMode::Realtime => self.settle_live,
            _ => self.settle,
        }
    }

    /// The counted time: live separation counts at least `live_hops` hops.
    pub fn count_for(&self, stems: StemMode, hop_s: f32) -> Duration {
        match stems {
            StemMode::Realtime => self
                .count_live_min
                .max(Duration::from_secs_f32(hop_s * self.live_hops as f32)),
            _ => self.count,
        }
    }

    /// Settle and count together.
    pub fn run_for(&self, stems: StemMode, hop_s: f32) -> Duration {
        self.settle_for(stems) + self.count_for(stems, hop_s)
    }

    /// The seconds of material the decks of a live run counted for `count`
    /// need: the run and two hops of lead, so no track ends under it.
    pub fn live_material_for(&self, count: Duration, hop_s: f32) -> u32 {
        let secs = (self.settle_live + count).as_secs_f32() + 2.0 * hop_s;
        secs.ceil() as u32
    }

    /// The time the page promises, in seconds: the bench and a typical walk
    /// of the grid (the plain scenarios only when stems are off).
    pub fn typical_secs(&self, with_stems: bool, hop_s: f32) -> u32 {
        let each = |mode| self.run_for(mode, hop_s).as_secs_f32() * TYPICAL_PER_MODE;
        let mut total = each(StemMode::None);
        if with_stems {
            total += BENCH_TYPICAL_S + each(StemMode::Offline) + each(StemMode::Realtime);
        }
        total.ceil() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_scenario_counts_at_least_three_hops_and_about_24_seconds() {
        let t = Timing::REAL;
        assert_eq!(t.count_for(StemMode::None, 7.8), Duration::from_secs(8));
        assert_eq!(t.count_for(StemMode::Offline, 7.8), Duration::from_secs(8));
        // Three hops of the long model are 23.4 s: the 24 s floor holds.
        assert_eq!(
            t.count_for(StemMode::Realtime, 7.8),
            Duration::from_secs(24)
        );
        // A longer hop is counted for three of them.
        assert_eq!(
            t.count_for(StemMode::Realtime, 10.0),
            Duration::from_secs(30)
        );
        assert_eq!(t.settle_for(StemMode::Realtime), Duration::from_secs(2));
        assert_eq!(t.settle_for(StemMode::None), Duration::from_secs(1));
    }

    #[test]
    fn the_material_of_a_live_run_outlasts_it_by_two_hops() {
        let t = Timing::REAL;
        // 2 + 24 + 2 x 7.8.
        let count = t.count_for(StemMode::Realtime, 7.8);
        assert_eq!(t.live_material_for(count, 7.8), 42);
        // The long row: 2 + 301 + 2 x 2.9.
        assert_eq!(t.live_material_for(Duration::from_secs(301), 2.9), 309);
    }

    #[test]
    fn the_page_promises_about_two_minutes_and_less_without_stems() {
        let t = Timing::REAL;
        let with = t.typical_secs(true, 7.8);
        // 18 + 18 + 52 + the bench of both models (30), about 20 s more than
        // with the one model.
        assert!((105..=150).contains(&with), "{with}");
        assert_eq!(with, 118);
        let without = t.typical_secs(false, 7.8);
        assert_eq!(without, 18);
        assert!(without < with);
    }
}
