//! What the stretchers worked on, counted per thread, so a test can tell
//! where starting a stretcher happened (on the audio thread or off it)
//! without timing anything: primes, resets, the first output worked out
//! ahead (`warm`), Light's start-up seeks and Rubber Band's input feeds.
//!
//! Counted only with the `work-counters` feature (tests and measures);
//! without it every call is empty and [`take`] gives zeros. A thread's
//! counters are a plain thread-local value: no allocation, no lock.

/// The work counted on one thread since the last [`take`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Work {
    /// `Stretcher::prime` calls (either engine).
    pub primes: u64,
    /// Resets: `Stretcher::reset`, and the engine switches' own.
    pub resets: u64,
    /// Fine's first output worked out ahead (`warm`, `warm_step`).
    pub warms: u64,
    /// Light's start-up seeks (a held prime worked out, a realignment).
    pub seeks: u64,
    /// Rubber Band input feeds (about a hop each).
    pub feeds: u64,
}

impl Work {
    /// Whether this is starting work (a prime, a reset, a warm or a seek):
    /// steady playing only feeds.
    pub fn starts(&self) -> u64 {
        self.primes + self.resets + self.warms + self.seeks
    }
}

#[cfg(any(test, feature = "work-counters"))]
mod counting {
    use std::cell::Cell;

    use super::Work;

    thread_local! {
        static WORK: Cell<Work> = const {
            Cell::new(Work {
                primes: 0,
                resets: 0,
                warms: 0,
                seeks: 0,
                feeds: 0,
            })
        };
    }

    pub(crate) fn add(f: impl FnOnce(&mut Work)) {
        WORK.with(|cell| {
            let mut work = cell.get();
            f(&mut work);
            cell.set(work);
        });
    }

    pub(crate) fn take() -> Work {
        WORK.with(|cell| cell.replace(Work::default()))
    }
}

#[cfg(not(any(test, feature = "work-counters")))]
mod counting {
    use super::Work;

    #[inline]
    pub(crate) fn add(_: impl FnOnce(&mut Work)) {}

    pub(crate) fn take() -> Work {
        Work::default()
    }
}

/// This thread's work since the last call (zeros without the
/// `work-counters` feature).
pub fn take() -> Work {
    counting::take()
}

#[inline]
pub(crate) fn prime() {
    counting::add(|w| w.primes += 1);
}

#[inline]
pub(crate) fn reset() {
    counting::add(|w| w.resets += 1);
}

#[inline]
pub(crate) fn warm() {
    counting::add(|w| w.warms += 1);
}

#[inline]
pub(crate) fn seek() {
    counting::add(|w| w.seeks += 1);
}

#[cfg(any(test, feature = "fine"))]
#[inline]
pub(crate) fn feed() {
    counting::add(|w| w.feeds += 1);
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_thread_counts_its_own_work() {
        super::take();
        super::prime();
        super::feed();
        super::feed();
        let other = std::thread::spawn(|| {
            super::reset();
            super::take()
        })
        .join()
        .unwrap();
        let here = super::take();
        assert_eq!((here.primes, here.feeds, here.resets), (1, 2, 0));
        assert_eq!((other.resets, other.primes), (1, 0));
        assert_eq!(super::take(), super::Work::default(), "taken");
    }
}
