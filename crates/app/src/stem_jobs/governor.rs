//! How hard the realtime separation may work: it gives way to the audio.
//!
//! A dropout the engine counts while a job runs is judged by [`judge`]:
//! the separation is held back for a short [`HOLD`] only when a window ran
//! just before it (the separator was working when it came), every deck has
//! stems well ahead of its playhead (more than [`EDGE`]: a hold there would
//! only make a deck play the mix) and no hold came in the last
//! [`ONE_HOLD_PER`] (dropouts come in bursts, and holding again does not end
//! them). Whatever the verdict, a window that ran into a dropout makes the
//! next one run on one thread; then the job goes back to the threads the
//! device allows (`fades_separate::threads_for_audio`, which is already one
//! thread while two decks play or a playing deck has keylock on: the caller
//! passes that count, so it holds across windows).
//!
//! It also eases off before a dropout, from the audio's recent load (the
//! p99 of the last half second's callbacks, [`LoadWatch`]): a busy audio
//! gets the next window on one thread ([`BUSY_PERMILLE`]); an audio near its
//! limit ([`NEAR_PERMILLE`]) gets the window held back for [`EASE`] first,
//! once per window and not at the edge, so a load that stays high without
//! the separation does not starve it: the window then runs, on one thread.

use std::time::{Duration, Instant};

use fades_engine::load_hist::LoadHistogram;

/// How long the job is held back after a dropout it may have caused.
pub const HOLD: Duration = Duration::from_millis(300);

/// Below this many seconds of stems ahead of the deck that runs out first
/// (in playing time) the job is never held back: the hold and the next
/// window (up to about 0.9 s on the slowest device) would use them up.
pub const EDGE: Duration = Duration::from_millis(1500);

/// At most one hold this often: a dropout sooner after a hold is not held.
pub const ONE_HOLD_PER: Duration = Duration::from_secs(5);

/// A dropout seen this soon after a window ended counts as one that came
/// while the separator worked (the app passes the count on every frame).
pub const AFTER_WINDOW: Duration = Duration::from_millis(250);

/// The dropouts that were not held are told in the log at most this often.
const TELL_EVERY: Duration = Duration::from_secs(2);

/// From this recent load (p99, permille of the callback's budget) the next
/// window runs on one thread.
pub const BUSY_PERMILLE: u64 = 750;

/// From this recent load the next window waits [`EASE`] before it runs.
pub const NEAR_PERMILLE: u64 = 900;

/// How long a window waits when the audio is near its limit.
pub const EASE: Duration = Duration::from_millis(500);

/// How long the audio's load is watched for each look ([`LoadWatch`]).
pub const LOAD_WINDOW: Duration = Duration::from_millis(500);

/// The Diagnose recorder's mark for each dropout verdict; its value is
/// [`Verdict::code`].
const VERDICT_MARK: &str = "stems dropout verdict";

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

/// What is known when a dropout is seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dropout {
    /// How long ago the last window ended; `None`: no window ran since the
    /// job began, or the job is being held back now.
    pub window_ago: Option<Duration>,
    /// Seconds until the deck that runs out of stems first reaches their end
    /// (`realtime_stems::Need::deadline_s`).
    pub deadline_s: f64,
    /// How long ago the last hold began; `None`: none yet.
    pub held_ago: Option<Duration>,
}

/// What a dropout leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The separator was not running (held back, or between jobs): holding
    /// it cannot help.
    NotRunning,
    /// A deck's stems are near their end: a hold would make it play the mix.
    AtEdge,
    /// A hold began less than [`ONE_HOLD_PER`] ago.
    HeldRecently,
    /// Held back for [`HOLD`].
    Hold,
}

impl Verdict {
    /// The value of its mark in the Diagnose recorder's files.
    pub fn code(self) -> i64 {
        match self {
            Verdict::NotRunning => 0,
            Verdict::Hold => 1,
            Verdict::AtEdge => 2,
            Verdict::HeldRecently => 3,
        }
    }
}

