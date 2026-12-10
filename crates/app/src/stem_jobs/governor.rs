//! How hard the realtime separation may work: it gives way to the audio.
//! When the engine counts a dropout while a job runs, the job stops for
//! [`BACK_OFF`], then runs its next window on one thread, then goes back to
//! the threads the device allows (`fades_separate::threads_for_audio`, which
//! is already one thread while two decks play or a playing deck has keylock
//! on: the caller passes that count, so it holds across windows).
//!
//! It also eases off before a dropout, from the audio's recent load (the
//! p99 of the last half second's callbacks, [`LoadWatch`]): a busy audio
//! gets the next window on one thread ([`BUSY_PERMILLE`]); an audio near its
//! limit ([`NEAR_PERMILLE`]) gets the window held back for [`EASE`] first,
//! once per window, so a load that stays high without the separation does
//! not starve it: the window then runs, on one thread.

use std::time::{Duration, Instant};

use fades_engine::load_hist::LoadHistogram;

/// How long the job stops after a dropout.
pub const BACK_OFF: Duration = Duration::from_secs(2);

/// From this recent load (p99, permille of the callback's budget) the next
/// window runs on one thread.
pub const BUSY_PERMILLE: u64 = 750;

/// From this recent load the next window waits [`EASE`] before it runs.
pub const NEAR_PERMILLE: u64 = 900;

/// How long a window waits when the audio is near its limit.
pub const EASE: Duration = Duration::from_millis(500);

/// How long the audio's load is watched for each look ([`LoadWatch`]).
pub const LOAD_WINDOW: Duration = Duration::from_millis(500);

/// What the engine says, given to the worker by the app every frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Audio {
    /// A deck plays.
    pub playing: bool,
    /// How many decks play.
    pub decks_playing: usize,
    /// A playing deck has its keylock on.
    pub keylock: bool,
    /// The engine's dropouts so far (xruns and overruns).
    pub dropouts: u64,
    /// The audio's recent load: the p99 of the last [`LOAD_WINDOW`]'s
    /// callbacks, in permille of their budget (0: not known yet).
    pub load_permille: u64,
}

/// What the worker does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    /// Wait this long, then ask again.
    Wait(Duration),
    /// Run the next window on this many threads.
    Run(usize),
}

#[derive(Debug, Default)]
pub struct Governor {
    /// The dropouts at the last look; `None` before the first (what the
    /// engine counted before the job began is not the job's).
    seen: Option<u64>,
    /// While set, the job is stopped until then.
    resume_at: Option<Instant>,
    /// The next window runs on one thread.
    single: bool,
    /// The job is held back because the audio is near its limit, not
    /// because of a dropout.
    easing: bool,
    /// The next window was held back once already.
    eased: bool,
}

impl Governor {
    /// What to do at `now`. `threads`: what the device allows when nothing
    /// is wrong.
    pub fn advise(&mut self, now: Instant, audio: Audio, threads: usize) -> Advice {
        let rose = self
            .seen
            .replace(audio.dropouts)
            .is_some_and(|before| audio.dropouts > before);
        if let Some(until) = self.resume_at {
            let left = until.saturating_duration_since(now);
            if !left.is_zero() {
                return Advice::Wait(left);
            }
            self.resume_at = None;
            self.single = true;
            if !std::mem::take(&mut self.easing) {
                log::info!("realtime stems: resuming, one thread for the next window");
            }
        } else if rose {
            self.resume_at = Some(now + BACK_OFF);
            log::warn!(
                "realtime stems: audio dropout, pausing the separation for {} s",
                BACK_OFF.as_secs()
            );
            return Advice::Wait(BACK_OFF);
        }
        match pressure(audio.load_permille) {
            Pressure::Near if !self.eased => {
                self.eased = true;
                self.easing = true;
                self.resume_at = Some(now + EASE);
                log::info!(
                    "realtime stems: the audio is near its limit (p99 {} %), holding the next window for {} ms",
                    audio.load_permille / 10,
                    EASE.as_millis()
                );
                return Advice::Wait(EASE);
            }
            Pressure::Near | Pressure::Busy => self.single = true,
            Pressure::Calm => {}
        }
        Advice::Run(if self.single { 1 } else { threads.max(1) })
    }

