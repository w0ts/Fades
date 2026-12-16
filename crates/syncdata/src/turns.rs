//! Long writes in short turns.
//!
//! The app writes to the library from the thread that draws its screen and
//! answers the controller, and a write waits for any other connection's
//! transaction to end. What writes a lot here therefore holds the library
//! for [`HOLD`] at a time, each time in a transaction that leaves it whole,
//! and leaves a [`PAUSE`] before it goes on, in which a write that waits gets
//! in (`fades_library::wait_for_writers` looks more often than that).

use std::any::Any;
use std::time::{Duration, Instant};

use fades_bep::CancelToken;
use fades_bep::pace::Pacer;

use crate::error::{Error, Result};

/// How long one transaction goes on taking more work.
const HOLD: Duration = Duration::from_millis(10);
const PAUSE: Duration = Duration::from_millis(10);

/// How a long write shares the library with the app's own writes.
#[derive(Clone)]
pub(crate) struct Turns {
    hold: Duration,
    pause: Duration,
    /// Gives the thread its usual speed back while the library is held.
    pacer: Option<Pacer>,
    /// What tests do where another connection may write.
    #[cfg(test)]
    pub between: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for Turns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Turns")
            .field("hold", &self.hold)
            .finish_non_exhaustive()
    }
}

impl Default for Turns {
    fn default() -> Self {
        Self::new(HOLD, PAUSE)
    }
}

impl Turns {
    fn new(hold: Duration, pause: Duration) -> Self {
        Self {
            hold,
            pause,
            pacer: None,
            #[cfg(test)]
            between: None,
        }
    }

    /// For a file nobody else writes to: as much at a time as there is.
    pub fn alone() -> Self {
        Self::new(Duration::MAX, Duration::ZERO)
    }

    /// The smallest turns there are, and `between` after each.
    #[cfg(test)]
    pub fn smallest(between: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            between: Some(std::sync::Arc::new(between)),
            ..Self::new(Duration::ZERO, Duration::ZERO)
        }
    }

    pub fn set_pacer(&mut self, pacer: Option<Pacer>) {
        self.pacer = pacer;
    }

    /// To hold while the library is locked for writing.
    pub fn hurry(&self) -> Option<Box<dyn Any>> {
        self.pacer.as_ref().and_then(Pacer::hurry)
    }

    pub fn room(&self) -> Room {
        Room {
            since: Instant::now(),
            hold: self.hold,
            taken: 0,
        }
    }

    /// Between two transactions: lets the others write once they were held up
    /// long enough (`held`: since the last pause), and ends a run that was
    /// cancelled.
    pub fn next(&self, held: &mut Duration, cancel: &CancelToken) -> Result<()> {
        #[cfg(test)]
        if let Some(between) = &self.between {
            between();
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if *held >= self.hold {
            std::thread::sleep(self.pause);
            *held = Duration::ZERO;
        }
        Ok(())
    }
}

/// What is left of one turn.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Room {
    since: Instant,
    hold: Duration,
    taken: usize,
}

impl Room {
    /// All the time there is.
    pub fn unlimited() -> Self {
        Turns::alone().room()
    }

    /// How long the turn has lasted.
    pub fn lasted(&self) -> Duration {
        self.since.elapsed()
    }

    /// Whether one more piece of work fits: the first always does, so every
    /// turn gets on.
    pub fn take(&mut self) -> bool {
        let fits = self.taken == 0 || self.since.elapsed() < self.hold;
        self.taken += usize::from(fits);
        fits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_takes_one_piece_at_least_and_no_more_once_its_time_is_up() {
        let mut room = Turns::smallest(|| ()).room();
        assert!(room.take());
        assert!(!room.take());
        let mut all = Room::unlimited();
        assert!((0..1000).all(|_| all.take()));
    }

    #[test]
    fn a_cancelled_run_ends_between_two_turns() {
        let cancel = CancelToken::new();
        let (turns, mut held) = (Turns::alone(), Duration::ZERO);
        assert!(turns.next(&mut held, &cancel).is_ok());
        cancel.cancel();
        let ended = turns.next(&mut held, &cancel);
        assert!(matches!(ended, Err(Error::Cancelled)));
    }

    #[test]
    fn short_turns_one_after_another_pause_like_a_long_one() {
        let (turns, cancel) = (Turns::default(), CancelToken::new());
        let mut held = HOLD / 2;
        turns.next(&mut held, &cancel).expect("goes on");
        assert_eq!(held, HOLD / 2, "no pause yet");
        held += HOLD / 2;
        turns.next(&mut held, &cancel).expect("goes on");
        assert_eq!(held, Duration::ZERO, "paused");
    }
}
