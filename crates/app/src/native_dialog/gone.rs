//! When the wait for a system dialog ends without an answer.

/// Looks in a row without a dialog that was there: no answer comes any more
/// (a real one comes about when it closes).
const LOOKS_GONE: u32 = 4;
/// Looks before a dialog that never showed is given up: the first one after
/// a start takes seconds to come.
const LOOKS_UNSEEN: u32 = 40;

/// Follows whether a dialog is on the screen, one look at a time.
#[derive(Debug, Default)]
pub struct Watch {
    seen: bool,
    missing: u32,
}

impl Watch {
    /// One look at the screen; whether the wait is over.
    pub fn gone(&mut self, there: bool) -> bool {
        self.seen |= there;
        self.missing = if there { 0 } else { self.missing + 1 };
        self.missing >= if self.seen { LOOKS_GONE } else { LOOKS_UNSEEN }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over_after(looks: impl IntoIterator<Item = bool>) -> Option<usize> {
        let mut watch = Watch::default();
        looks.into_iter().position(|there| watch.gone(there))
    }

    #[test]
    fn a_dialog_slow_to_show_is_waited_for() {
        let slow = [false; 20].into_iter().chain([true; 100]);
        assert_eq!(over_after(slow), None);
    }

    #[test]
    fn a_dialog_that_went_away_ends_the_wait() {
        let died = [false, false, true, true].into_iter().chain([false; 10]);
        assert_eq!(over_after(died), Some(7));
    }

    #[test]
    fn a_dialog_back_in_time_is_still_there() {
        let blinks = [true, false, false, false].into_iter().cycle().take(100);
        assert_eq!(over_after(blinks), None);
    }

    #[test]
    fn a_dialog_that_never_shows_is_given_up() {
        assert_eq!(over_after([false; 100]), Some(39));
    }
}