    /// A window ran: the next one may use all the threads again.
    pub fn ran(&mut self) {
        self.single = false;
        self.eased = false;
    }

    /// No job runs: dropouts counted meanwhile are not the job's.
    pub fn idle(&mut self) {
        self.seen = None;
    }
}

/// How close the audio is to its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pressure {
    Calm,
    Busy,
    Near,
}

/// The pressure of a recent load (p99, permille of the budget).
fn pressure(load_permille: u64) -> Pressure {
    if load_permille >= NEAR_PERMILLE {
        Pressure::Near
    } else if load_permille >= BUSY_PERMILLE {
        Pressure::Busy
    } else {
        Pressure::Calm
    }
}

/// The audio's recent load, from snapshots of the engine's load histogram:
/// the p99 of the callbacks counted over the last whole [`LOAD_WINDOW`].
#[derive(Debug, Default)]
pub struct LoadWatch {
    /// When the window being counted began, and the histogram then.
    began: Option<(Instant, LoadHistogram)>,
    /// The last whole window's p99 (0 before the first).
    p99: u64,
}

impl LoadWatch {
    /// Takes the histogram at `now`; returns the recent load in permille.
    pub fn observe(&mut self, now: Instant, hist: &LoadHistogram) -> u64 {
        match self.began {
            Some((at, before)) if now.saturating_duration_since(at) >= LOAD_WINDOW => {
                let window = hist.since(&before);
                if let Some(p99) = window.percentile_permille(0.99) {
                    self.p99 = p99;
                }
                self.began = Some((now, *hist));
            }
            Some(_) => {}
            None => self.began = Some((now, *hist)),
        }
        self.p99
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> Instant {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *START.get_or_init(Instant::now) + Duration::from_secs(s)
    }

    fn audio(dropouts: u64) -> Audio {
        Audio {
            playing: true,
            decks_playing: 1,
            keylock: false,
            dropouts,
            load_permille: 0,
        }
    }

    fn loaded(load_permille: u64) -> Audio {
        Audio {
            load_permille,
            ..audio(0)
        }
    }

    #[test]
    fn without_dropouts_the_job_runs_on_the_threads_of_the_device() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), audio(5), 2), Advice::Run(2));
        assert_eq!(g.advise(at(1), audio(5), 2), Advice::Run(2));
        assert_eq!(g.advise(at(2), audio(5), 5), Advice::Run(5), "it follows");
    }

    #[test]
    fn what_was_counted_before_the_job_is_not_a_dropout() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), audio(40), 2), Advice::Run(2));
        let mut g = Governor::default();
        g.advise(at(0), audio(1), 2);
        g.idle();
        assert_eq!(g.advise(at(9), audio(30), 2), Advice::Run(2));
    }

    #[test]
    fn a_dropout_stops_the_job_for_two_seconds() {
        let mut g = Governor::default();
        g.advise(at(0), audio(0), 2);
        assert_eq!(g.advise(at(1), audio(1), 2), Advice::Wait(BACK_OFF));
        assert_eq!(
            g.advise(at(2), audio(1), 2),
            Advice::Wait(Duration::from_secs(1))
        );
    }

    #[test]
    fn after_the_pause_one_window_runs_on_one_thread() {
        let mut g = Governor::default();
        g.advise(at(0), audio(0), 2);
        g.advise(at(1), audio(1), 2);
        assert_eq!(g.advise(at(3), audio(1), 5), Advice::Run(1));
        assert_eq!(g.advise(at(3), audio(1), 5), Advice::Run(1), "until it ran");
        g.ran();
        assert_eq!(g.advise(at(4), audio(1), 5), Advice::Run(5));
    }

    #[test]
    fn dropouts_during_the_pause_do_not_extend_it() {
        let mut g = Governor::default();
        g.advise(at(0), audio(0), 2);
        g.advise(at(1), audio(1), 2);
        assert!(matches!(g.advise(at(2), audio(9), 2), Advice::Wait(_)));
        assert_eq!(g.advise(at(3), audio(9), 2), Advice::Run(1));
    }

    #[test]
    fn a_dropout_on_the_single_window_pauses_again() {
        let mut g = Governor::default();
        g.advise(at(0), audio(0), 2);
        g.advise(at(1), audio(1), 2);
        assert_eq!(g.advise(at(3), audio(1), 2), Advice::Run(1));
        g.ran();
        assert_eq!(g.advise(at(4), audio(2), 2), Advice::Wait(BACK_OFF));
    }

    #[test]
    fn a_counter_that_went_down_is_not_a_dropout() {
        let mut g = Governor::default();
        g.advise(at(0), audio(8), 2);
        assert_eq!(g.advise(at(1), audio(0), 2), Advice::Run(2), "new engine");
    }

    #[test]
    fn a_crowded_audio_keeps_one_thread_across_windows_until_it_stops() {
        let mut g = Governor::default();
        for s in 0..4 {
            assert_eq!(g.advise(at(s), audio(0), 1), Advice::Run(1));
            g.ran();
        }
        assert_eq!(
            g.advise(at(5), audio(0), 2),
            Advice::Run(2),
            "back to the plan"
        );
    }

    #[test]
    fn there_is_always_a_thread() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), audio(0), 0), Advice::Run(1));
    }

    #[test]
    fn a_busy_audio_gets_the_window_on_one_thread_before_any_dropout() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), loaded(700), 4), Advice::Run(4));
        assert_eq!(g.advise(at(1), loaded(BUSY_PERMILLE), 4), Advice::Run(1));
        g.ran();
        assert_eq!(
            g.advise(at(2), loaded(600), 4),
            Advice::Run(4),
            "calm again"
        );
    }

    #[test]
    fn an_audio_near_its_limit_holds_the_window_back_first() {
        let mut g = Governor::default();
        g.advise(at(0), loaded(0), 4);
        assert_eq!(
            g.advise(at(1), loaded(NEAR_PERMILLE), 4),
            Advice::Wait(EASE)
        );
        assert!(matches!(g.advise(at(1), loaded(950), 4), Advice::Wait(_)));
    }

    #[test]
    fn a_load_that_stays_high_holds_each_window_back_once_only() {
        let mut g = Governor::default();
        g.advise(at(0), loaded(950), 4);
        // After the hold the window runs, on one thread, however high.
        assert_eq!(g.advise(at(1), loaded(980), 4), Advice::Run(1));
        assert_eq!(g.advise(at(1), loaded(980), 4), Advice::Run(1));
        g.ran();
        assert_eq!(
            g.advise(at(2), loaded(980), 4),
            Advice::Wait(EASE),
            "next window"
        );
    }

    #[test]
    fn a_dropout_still_pauses_for_the_whole_back_off() {
        let mut g = Governor::default();
        g.advise(at(0), loaded(0), 4);
        let mut dropped = loaded(950);
        dropped.dropouts = 1;
        assert_eq!(g.advise(at(1), dropped, 4), Advice::Wait(BACK_OFF));
        assert!(matches!(g.advise(at(2), dropped, 4), Advice::Wait(_)));
        assert_eq!(
            g.advise(at(3), dropped, 4),
            Advice::Wait(EASE),
            "then eases"
        );
    }

    fn hist(loads: &[(u64, usize)]) -> LoadHistogram {
        let mut h = LoadHistogram::default();
        for &(load, n) in loads {
            for _ in 0..n {
                h.record(load);
            }
        }
        h
    }

    #[test]
    fn the_load_watch_gives_the_p99_of_the_last_whole_window() {
        let mut w = LoadWatch::default();
        let t = at(0);
        let first = hist(&[(400, 1000)]);
        assert_eq!(w.observe(t, &first), 0, "nothing whole yet");
        assert_eq!(w.observe(t + LOAD_WINDOW / 2, &first), 0);
        // The next half second: 98 % of the callbacks at 40 %, 2 % at 92 %.
        let second = hist(&[(400, 1000 + 98), (920, 2)]);
        let p99 = w.observe(t + LOAD_WINDOW, &second);
        assert!((925..=950).contains(&p99), "{p99}");
        // A calm half second after it brings it down.
        let third = hist(&[(400, 1000 + 98 + 100), (920, 2)]);
        assert_eq!(w.observe(t + 2 * LOAD_WINDOW, &third), 425);
    }
}