/// The rule for a dropout seen while a job runs.
pub fn judge(d: Dropout) -> Verdict {
    if d.window_ago.is_none_or(|ago| ago > AFTER_WINDOW) {
        Verdict::NotRunning
    } else if d.deadline_s < EDGE.as_secs_f64() {
        Verdict::AtEdge
    } else if d.held_ago.is_some_and(|ago| ago < ONE_HOLD_PER) {
        Verdict::HeldRecently
    } else {
        Verdict::Hold
    }
}

/// The dropouts that were not held, until the log tells them.
#[derive(Debug, Default)]
struct Untold {
    not_running: u64,
    at_edge: u64,
    held_recently: u64,
    /// The stems ahead at the last dropout at the edge.
    edge_s: f64,
    /// When the log last told them.
    told: Option<Instant>,
}

impl Untold {
    fn count(&mut self, verdict: Verdict, dropouts: u64, deadline_s: f64) {
        match verdict {
            Verdict::NotRunning => self.not_running += dropouts,
            Verdict::AtEdge => {
                self.at_edge += dropouts;
                self.edge_s = deadline_s;
            }
            Verdict::HeldRecently => self.held_recently += dropouts,
            Verdict::Hold => {}
        }
    }

    /// The log line for what is counted, when there is one to tell at `now`
    /// (`None` before [`TELL_EVERY`] passed since the last, unless forced).
    fn tell(&mut self, now: Instant, force: bool) -> Option<String> {
        if self.not_running + self.at_edge + self.held_recently == 0 {
            return None;
        }
        if !force
            && self
                .told
                .is_some_and(|t| now.duration_since(t) < TELL_EVERY)
        {
            return None;
        }
        let line = untold_line(
            self.not_running,
            self.at_edge,
            self.edge_s,
            self.held_recently,
        );
        *self = Untold {
            told: Some(now),
            ..Untold::default()
        };
        Some(line)
    }
}

/// The log line for dropouts that were not held.
fn untold_line(not_running: u64, at_edge: u64, edge_s: f64, held_recently: u64) -> String {
    let mut parts = Vec::new();
    if not_running > 0 {
        parts.push(format!("{not_running} while the separator was not running"));
    }
    if at_edge > 0 {
        parts.push(format!(
            "{at_edge} at the edge (stems {edge_s:.1} s ahead, under {:.1} s: a hold would make a deck play the mix)",
            EDGE.as_secs_f64()
        ));
    }
    if held_recently > 0 {
        parts.push(format!(
            "{held_recently} within {} s of the last hold",
            ONE_HOLD_PER.as_secs()
        ));
    }
    format!(
        "realtime stems: audio dropouts not held: {}",
        parts.join(", ")
    )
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
    /// When the last window ended.
    window_end: Option<Instant>,
    /// When the last hold after a dropout began.
    held: Option<Instant>,
    untold: Untold,
}

