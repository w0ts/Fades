//! How fast the background work goes: the analysis, the measures and the
//! library rescan. Their threads run at the system's lowest priority, so
//! playback and the interface always come first. While sound plays, all of
//! them together take one track at a time (one [`Turn`]); a few seconds
//! after the sound stops ([`GRACE`]) they go back to their own number of
//! workers. Live stems for a playing deck are not paced here.

use std::cell::Cell;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long after the last sound the background stays at one track.
pub(crate) const GRACE: Duration = Duration::from_secs(5);

/// Whether the background is paced now: sound plays, or it stopped less than
/// [`GRACE`] ago. `last_sound` is when sound was last heard playing.
pub(crate) fn paced(playing: bool, last_sound: Option<Instant>, now: Instant) -> bool {
    playing || last_sound.is_some_and(|at| now.saturating_duration_since(at) < GRACE)
}

#[derive(Debug, Default)]
struct State {
    paced: bool,
    busy: usize,
}

/// Shared by every background queue: one [`Turn`] at a time while paced.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pace(Arc<(Mutex<State>, Condvar)>);

impl Pace {
    pub(crate) fn set(&self, paced: bool) {
        let (state, wake) = &*self.0;
        let mut s = state.lock().unwrap_or_else(PoisonError::into_inner);
        if s.paced != paced {
            s.paced = paced;
            if !paced {
                wake.notify_all();
            }
        }
    }

    pub(crate) fn is_paced(&self) -> bool {
        let (state, _) = &*self.0;
        state.lock().unwrap_or_else(PoisonError::into_inner).paced
    }

    /// Waits for the right to work on one track: at once while not paced,
    /// else until no other background track is being worked on.
    pub(crate) fn turn(&self) -> Turn {
        let (state, wake) = &*self.0;
        let s = state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut s = wake
            .wait_while(s, |s| s.paced && s.busy > 0)
            .unwrap_or_else(PoisonError::into_inner);
        s.busy += 1;
        Turn(self.clone())
    }
}

/// One background track being worked on; the next may start when it ends.
#[derive(Debug)]
pub(crate) struct Turn(Pace);

impl Drop for Turn {
    fn drop(&mut self) {
        let (state, wake) = &*(self.0).0;
        let mut s = state.lock().unwrap_or_else(PoisonError::into_inner);
        s.busy = s.busy.saturating_sub(1);
        wake.notify_all();
    }
}

/// Puts the calling thread at the system's lowest priority. A system that
/// refuses keeps the thread as it is; that is logged, not an error.
///
/// The tests leave it as it is: they wait for this work, and on a Mac whose
/// cores all have other work a thread at the lowest priority gets no time at
/// all. [`tests::REAL`] lowers it there too.
pub(crate) fn lowest_priority() {
    #[cfg(test)]
    if !tests::REAL.get() {
        return;
    }
    if let Err(e) =
        thread_priority::set_current_thread_priority(thread_priority::ThreadPriority::Min)
    {
        log::debug!("background: priority not lowered: {e:?}");
    }
}

/// A turn of `pace` for work that keeps going during a set (sharing, Fades
/// Sync): at once while not paced; while paced it waits for the one turn
/// and its thread runs at the lowest priority until the turn ends, then
/// gets its own priority back (full speed after the set).
pub(crate) fn low_turn(pace: &Pace) -> Box<dyn std::any::Any> {
    let lowered = pace.is_paced().then(Lowered::now).flatten();
    Box::new((lowered, pace.turn()))
}

/// The pacer of work that takes [`low_turn`]s: while it holds the library
/// for writing, which the interface may wait for, its thread is not slow.
pub(crate) fn pacer(pace: &Pace) -> fades_bep::pace::Pacer {
    let pace = pace.clone();
    fades_bep::pace::Pacer::new(move || low_turn(&pace)).with_hurry(|| Box::new(Hurried::now()))
}

thread_local! {
    /// The priority this thread had before a [`low_turn`] lowered it.
    static OWN: Cell<Option<thread_priority::ThreadPriority>> = const { Cell::new(None) };
}

