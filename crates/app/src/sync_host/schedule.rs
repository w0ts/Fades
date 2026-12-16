//! When Fades Sync runs a round (export, exchange, import): never on a
//! running timer, only after something happened, and with a pause so that a
//! burst of edits makes one round.
//!
//! - A device connected, or the other devices' files changed: soon
//!   ([`SOON`]).
//! - The library changed here: once it has been quiet for [`QUIET`], but no
//!   later than [`AT_MOST`] after the first change of a burst. An edit is
//!   noted once, not for as long as it waits ([`Edits`]).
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

/// What the journal of unsynced edits looks like (see
/// `fades_syncdata::db::unsynced`): another value after every edit, `None`
/// when there are none.
pub(crate) type Mark = Option<(i64, i64, i64)>;

/// The edits already noted: the library is looked at every few seconds, and
/// one edit that waits for its round is not a new one at each look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Edits {
    seen: Mark,
    /// A round failed: what it left unsynced is noted again from then on.
    again: Option<Instant>,
}

impl Edits {
    /// Whether a look at `now` that finds `mark` found something to sync
    /// that was not noted yet.
    pub fn look(&mut self, mark: Mark, now: Instant) -> bool {
        let retry = self.again.is_some_and(|at| now >= at);
        let new = mark.is_some() && (mark != self.seen || retry);
        self.seen = mark;
        if new || mark.is_none() {
            self.again = None;
        }
        new
    }

    /// A round ended without finishing: the edits it did not send go out
    /// with a later one, not at once again and again.
    pub fn round_failed(&mut self, now: Instant) {
        self.again = Some(now + AT_MOST);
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

    /// The looks of a minute, every 2 s, at a library whose journal is
    /// `mark` at each second: when each round starts.
    fn rounds(mark: impl Fn(u64) -> Mark) -> Vec<u64> {
        let (mut s, mut edits) = (Schedule::default(), Edits::default());
        let t = Instant::now();
        let mut out = Vec::new();
        for second in (0..120).step_by(2) {
            let now = t + Duration::from_secs(second);
            if edits.look(mark(second), now) {
                s.note(Why::Edited, now);
            }
            if s.start(now) {
                out.push(second);
                s.finished();
            }
        }
        out
    }

    #[test]
    fn one_edit_goes_out_after_the_quiet_while_not_after_a_minute() {
        // Edited at 10 s; the journal keeps it until the round.
        assert_eq!(rounds(|s| (s >= 10).then_some((1, 5, 5))), [16]);
    }

    #[test]
    fn an_edit_in_the_place_of_another_is_seen() {
        // At 12 s the one row is replaced (the same track edited again): the
        // quiet while starts again.
        let mark = |s| match s {
            0..10 => None,
            10..12 => Some((1, 5, 5)),
            _ => Some((1, 7, 7)),
        };
        assert_eq!(rounds(mark), [18]);
        // A round took the first; another edit, as many rows as before.
        let mark = |s| match s {
            0..10 => None,
            10..20 => Some((1, 5, 5)),
            _ => Some((1, 9, 9)),
        };
        assert_eq!(rounds(mark), [16, 26]);
    }

    #[test]
    fn edits_that_go_on_still_wait_no_longer_than_at_most() {
        let count = |s: u64| i64::try_from(s).ok();
        assert_eq!(rounds(|s| count(s).map(|n| (n, n, n)))[0], 60);
    }

    #[test]
    fn what_a_failed_round_left_goes_out_later() {
        let mut edits = Edits::default();
        let t = Instant::now();
        let left = Some((3, 5, 12));
        assert!(edits.look(left, t) && !edits.look(left, t + QUIET));
        let failed = t + Duration::from_secs(20);
        edits.round_failed(failed);
        assert!(!edits.look(left, failed + QUIET), "not at once");
        assert!(edits.look(left, failed + AT_MOST));
        assert!(!edits.look(left, failed + AT_MOST + QUIET), "noted once");
        // A new edit does not wait for that.
        edits.round_failed(failed + AT_MOST);
        assert!(edits.look(Some((4, 9, 21)), failed + AT_MOST + QUIET));
        // All sent meanwhile: nothing to send again.
        edits.round_failed(failed);
        assert!(!edits.look(None, failed + AT_MOST));
        assert_eq!(edits, Edits::default());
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
