//! The requests a service grants per minute, shared by every thread asking.
//!
//! The release database counts requests over a moving 60-second window. The limiter
//! lets requests start evenly, 60 / grant seconds apart, and never more than the
//! grant (less one, for safety) in any 60 s, so several threads keep the allowance
//! busy while each waits on the network. The server is the authority: every answer
//! says how many are left, and if that is fewer than counted here (a run that ended
//! a moment ago, another copy of the app), the window is filled up to match. A 429
//! pauses everyone.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Time, behind a trait so tests run without waiting.
pub trait Clock: Send + Sync {
    /// Seconds from any fixed point.
    fn now(&self) -> f64;
    fn sleep(&self, seconds: f64);
}

/// The real clock.
#[derive(Debug)]
pub struct SystemClock(Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }

    fn sleep(&self, seconds: f64) {
        if seconds > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(seconds));
        }
    }
}

pub const WINDOW_S: f64 = 60.0;
/// The longest single sleep, so Stop is prompt.
pub const STEP_S: f64 = 0.5;

/// The window's bookkeeping, without the waiting.
#[derive(Debug, Clone)]
struct Window {
    per_minute: u32,
    starts: VecDeque<f64>,
    paused_until: f64,
    last_start: f64,
}

impl Window {
    fn drop_old(&mut self, now: f64) {
        while self.starts.front().is_some_and(|&s| s <= now - WINDOW_S) {
            self.starts.pop_front();
        }
    }

    fn wait_s(&mut self, now: f64) -> f64 {
        self.drop_old(now);
        if now < self.paused_until {
            return self.paused_until - now;
        }
        let per_minute = f64::from(self.per_minute.max(1));
        if self.starts.len() >= self.per_minute.saturating_sub(1).max(1) as usize {
            return self.starts.front().map_or(0.0, |s| s + WINDOW_S - now);
        }
        self.last_start + WINDOW_S / per_minute - now
    }
}

/// One allowance, shared by every client of a run.
pub struct Limiter {
    window: Mutex<Window>,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for Limiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Limiter")
            .field("per_minute", &self.per_minute())
            .finish_non_exhaustive()
    }
}

impl Limiter {
    pub fn new(per_minute: u32, clock: Arc<dyn Clock>) -> Self {
        Self {
            window: Mutex::new(Window {
                per_minute,
                starts: VecDeque::new(),
                paused_until: 0.0,
                last_start: f64::NEG_INFINITY,
            }),
            clock,
        }
    }

    fn window(&self) -> std::sync::MutexGuard<'_, Window> {
        self.window.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn per_minute(&self) -> u32 {
        self.window().per_minute
    }

    pub fn clock(&self) -> &dyn Clock {
        &*self.clock
    }

    /// Wait for a free slot and take it; `false` when `should_stop` says stop
    /// first. Sleeps in short steps so Stop is prompt.
    pub fn acquire(&self, should_stop: &dyn Fn() -> bool) -> bool {
        loop {
            let wait = {
                let mut w = self.window();
                let now = self.clock.now();
                let wait = w.wait_s(now);
                if wait <= 0.0 {
                    w.starts.push_back(now);
                    w.last_start = now;
                    return true;
                }
                wait
            };
            if should_stop() {
                return false;
            }
            self.clock.sleep(wait.min(STEP_S));
        }
    }

    /// What the server just said: its limit (0: unknown), and how many are left
    /// (negative: unknown).
    pub fn learn(&self, limit: u32, remaining: i64) {
        let mut w = self.window();
        if limit > 0 {
            w.per_minute = limit;
        }
        if remaining >= 0 {
            let now = self.clock.now();
            w.drop_old(now);
            let used = i64::from(w.per_minute) - remaining;
            let missing = usize::try_from(used)
                .unwrap_or(0)
                .saturating_sub(w.starts.len());
            w.starts.extend(std::iter::repeat_n(now, missing));
        }
    }

    /// Everyone waits `seconds` from now.
    pub fn pause(&self, seconds: f64) {
        let mut w = self.window();
        w.paused_until = w.paused_until.max(self.clock.now() + seconds);
    }
}

/// This thread only waits `seconds` (a server hiccup), in steps so Stop is prompt.
pub fn wait(clock: &dyn Clock, seconds: f64, should_stop: &dyn Fn() -> bool) {
    let end = clock.now() + seconds;
    loop {
        let left = end - clock.now();
        if left <= 0.0 || should_stop() {
            return;
        }
        clock.sleep(left.min(STEP_S));
    }
}

/// A clock that only moves when slept on, for tests.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct FakeClock(Mutex<f64>);

#[cfg(test)]
impl Clock for FakeClock {
    fn now(&self) -> f64 {
        *self.0.lock().unwrap()
    }

    fn sleep(&self, seconds: f64) {
        *self.0.lock().unwrap() += seconds;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limiter(per_minute: u32) -> (Limiter, Arc<FakeClock>) {
        let clock = Arc::new(FakeClock::default());
        (Limiter::new(per_minute, clock.clone()), clock)
    }

    fn starts(limiter: &Limiter, clock: &FakeClock, n: usize) -> Vec<f64> {
        (0..n)
            .map(|_| {
                assert!(limiter.acquire(&|| false));
                clock.now()
            })
            .collect()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn requests_are_spread_evenly_over_the_minute() {
        let (limiter, clock) = limiter(25);
        let at = starts(&limiter, &clock, 4);
        for pair in at.windows(2) {
            assert!(close(pair[1] - pair[0], 60.0 / 25.0), "{at:?}");
        }
    }

    #[test]
    fn never_more_than_the_grant_less_one_in_a_window() {
        let (limiter, clock) = limiter(3);
        let at = starts(&limiter, &clock, 3);
        assert!(
            close(at[0], 0.0) && close(at[1], 20.0) && close(at[2], 60.0),
            "{at:?}"
        );
    }

    #[test]
    fn the_server_count_wins_over_ours() {
        let (limiter, clock) = limiter(25);
        assert!(limiter.acquire(&|| false));
        limiter.learn(25, 1);
        assert!(limiter.acquire(&|| false));
        assert!(close(clock.now(), 60.0), "{}", clock.now());
    }

    #[test]
    fn the_server_limit_replaces_ours() {
        let (limiter, _clock) = limiter(25);
        limiter.learn(60, -1);
        assert_eq!(limiter.per_minute(), 60);
        limiter.learn(0, -1);
        assert_eq!(limiter.per_minute(), 60, "0 is unknown");
    }

    #[test]
    fn a_pause_holds_everyone() {
        let (limiter, clock) = limiter(60);
        limiter.pause(61.0);
        assert!(limiter.acquire(&|| false));
        assert!(clock.now() >= 61.0);
    }

    #[test]
    fn stop_interrupts_the_wait() {
        let (limiter, clock) = limiter(25);
        assert!(limiter.acquire(&|| false));
        assert!(!limiter.acquire(&|| true));
        assert!(clock.now() < 1.0);
    }

    #[test]
    fn a_thread_wait_ends_on_stop() {
        let clock = FakeClock::default();
        wait(&clock, 3.0, &|| false);
        assert!(close(clock.now(), 3.0));
        wait(&clock, 3.0, &|| true);
        assert!(close(clock.now(), 3.0));
    }
}