/// A lowered thread at its own priority again, until this is dropped.
struct Hurried(bool);

impl Hurried {
    fn now() -> Self {
        let own = OWN.get();
        if let Some(own) = own {
            set_priority(own);
        }
        Self(own.is_some())
    }
}

impl Drop for Hurried {
    fn drop(&mut self) {
        if self.0 && OWN.get().is_some() {
            lowest_priority();
        }
    }
}

fn set_priority(priority: thread_priority::ThreadPriority) {
    if let Err(e) = thread_priority::set_current_thread_priority(priority) {
        log::debug!("background: priority not given back: {e:?}");
    }
}

/// The calling thread's priority before it was lowered, put back on drop.
struct Lowered(thread_priority::ThreadPriority);

impl Lowered {
    fn now() -> Option<Self> {
        let was = thread_priority::get_current_thread_priority()
            .map_err(|e| log::debug!("background: priority not read: {e:?}"))
            .ok()?;
        lowest_priority();
        OWN.set(Some(was));
        Some(Self(was))
    }
}

impl Drop for Lowered {
    fn drop(&mut self) {
        OWN.set(None);
        set_priority(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    thread_local! {
        /// Whether [`lowest_priority`] lowers this thread's priority in a test.
        pub(super) static REAL: Cell<bool> = const { Cell::new(false) };
    }

    #[test]
    fn paced_while_playing_and_for_the_grace_after() {
        let start = Instant::now();
        assert!(paced(true, None, start));
        assert!(!paced(false, None, start));
        assert!(paced(false, Some(start), start + GRACE / 2));
        assert!(!paced(false, Some(start), start + GRACE));
    }

    /// The most turns held at once by `workers` threads, each holding one
    /// for a moment.
    fn most_at_once(pace: &Pace, workers: usize) -> usize {
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let threads: Vec<_> = (0..workers)
            .map(|_| {
                let (pace, now, most) = (pace.clone(), Arc::clone(&now), Arc::clone(&most));
                std::thread::spawn(move || {
                    for _ in 0..3 {
                        let _turn = pace.turn();
                        let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(n, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(15));
                        now.fetch_sub(1, Ordering::SeqCst);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        most.load(Ordering::SeqCst)
    }

    #[test]
    fn while_paced_one_track_at_a_time_else_all_workers() {
        let pace = Pace::default();
        pace.set(true);
        assert_eq!(most_at_once(&pace, 4), 1);
        pace.set(false);
        assert!(most_at_once(&pace, 4) > 1);
    }

    #[test]
    fn a_low_turn_waits_only_while_paced() {
        let pace = Pace::default();
        let free = low_turn(&pace);
        let other = pace.clone();
        let quiet = std::thread::spawn(move || drop(low_turn(&other)));
        quiet.join().unwrap();
        drop(free);
        pace.set(true);
        let held = low_turn(&pace);
        let other = pace.clone();
        let waiting = std::thread::spawn(move || drop(low_turn(&other)));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!waiting.is_finished(), "one turn at a time during the set");
        drop(held);
        waiting.join().unwrap();
    }

    #[test]
    fn a_low_turn_hurries_while_it_holds_the_library() {
        REAL.set(true);
        let pace = Pace::default();
        pace.set(true);
        let pacer = pacer(&pace);
        let now = || thread_priority::get_current_thread_priority().unwrap();
        let own = now();
        let turn = pacer.turn();
        let low = now();
        let hurry = pacer.hurry();
        assert_eq!(now(), own);
        drop(hurry);
        assert_eq!(now(), low);
        drop(turn);
        assert_eq!(now(), own);
        // Without a turn there is nothing to give back.
        drop(pacer.hurry());
        assert_eq!(now(), own);
    }

    #[test]
    fn ending_the_pace_lets_waiting_workers_go() {
        let pace = Pace::default();
        pace.set(true);
        let held = pace.turn();
        let other = pace.clone();
        let waiting = std::thread::spawn(move || drop(other.turn()));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!waiting.is_finished());
        pace.set(false);
        waiting.join().unwrap();
        drop(held);
    }
}
