//! Which tracks the track list shows dimmed as played: those played since
//! Fades started, or within the last 24 hours (from the play history, so a
//! restart or a set over midnight keeps them).

use std::collections::HashMap;

use fades_library::clock::LocalTime;
use serde::{Deserialize, Serialize};

/// How far back a play dims a track, as the User picks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlayedWindow {
    /// Played since Fades started.
    #[default]
    Session,
    /// Played within the last 24 hours.
    Day,
}

impl PlayedWindow {
    pub const ALL: [Self; 2] = [Self::Session, Self::Day];

    pub fn name(self) -> &'static str {
        match self {
            Self::Session => "This session",
            Self::Day => "Last 24 hours",
        }
    }
}

/// A moment in local time, in the order of the clock: its date packed as
/// the play history keeps it (year, month, day) and the seconds into the
/// day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    date: u32,
    seconds: u32,
}

impl Stamp {
    /// `date` packed as `LocalTime::packed_date` does, `seconds` into it.
    pub fn new(date: u32, seconds: u32) -> Self {
        Self { date, seconds }
    }

    pub fn of(time: LocalTime) -> Self {
        Self::new(time.packed_date(), time.seconds)
    }

    pub fn now() -> Self {
        Self::of(LocalTime::now())
    }

    pub fn date(self) -> u32 {
        self.date
    }

    pub fn seconds(self) -> u32 {
        self.seconds
    }

    /// The same time of day, the day before.
    pub fn day_before(self) -> Self {
        let (year, month, day) = (self.date >> 16, (self.date >> 8) & 0xFF, self.date & 0xFF);
        let (year, month, day) = match (month, day) {
            (_, d) if d > 1 => (year, month, d - 1),
            (1, _) => (year.saturating_sub(1), 12, 31),
            (m, _) => (year, m - 1, days_in(year, m - 1)),
        };
        Self::new((year << 16) | (month << 8) | day, self.seconds)
    }
}

fn days_in(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Whether a track last played at `last_played` shows as played at `now`,
/// Fades having started at `session_start`.
pub fn is_played(
    last_played: Option<Stamp>,
    session_start: Stamp,
    now: Stamp,
    window: PlayedWindow,
) -> bool {
    let Some(last) = last_played else {
        return false;
    };
    match window {
        PlayedWindow::Session => last >= session_start,
        PlayedWindow::Day => last >= now.day_before(),
    }
}

/// The last play of each track lately: the play history of the last day,
/// then every play of this session.
#[derive(Debug)]
pub struct PlayedLately {
    pub window: PlayedWindow,
    session_start: Stamp,
    last: HashMap<i64, Stamp>,
    /// When the User took a track's played mark off: plays until then,
    /// read again from the history, do not count.
    cleared: HashMap<i64, Stamp>,
}

impl PlayedLately {
    pub fn new(session_start: Stamp) -> Self {
        Self {
            window: PlayedWindow::default(),
            session_start,
            last: HashMap::new(),
            cleared: HashMap::new(),
        }
    }

    /// Takes in plays from the history, keeping each track's latest.
    pub fn load(&mut self, plays: impl IntoIterator<Item = (i64, Stamp)>) {
        for (track, at) in plays {
            self.played(track, at);
        }
    }

    pub fn played(&mut self, track: i64, at: Stamp) {
        if self.cleared.get(&track).is_some_and(|&c| at <= c) {
            return;
        }
        let last = self.last.entry(track).or_insert(at);
        *last = (*last).max(at);
    }

    /// The User took the track's played mark off at `at`.
    pub fn forget(&mut self, track: i64, at: Stamp) {
        self.last.remove(&track);
        self.cleared.insert(track, at);
    }

    /// Whether `track` shows dimmed at `now`.
    pub fn dimmed(&self, track: i64, now: Stamp) -> bool {
        is_played(
            self.last.get(&track).copied(),
            self.session_start,
            now,
            self.window,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: u32, month: u32, day: u32, hours: u32) -> Stamp {
        Stamp::new((year << 16) | (month << 8) | day, hours * 3600)
    }

    #[test]
    fn this_session_counts_from_the_start_of_fades() {
        let start = at(2026, 12, 14, 20);
        let now = at(2026, 12, 15, 2);
        let played = |last| is_played(last, start, now, PlayedWindow::Session);
        assert!(played(Some(at(2026, 12, 14, 21))));
        assert!(played(Some(at(2026, 12, 15, 1))), "over midnight");
        assert!(played(Some(start)));
        assert!(!played(Some(at(2026, 12, 14, 19))), "before Fades started");
        assert!(!played(None));
    }

    #[test]
    fn the_last_day_counts_back_24_hours_across_a_restart() {
        let start = at(2026, 12, 15, 1);
        let now = at(2026, 12, 15, 2);
        let played = |last| is_played(last, start, now, PlayedWindow::Day);
        assert!(played(Some(at(2026, 12, 14, 23))), "before the restart");
        assert!(played(Some(at(2026, 12, 14, 2))), "exactly a day ago");
        assert!(!played(Some(at(2026, 12, 14, 1))), "longer ago");
        assert!(!played(None));
    }

    #[test]
    fn the_day_before_crosses_months_years_and_leap_days() {
        assert_eq!(at(2026, 12, 15, 3).day_before(), at(2026, 12, 14, 3));
        assert_eq!(at(2026, 3, 1, 3).day_before(), at(2026, 2, 28, 3));
        assert_eq!(at(2024, 3, 1, 3).day_before(), at(2024, 2, 29, 3));
        assert_eq!(at(2000, 3, 1, 3).day_before(), at(2000, 2, 29, 3));
        assert_eq!(at(2100, 3, 1, 3).day_before(), at(2100, 2, 28, 3));
        assert_eq!(at(2027, 1, 1, 3).day_before(), at(2026, 12, 31, 3));
        assert_eq!(at(2026, 5, 1, 3).day_before(), at(2026, 4, 30, 3));
    }

    #[test]
    fn stamps_match_the_history_packing() {
        let t = LocalTime {
            year: 2025,
            month: 3,
            day: 8,
            seconds: 77,
        };
        assert_eq!(Stamp::of(t), Stamp::new(t.packed_date(), 77));
        assert_eq!(Stamp::of(t), Stamp::new(at(2025, 3, 8, 0).date(), 77));
        assert_eq!(Stamp::of(t).seconds(), 77);
    }

    #[test]
    fn the_latest_play_counts_and_a_forgotten_track_is_not_dimmed() {
        let mut lately = PlayedLately::new(at(2026, 12, 15, 0));
        let now = at(2026, 12, 15, 3);
        lately.load([(1, at(2026, 12, 14, 22)), (1, at(2026, 12, 14, 10))]);
        assert!(!lately.dimmed(1, now), "played before this session");
        lately.window = PlayedWindow::Day;
        assert!(lately.dimmed(1, now));
        lately.played(2, at(2026, 12, 15, 1));
        lately.window = PlayedWindow::Session;
        assert!(lately.dimmed(2, now));
        lately.forget(2, at(2026, 12, 15, 2));
        assert!(!lately.dimmed(2, now));
        lately.load([(2, at(2026, 12, 15, 1))]);
        assert!(
            !lately.dimmed(2, now),
            "the history read again keeps it off"
        );
        lately.played(2, now);
        assert!(lately.dimmed(2, now), "played again");
    }

    #[test]
    fn old_settings_without_the_choice_dim_this_session() {
        assert_eq!(PlayedWindow::default(), PlayedWindow::Session);
        let back: PlayedWindow = serde_json::from_str("\"Day\"").unwrap();
        assert_eq!(back, PlayedWindow::Day);
    }
}
