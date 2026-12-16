//! How fast bytes move with a device, worked out from a running total read
//! now and then (the engine's counters): the speed over the last few
//! seconds, what moved since the movement began, and the time left for
//! what remains. Pure, so it is tested with made-up times.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use fades_bep::standing::Amount;

use super::overall::{Flow, Kinds};

/// The speed is the average over this long.
pub(crate) const WINDOW: Duration = Duration::from_secs(5);

/// The speed needs samples over at least this long, so a first burst does
/// not read as a huge speed.
const SHORTEST: Duration = Duration::from_millis(900);

/// After this long without a byte the movement is over: what moved since it
/// began starts again from nothing.
pub(crate) const IDLE: Duration = Duration::from_secs(20);

/// One running total (bytes received from a device, or sent to it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Meter {
    /// (when, total) over the last `WINDOW`, oldest first.
    samples: VecDeque<(Instant, u64)>,
    /// The total when the current movement began, and when a byte last moved.
    began_at: Option<u64>,
    moved: Option<Instant>,
}

impl Meter {
    /// Takes the total read at `now`. A total lower than the last one (the
    /// engine restarted) starts the meter again.
    pub fn record(&mut self, now: Instant, total: u64) {
        let last = self.samples.back().copied();
        if last.is_some_and(|(_, t)| total < t) {
            *self = Self::default();
        }
        match self.samples.back() {
            Some(&(_, before)) if total > before => {
                if self.idle(now) {
                    self.began_at = Some(before);
                }
                self.moved = Some(now);
            }
            _ => {}
        }
        self.samples.push_back((now, total));
        // Keep one sample at or before the window's start, so the window is
        // covered whole.
        while self
            .samples
            .get(1)
            .is_some_and(|&(at, _)| now.saturating_duration_since(at) >= WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// No byte has moved for `IDLE` (or ever).
    fn idle(&self, now: Instant) -> bool {
        self.moved
            .is_none_or(|at| now.saturating_duration_since(at) >= IDLE)
    }

    /// Bytes a second over the window, while bytes move; `None` when nothing
    /// moved in it or it is too short to tell.
    pub fn rate(&self) -> Option<f64> {
        let (&(first_at, first), &(last_at, last)) = (self.samples.front()?, self.samples.back()?);
        let span = last_at.saturating_duration_since(first_at);
        if last <= first || span < SHORTEST {
            return None;
        }
        Some((last - first) as f64 / span.as_secs_f64())
    }

    /// What moved over the window.
    fn recent(&self) -> u64 {
        match (self.samples.front(), self.samples.back()) {
            (Some(&(_, first)), Some(&(_, last))) => last.saturating_sub(first),
            _ => 0,
        }
    }

    /// The direction this meter counts, at `now`: `amount` is what is there
    /// and in all, `kinds` what moved since the last time.
    pub fn flow(&self, now: Instant, amount: Option<Amount>, kinds: Kinds) -> Flow {
        Flow {
            amount,
            moved: self.moved(now),
            recent: self.recent(),
            rate: self.rate().unwrap_or(0.0),
            kinds,
        }
    }

    /// What moved since the current movement began (0 while idle).
    pub fn moved(&self, now: Instant) -> u64 {
        match (self.began_at, self.samples.back()) {
            (Some(began), Some(&(_, total))) if !self.idle(now) => total.saturating_sub(began),
            _ => 0,
        }
    }
}

/// How long `remaining` bytes take at `rate` bytes a second; `None` without
/// a speed, or when it would take more than a day (no use saying it).
pub(crate) fn time_left(remaining: u64, rate: f64) -> Option<Duration> {
    if remaining == 0 || !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    let secs = remaining as f64 / rate;
    (secs <= 86_400.0).then(|| Duration::from_secs_f64(secs.ceil()))
}

/// `8_100_000` bytes a second as "8.1 MB/s".
pub(crate) fn rate_text(rate: f64) -> String {
    // Whole bytes are enough here; a negative or broken speed reads 0.
    let whole = if rate.is_finite() && rate > 0.0 {
        rate.round() as u64
    } else {
        0
    };
    format!("{}/s", crate::wifi_sync::audio::size_text(whole))
}

/// The time left in a few words: "45 s left", "2 min left", "1 h 5 min left".
pub(crate) fn left_text(left: Duration) -> String {
    let secs = left.as_secs();
    let when = match secs {
        0..60 => format!("{} s", secs.max(1)),
        60..3_600 => format!("{} min", secs.div_ceil(60)),
        _ => {
            let minutes = secs.div_ceil(60);
            format!("{} h {} min", minutes / 60, minutes % 60)
        }
    };
    format!("{when} {}", crate::i18n::tr("left"))
}

/// The share of `done` in `total` as a whole percent, never 100 before the
/// end (0 for an empty total).
pub(crate) fn percent(done: u64, total: u64) -> u64 {
    if total == 0 {
        return 0;
    }
    let whole = u128::from(done.min(total)) * 100 / u128::from(total);
    let whole = u64::try_from(whole).unwrap_or(100);
    if done < total { whole.min(99) } else { 100 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn the_speed_is_the_average_over_the_last_seconds() {
        let t0 = Instant::now();
        let mut m = Meter::default();
        m.record(t0, 0);
        assert_eq!(m.rate(), None, "one sample tells nothing");
        m.record(at(t0, 500), 4_000_000);
        assert_eq!(m.rate(), None, "half a second is too short to tell");
        for s in 1..=10 {
            m.record(at(t0, s * 1_000), s * 2_000_000);
        }
        let rate = m.rate().expect("moving");
        assert!((rate - 2_000_000.0).abs() < 1.0, "{rate}");
        // The old samples fell out of the window: only the last 5 s count.
        assert!(m.samples.len() <= 7, "{}", m.samples.len());
    }

    #[test]
    fn a_stop_ends_the_speed_and_after_a_while_the_movement() {
        let t0 = Instant::now();
        let mut m = Meter::default();
        m.record(t0, 1_000);
        m.record(at(t0, 1_000), 3_000);
        m.record(at(t0, 2_000), 5_000);
        assert_eq!(m.moved(at(t0, 2_000)), 4_000, "since the movement began");
        for s in 3..=8 {
            m.record(at(t0, s * 1_000), 5_000);
        }
        assert_eq!(m.rate(), None, "nothing moved over the window");
        assert_eq!(m.moved(at(t0, 8_000)), 4_000, "not idle long enough yet");
        assert_eq!(m.moved(at(t0, 22_500)), 0, "idle: over");
        // A new movement counts from where it began.
        m.record(at(t0, 23_000), 5_000);
        m.record(at(t0, 24_000), 6_500);
        assert_eq!(m.moved(at(t0, 24_000)), 1_500);
    }

    #[test]
    fn a_lower_total_starts_the_meter_again() {
        let t0 = Instant::now();
        let mut m = Meter::default();
        m.record(t0, 0);
        m.record(at(t0, 2_000), 10_000_000);
        m.record(at(t0, 3_000), 10);
        assert_eq!(m.rate(), None);
        assert_eq!(m.moved(at(t0, 3_000)), 0);
    }

    #[test]
    fn time_left_percent_and_words() {
        assert_eq!(
            time_left(120_000_000, 1_000_000.0),
            Some(Duration::from_secs(120))
        );
        assert_eq!(time_left(0, 1_000_000.0), None);
        assert_eq!(time_left(10, 0.0), None);
        assert_eq!(time_left(u64::MAX, 1.0), None, "more than a day");
        assert_eq!(left_text(Duration::from_secs(45)), "45 s left");
        assert_eq!(left_text(Duration::from_millis(200)), "1 s left");
        assert_eq!(left_text(Duration::from_secs(61)), "2 min left");
        assert_eq!(left_text(Duration::from_mins(65)), "1 h 5 min left");
        assert_eq!(rate_text(8_100_000.0), "8.1 MB/s");
        assert_eq!(rate_text(950.0), "950 B/s");
        assert_eq!(rate_text(f64::NAN), "0 B/s");
        assert_eq!(percent(412, 1_200), 34);
        assert_eq!(
            percent(1_199_999, 1_200_000),
            99,
            "never 100 before the end"
        );
        assert_eq!(percent(5, 5), 100);
        assert_eq!(percent(0, 0), 0);
    }
}
