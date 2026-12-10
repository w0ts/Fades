//! When Fades Sync runs a round (export, exchange, import): never on a
//! running timer, only after something happened, and with a pause so that a
//! burst of edits makes one round.
//!
//! - A device connected, or the other devices' files changed: soon
//!   ([`SOON`]).
//! - The library changed here: once it has been quiet for [`QUIET`], but no
//!   later than [`AT_MOST`] after the first change of a burst.
//! - Never two rounds at once; what happens during a round makes the next.

use std::time::{Duration, Instant};

/// After a device connects or files arrive.
pub(crate) const SOON: Duration = Duration::from_secs(2);
/// After the last edit of a burst.
pub(crate) const QUIET: Duration = Duration::from_secs(5);
/// A burst that goes on (an analysis of many tracks) still syncs this often.
pub(crate) const AT_MOST: Duration = Duration::from_secs(60);

/// What wants a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// A device connected.
    Connected,
    /// Another device's files arrived.
    Arrived,
    /// This library changed.
    Edited,
    /// The person asked (Sync now, or yes to a question).
    Asked,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Schedule {
    /// When the round an edit asks for becomes due (moves later with each edit).
    edit_due: Option<Instant>,
    /// When the round anything else asks for becomes due (the earliest).
    other_due: Option<Instant>,
    /// The first edit of the burst being waited on.
    first_edit: Option<Instant>,
    running: bool,
}

impl Schedule {
    /// Something happened at `now`.
    pub fn note(&mut self, why: Why, now: Instant) {
        let other = |at: Instant, due: Option<Instant>| Some(due.map_or(at, |d| d.min(at)));
        match why {
            Why::Asked => self.other_due = other(now, self.other_due),
            Why::Connected | Why::Arrived => self.other_due = other(now + SOON, self.other_due),
            Why::Edited => {
                let first = *self.first_edit.get_or_insert(now);
                self.edit_due = Some((now + QUIET).min(first + AT_MOST));
            }
        }
    }

    /// Whether a round starts now; if so it counts as running.
    pub fn start(&mut self, now: Instant) -> bool {
        if self.running || self.due().is_none_or(|due| now < due) {
            return false;
        }
        self.running = true;
        self.edit_due = None;
        self.other_due = None;
        self.first_edit = None;
        true
    }

    /// The round ended.
    pub fn finished(&mut self) {
        self.running = false;
    }

    pub fn running(&self) -> bool {
        self.running
    }

    /// When the next round is due, for the screen.
    pub fn due(&self) -> Option<Instant> {
        match (self.edit_due, self.other_due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_happens_without_a_reason() {
        let mut s = Schedule::default();
        let t = Instant::now();
        assert!(!s.start(t + Duration::from_secs(3600)));
    }

    #[test]
    fn a_connection_syncs_soon_and_a_question_at_once() {
        let mut s = Schedule::default();
        let t = Instant::now();
        s.note(Why::Connected, t);
        assert!(!s.start(t + SOON / 2));
        assert!(s.start(t + SOON));
        s.finished();
        s.note(Why::Asked, t + SOON);
        assert!(s.start(t + SOON));
    }

    #[test]
    fn a_burst_of_edits_makes_one_round_after_a_quiet_while() {
        let mut s = Schedule::default();
        let t = Instant::now();
        for i in 0..4 {
            s.note(Why::Edited, t + Duration::from_secs(i));
        }
        assert!(!s.start(t + Duration::from_secs(3) + QUIET / 2));
        assert!(s.start(t + Duration::from_secs(3) + QUIET));
        s.finished();
        assert!(!s.start(t + Duration::from_secs(60)), "one round");
    }

    #[test]
    fn edits_that_never_stop_still_sync_at_most_this_late() {
        let mut s = Schedule::default();
        let t = Instant::now();
        let mut now = t;
        while now < t + AT_MOST + Duration::from_secs(10) {
            s.note(Why::Edited, now);
            if s.start(now) {
                break;
            }
            now += Duration::from_secs(1);
        }
        assert!(s.running());
        assert!(now <= t + AT_MOST + Duration::from_secs(1), "{:?}", now - t);
    }

    #[test]
    fn never_two_rounds_at_once() {
        let mut s = Schedule::default();
        let t = Instant::now();
        s.note(Why::Asked, t);
        assert!(s.start(t));
        s.note(Why::Arrived, t);
        assert!(!s.start(t + SOON), "still running");
        s.finished();
        assert!(s.start(t + SOON), "the arrival makes the next round");
    }
}