impl Governor {
    /// What to do at `now`. `threads`: what the device allows when nothing
    /// is wrong. `deadline_s`: seconds until the deck that runs out of
    /// stems first reaches their end.
    pub fn advise(
        &mut self,
        now: Instant,
        audio: Audio,
        threads: usize,
        deadline_s: f64,
    ) -> Advice {
        let new = self
            .seen
            .replace(audio.dropouts)
            .map_or(0, |before| audio.dropouts.saturating_sub(before));
        if new > 0
            && let Some(advice) = self.dropout(now, new, deadline_s)
        {
            return advice;
        }
        if let Some(line) = self.untold.tell(now, false) {
            log::info!("{line}");
        }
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
        }
        match pressure(audio.load_permille) {
            Pressure::Near if !self.eased && deadline_s >= EDGE.as_secs_f64() => {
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

    /// `new` dropouts were seen at `now`: the advice when the job is held
    /// back for them.
    fn dropout(&mut self, now: Instant, new: u64, deadline_s: f64) -> Option<Advice> {
        let facts = Dropout {
            window_ago: self
                .window_end
                .filter(|_| self.resume_at.is_none())
                .map(|end| now.saturating_duration_since(end)),
            deadline_s,
            held_ago: self.held.map(|at| now.saturating_duration_since(at)),
        };
        let verdict = judge(facts);
        crate::spikes::mark(VERDICT_MARK, verdict.code());
        self.untold.count(verdict, new, deadline_s);
        match verdict {
            Verdict::NotRunning => None,
            Verdict::AtEdge | Verdict::HeldRecently => {
                self.single = true;
                None
            }
            Verdict::Hold => {
                if let Some(line) = self.untold.tell(now, true) {
                    log::info!("{line}");
                }
                self.held = Some(now);
                self.resume_at = Some(now + HOLD);
                self.easing = false;
                log::warn!(
                    "realtime stems: audio dropout (+{new}) during a window, holding the separation for {} ms (stems {deadline_s:.1} s ahead); next window on one thread",
                    HOLD.as_millis()
                );
                Some(Advice::Wait(HOLD))
            }
        }
    }

    /// A window ran, ending at `now`: the next one may use all the threads
    /// again.
    pub fn ran(&mut self, now: Instant) {
        self.single = false;
        self.eased = false;
        self.window_end = Some(now);
    }

    /// No job runs: dropouts counted meanwhile are not the job's.
    pub fn idle(&mut self) {
        self.seen = None;
        self.window_end = None;
        if let Some(line) = self.untold.tell(Instant::now(), true) {
            log::info!("{line}");
        }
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

    /// Stems far ahead of every deck.
    const ROOMY: f64 = 30.0;

    fn at_ms(ms: u64) -> Instant {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *START.get_or_init(Instant::now) + Duration::from_millis(ms)
    }

    fn at(s: u64) -> Instant {
        at_ms(1000 * s)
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

    /// A governor whose job ran a window that ended at `ms`, with `dropouts`
    /// counted so far.
    fn after_window(ms: u64, dropouts: u64) -> Governor {
        let mut g = Governor::default();
        assert_eq!(
            g.advise(at_ms(0), audio(dropouts), 2, ROOMY),
            Advice::Run(2)
        );
        g.ran(at_ms(ms));
        g
    }

    fn facts(window_ago_ms: Option<u64>, deadline_s: f64, held_ago_s: Option<u64>) -> Dropout {
        Dropout {
            window_ago: window_ago_ms.map(Duration::from_millis),
            deadline_s,
            held_ago: held_ago_s.map(Duration::from_secs),
        }
    }

    #[test]
    fn the_rule_holds_only_a_running_separator_with_room_and_no_recent_hold() {
        assert_eq!(judge(facts(Some(10), ROOMY, None)), Verdict::Hold);
        assert_eq!(judge(facts(Some(10), ROOMY, Some(6))), Verdict::Hold);
        assert_eq!(judge(facts(None, ROOMY, None)), Verdict::NotRunning);
        assert_eq!(
            judge(facts(Some(1200), ROOMY, None)),
            Verdict::NotRunning,
            "the window ended long before"
        );
        assert_eq!(judge(facts(Some(10), 1.0, None)), Verdict::AtEdge);
        assert_eq!(judge(facts(Some(10), 0.0, None)), Verdict::AtEdge);
        assert_eq!(
            judge(facts(Some(10), ROOMY, Some(2))),
            Verdict::HeldRecently
        );
        assert_eq!(
            judge(facts(None, 0.0, Some(1))),
            Verdict::NotRunning,
            "not running wins"
        );
    }

    #[test]
    fn the_verdicts_have_distinct_marks() {
        let codes = [
            Verdict::NotRunning,
            Verdict::Hold,
            Verdict::AtEdge,
            Verdict::HeldRecently,
        ]
        .map(Verdict::code);
        assert_eq!(codes, [0, 1, 2, 3]);
    }

    #[test]
    fn without_dropouts_the_job_runs_on_the_threads_of_the_device() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), audio(5), 2, ROOMY), Advice::Run(2));
        assert_eq!(g.advise(at(1), audio(5), 2, ROOMY), Advice::Run(2));
        assert_eq!(
            g.advise(at(2), audio(5), 5, ROOMY),
            Advice::Run(5),
            "it follows"
        );
    }

