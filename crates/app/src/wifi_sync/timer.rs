//! The Receive timer: "Receive from other people" is on for a fixed time and
//! then turns itself off. There is no "never": the choices are the hours in
//! [`CHOICES`], and whatever is stored is cut to the longest of them, so a
//! file that was edited cannot make it last longer. The end is stored as an
//! absolute time (seconds since the epoch), so closing and opening the app
//! never extends it.
//!
//! Pure functions: the clock is passed in.

use std::time::Duration;

/// The hours Receive can be left on for, and nothing else.
pub(crate) const CHOICES: [u8; 2] = [1, 12];
/// The default.
pub(crate) const DEFAULT_HOURS: u8 = 1;

const HOUR: u64 = 3600;

/// `hours` if it is one of the choices, otherwise the default.
pub(crate) fn hours_or_default(hours: u8) -> u8 {
    if CHOICES.contains(&hours) {
        hours
    } else {
        DEFAULT_HOURS
    }
}

/// The longest time Receive can ever be on.
fn longest() -> Duration {
    let max = CHOICES.iter().copied().max().unwrap_or(DEFAULT_HOURS);
    Duration::from_secs(u64::from(max) * HOUR)
}

/// The end time of Receive turned on now for `hours`.
pub(crate) fn until_from(now: u64, hours: u8) -> u64 {
    now + u64::from(hours_or_default(hours)) * HOUR
}

/// What is left of the time, `None` when Receive is off (never turned on,
/// or the time ran out). Never more than the longest choice, whatever
/// `until` says.
pub(crate) fn remaining(until: u64, now: u64) -> Option<Duration> {
    let left = until.checked_sub(now).filter(|s| *s > 0)?;
    Some(Duration::from_secs(left).min(longest()))
}

/// Receive was on and its time is over.
pub(crate) fn expired(until: u64, now: u64) -> bool {
    until != 0 && remaining(until, now).is_none()
}

/// "off in 47 min", "off in 2 h 5 min".
pub(crate) fn left_text(left: Duration) -> String {
    let minutes = left.as_secs().div_ceil(60);
    if minutes >= 60 {
        let (h, m) = (minutes / 60, minutes % 60);
        if m == 0 {
            format!("{h} h")
        } else {
            format!("{h} h {m} min")
        }
    } else {
        format!("{minutes} min")
    }
}

/// The sentence for the toast and the page when the time ran out.
pub(crate) fn expired_text(hours: u8) -> &'static str {
    if hours_or_default(hours) == 1 {
        "Receiving turned off after 1 hour"
    } else {
        "Receiving turned off after 12 hours"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_counts_down_and_ends() {
        let until = until_from(1_000, 1);
        assert_eq!(until, 1_000 + 3_600);
        assert_eq!(remaining(until, 1_000), Some(Duration::from_hours(1)));
        assert_eq!(
            remaining(until, 1_000 + 3_599),
            Some(Duration::from_secs(1))
        );
        assert_eq!(remaining(until, until), None);
        assert!(!expired(until, until - 1));
        assert!(expired(until, until));
        assert!(!expired(0, 5_000), "never turned on is not expired");
        assert_eq!(remaining(0, 5_000), None);
    }

    #[test]
    fn there_is_no_way_to_an_unlimited_time() {
        // The choices are 1 and 12 hours; anything else becomes the default.
        assert_eq!(CHOICES, [1, 12]);
        for odd in [0, 2, 24, 255] {
            assert_eq!(until_from(0, odd), 3_600, "{odd}");
        }
        assert_eq!(until_from(0, 12), 12 * 3_600);
        // A stored end far in the future (an edited file, a changed clock)
        // never gives more than the longest choice.
        assert_eq!(remaining(u64::MAX, 0), Some(Duration::from_hours(12)));
        assert_eq!(remaining(10_000_000, 0), Some(Duration::from_hours(12)));
    }

    #[test]
    fn a_restart_never_extends_the_time() {
        // The end is absolute: later, after a restart, less is left, then none.
        let until = until_from(100, 1);
        assert!(remaining(until, 100 + 1_800).unwrap() < remaining(until, 100).unwrap());
        assert_eq!(remaining(until, 100 + 7_200), None);
    }

    #[test]
    fn the_remaining_time_reads_plainly() {
        assert_eq!(left_text(Duration::from_mins(47)), "47 min");
        assert_eq!(left_text(Duration::from_secs(1)), "1 min");
        assert_eq!(left_text(Duration::from_hours(1)), "1 h");
        assert_eq!(left_text(Duration::from_mins(125)), "2 h 5 min");
        assert_eq!(expired_text(1), "Receiving turned off after 1 hour");
        assert_eq!(expired_text(12), "Receiving turned off after 12 hours");
    }
}