    #[test]
    fn what_was_counted_before_the_job_is_not_a_dropout() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), audio(40), 2, ROOMY), Advice::Run(2));
        let mut g = after_window(500, 1);
        g.idle();
        assert_eq!(g.advise(at(9), audio(30), 2, ROOMY), Advice::Run(2));
    }

    #[test]
    fn a_dropout_with_plenty_of_stems_holds_one_short_while_then_one_thread() {
        let mut g = after_window(600, 0);
        assert_eq!(g.advise(at_ms(610), audio(1), 4, ROOMY), Advice::Wait(HOLD));
        assert_eq!(
            g.advise(at_ms(710), audio(1), 4, ROOMY),
            Advice::Wait(Duration::from_millis(200))
        );
        assert_eq!(g.advise(at_ms(910), audio(1), 4, ROOMY), Advice::Run(1));
        assert_eq!(
            g.advise(at_ms(910), audio(1), 4, ROOMY),
            Advice::Run(1),
            "until it ran"
        );
        g.ran(at_ms(1500));
        assert_eq!(g.advise(at_ms(1500), audio(1), 4, ROOMY), Advice::Run(4));
    }

    #[test]
    fn a_dropout_at_the_edge_is_not_held_but_the_next_window_gets_one_thread() {
        let mut g = after_window(600, 0);
        assert_eq!(g.advise(at_ms(610), audio(1), 4, 0.8), Advice::Run(1));
        g.ran(at_ms(1300));
        assert_eq!(g.advise(at_ms(1300), audio(1), 4, 2.0), Advice::Run(4));
        // Plenty of room again: this one is held.
        g.ran(at_ms(1900));
        assert_eq!(
            g.advise(at_ms(1900), audio(2), 4, ROOMY),
            Advice::Wait(HOLD)
        );
    }

    #[test]
    fn repeated_dropouts_hold_once_per_five_seconds() {
        let mut g = after_window(600, 0);
        assert_eq!(g.advise(at_ms(600), audio(1), 4, ROOMY), Advice::Wait(HOLD));
        assert_eq!(g.advise(at_ms(900), audio(1), 4, ROOMY), Advice::Run(1));
        // The burst goes on: each window that runs into it goes on one
        // thread, without another hold.
        let mut dropouts = 1;
        let mut end = 1500;
        while end < 5600 {
            g.ran(at_ms(end));
            dropouts += 3;
            assert_eq!(
                g.advise(at_ms(end), audio(dropouts), 4, ROOMY),
                Advice::Run(1),
                "at {end} ms"
            );
            end += 600;
        }
        // Five seconds after the hold, the next is held again.
        g.ran(at_ms(5700));
        assert_eq!(
            g.advise(at_ms(5700), audio(dropouts + 1), 4, ROOMY),
            Advice::Wait(HOLD)
        );
    }

    #[test]
    fn dropouts_during_the_hold_do_not_extend_it() {
        let mut g = after_window(600, 0);
        g.advise(at_ms(600), audio(1), 2, ROOMY);
        assert_eq!(
            g.advise(at_ms(700), audio(9), 2, ROOMY),
            Advice::Wait(Duration::from_millis(200))
        );
        assert_eq!(g.advise(at_ms(900), audio(12), 2, ROOMY), Advice::Run(1));
    }

    #[test]
    fn a_dropout_while_no_window_ran_lately_is_not_held() {
        // The window ended a second before: the separator was waiting.
        let mut g = after_window(600, 0);
        assert_eq!(g.advise(at_ms(1600), audio(1), 4, ROOMY), Advice::Run(4));
        // Before the job's first window.
        let mut g = Governor::default();
        g.advise(at(0), audio(0), 4, ROOMY);
        assert_eq!(g.advise(at_ms(100), audio(1), 4, ROOMY), Advice::Run(4));
    }

    #[test]
    fn a_counter_that_went_down_is_not_a_dropout() {
        let mut g = after_window(500, 8);
        assert_eq!(
            g.advise(at_ms(500), audio(0), 2, ROOMY),
            Advice::Run(2),
            "new engine"
        );
    }

    #[test]
    fn a_crowded_audio_keeps_one_thread_across_windows_until_it_stops() {
        let mut g = Governor::default();
        for s in 0..4 {
            assert_eq!(g.advise(at(s), audio(0), 1, ROOMY), Advice::Run(1));
            g.ran(at(s));
        }
        assert_eq!(
            g.advise(at(5), audio(0), 2, ROOMY),
            Advice::Run(2),
            "back to the plan"
        );
    }

    #[test]
    fn there_is_always_a_thread() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), audio(0), 0, ROOMY), Advice::Run(1));
    }

    #[test]
    fn a_busy_audio_gets_the_window_on_one_thread_before_any_dropout() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), loaded(700), 4, ROOMY), Advice::Run(4));
        assert_eq!(
            g.advise(at(1), loaded(BUSY_PERMILLE), 4, ROOMY),
            Advice::Run(1)
        );
        g.ran(at(1));
        assert_eq!(
            g.advise(at(2), loaded(600), 4, ROOMY),
            Advice::Run(4),
            "calm again"
        );
    }

    #[test]
    fn an_audio_near_its_limit_holds_the_window_back_first() {
        let mut g = Governor::default();
        g.advise(at(0), loaded(0), 4, ROOMY);
        assert_eq!(
            g.advise(at(1), loaded(NEAR_PERMILLE), 4, ROOMY),
            Advice::Wait(EASE)
        );
        assert!(matches!(
            g.advise(at(1), loaded(950), 4, ROOMY),
            Advice::Wait(_)
        ));
    }

    #[test]
    fn an_audio_near_its_limit_at_the_edge_runs_on_one_thread_at_once() {
        let mut g = Governor::default();
        assert_eq!(g.advise(at(0), loaded(950), 4, 0.5), Advice::Run(1));
    }

    #[test]
    fn a_load_that_stays_high_holds_each_window_back_once_only() {
        let mut g = Governor::default();
        g.advise(at(0), loaded(950), 4, ROOMY);
        // After the hold the window runs, on one thread, however high.
        assert_eq!(g.advise(at(1), loaded(980), 4, ROOMY), Advice::Run(1));
        assert_eq!(g.advise(at(1), loaded(980), 4, ROOMY), Advice::Run(1));
        g.ran(at(1));
        assert_eq!(
            g.advise(at(2), loaded(980), 4, ROOMY),
            Advice::Wait(EASE),
            "next window"
        );
    }

    #[test]
    fn a_dropout_holds_then_the_audio_near_its_limit_eases() {
        let mut g = Governor::default();
        g.advise(at_ms(0), loaded(0), 4, ROOMY);
        g.ran(at_ms(600));
        let mut dropped = loaded(950);
        dropped.dropouts = 1;
        assert_eq!(g.advise(at_ms(600), dropped, 4, ROOMY), Advice::Wait(HOLD));
        assert_eq!(
            g.advise(at_ms(900), dropped, 4, ROOMY),
            Advice::Wait(EASE),
            "then eases"
        );
    }

    #[test]
    fn the_dropouts_not_held_are_told_together_at_most_every_two_seconds() {
        let mut u = Untold::default();
        u.count(Verdict::NotRunning, 3, ROOMY);
        let first = u.tell(at_ms(0), false).expect("the first is told at once");
        assert_eq!(
            first,
            "realtime stems: audio dropouts not held: 3 while the separator was not running"
        );
        u.count(Verdict::AtEdge, 1, 0.4);
        u.count(Verdict::HeldRecently, 2, ROOMY);
        assert_eq!(u.tell(at_ms(1000), false), None, "too soon");
        let line = u.tell(at_ms(2000), false).expect("two seconds on");
        assert_eq!(
            line,
            "realtime stems: audio dropouts not held: 1 at the edge (stems 0.4 s ahead, under 1.5 s: a hold would make a deck play the mix), 2 within 5 s of the last hold"
        );
        assert_eq!(u.tell(at_ms(9000), true), None, "nothing left");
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
