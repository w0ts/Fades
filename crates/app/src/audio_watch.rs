//! Device calls that can wait on the system for as long as it likes (a USB
//! interface going away leaves `CoreAudio` and `CoreMIDI` calls hanging) run on
//! a thread of their own, so the screen never waits for one. The UI hands
//! the worker one call at a time and polls for its answer each frame; while a
//! call is out, the audio shows as lost. A call that never returns keeps the
//! worker busy for good: nothing queues behind it, and the log says so once.
//! A call that panics is a failed call: the worker is free again.
//!
//! `note` keeps the names of the last device calls for the UI watchdog, so a
//! frozen screen says what it was waiting for.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::support::crash::survive;

/// A call still out after this is logged, once.
pub(crate) const SLOW_CALL: Duration = Duration::from_secs(5);
/// How many device calls the watchdog can name.
const REMEMBERED: usize = 4;

type Calls = VecDeque<(Instant, &'static str)>;

static RECENT: Mutex<Calls> = Mutex::new(VecDeque::new());

fn remember(calls: &mut Calls, at: Instant, what: &'static str) {
    if calls.len() == REMEMBERED {
        calls.pop_front();
    }
    calls.push_back((at, what));
}

fn describe(calls: &Calls, now: Instant) -> String {
    if calls.is_empty() {
        return "none".to_owned();
    }
    calls
        .iter()
        .map(|(at, what)| {
            format!(
                "{what} {:.1} s ago",
                now.saturating_duration_since(*at).as_secs_f64()
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Records that a device call (audio or MIDI) is about to start.
pub(crate) fn note(what: &'static str) {
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    remember(&mut recent, Instant::now(), what);
}

/// The last device calls, newest last, each with its age: "listing the audio
/// devices 12.3 s ago".
pub(crate) fn recent(now: Instant) -> String {
    describe(&RECENT.lock().unwrap_or_else(PoisonError::into_inner), now)
}

type Job<R> = Box<dyn FnOnce() -> R + Send>;

/// One call out at a time to a thread that runs them.
#[derive(Debug)]
pub(crate) struct Worker<R> {
    name: &'static str,
    calls: Option<Sender<Job<R>>>,
    /// `None`: the call panicked.
    answers: Receiver<Option<R>>,
    answers_to: Sender<Option<R>>,
    out: Option<Out>,
    /// The last call panicked (`take_failure`).
    failed: bool,
}

#[derive(Debug)]
struct Out {
    what: &'static str,
    since: Instant,
    told: bool,
}

impl<R: Send + 'static> Worker<R> {
    /// The thread starts with the first call.
    pub(crate) fn new(name: &'static str) -> Self {
        let (answers_to, answers) = mpsc::channel();
        Self {
            name,
            calls: None,
            answers,
            answers_to,
            out: None,
            failed: false,
        }
    }

    fn spawn(&self) -> Option<Sender<Job<R>>> {
        let (calls, jobs) = mpsc::channel::<Job<R>>();
        let answers = self.answers_to.clone();
        let spawned = std::thread::Builder::new()
            .name(self.name.to_owned())
            .spawn(move || {
                for job in jobs {
                    let mut answer = None;
                    survive(|| answer = Some(job()));
                    if answers.send(answer).is_err() {
                        return;
                    }
                }
            });
        match spawned {
            Ok(_) => Some(calls),
            Err(e) => {
                log::error!("cannot start the {}: {e}", self.name);
                None
            }
        }
    }

    /// Whether a call is out.
    pub(crate) fn busy(&self) -> bool {
        self.out.is_some()
    }

    /// Hands `call` to the thread and returns at once. `false`, and `call`
    /// dropped without running, while another is out (or the thread is
    /// gone). `what` is what the log and the watchdog say about it.
    pub(crate) fn submit(
        &mut self,
        what: &'static str,
        call: impl FnOnce() -> R + Send + 'static,
    ) -> bool {
        if self.out.is_some() {
            return false;
        }
        if self.calls.is_none() {
            self.calls = self.spawn();
        }
        let sent = self
            .calls
            .as_ref()
            .is_some_and(|calls| calls.send(Box::new(call)).is_ok());
        if !sent {
            // The thread is gone: a new one next time.
            self.calls = None;
            return false;
        }
        note(what);
        self.out = Some(Out {
            what,
            since: Instant::now(),
            told: false,
        });
        true
    }

    /// The answer to the call out, once it arrived. Also tells the log, once,
    /// of a call that takes long.
    pub(crate) fn poll(&mut self) -> Option<R> {
        match self.answers.try_recv() {
            Ok(answer) => {
                let out = self.out.take();
                if answer.is_none() {
                    self.failed = true;
                    log::error!(
                        "audio device call failed: {}",
                        out.map_or("unknown", |o| o.what)
                    );
                }
                return answer;
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
        }
        if let Some(out) = &mut self.out
            && !out.told
            && out.since.elapsed() >= SLOW_CALL
        {
            out.told = true;
            log::warn!("audio device call is taking long: {}", out.what);
        }
        None
    }

    /// Whether a call ended without an answer (a panic) since this was
    /// last asked.
    pub(crate) fn take_failure(&mut self) -> bool {
        std::mem::take(&mut self.failed)
    }
}

/// What the worker brought back.
#[derive(Debug)]
pub(crate) enum Done {
    /// Whether the wanted output device is there.
    Present(bool),
    /// The stream opened again, or why not.
    Reopened(Box<Result<fades_engine::Reopened, fades_engine::Error>>),
    /// The streams are closed on purpose (`audio_rest`, or the app sleeps).
    Closed,
    /// The inputs opened (or not), or closed (`App::follow_input_readers`).
    Inputs(Box<fades_engine::InputsDone>),
    /// The new engine (or why there is none) and whether the device is
    /// missing.
    Started(Box<Started>),
}

pub(crate) type Started = (Result<fades_engine::Engine, String>, bool);

/// Who asked for a reopen: the watch for a returning device (it tries again
/// at its next check), a change of the device (it restarts the audio), or
/// something that needs the device that was let go of (as the watch, and no
/// device was lost: a deck started meanwhile plays on a new engine too).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    Watch,
    Change,
    Rest,
}

/// What the decks held when the engine they ran on was given up: the states
/// to put back on the next engine (`DeckView::keep` and `adopt`). Kept until
/// an engine comes, so a start that fails does not forget them.
#[derive(Debug, Default)]
pub(crate) struct KeptDecks {
    pub(crate) states: Option<[fades_engine::DeckState; fades_engine::SLOTS]>,
    /// Commands for a frame or two after the load (`later_commands`), and the
    /// frames still to wait.
    pub(crate) later: Vec<fades_engine::Command>,
    pub(crate) wait_frames: u8,
    /// A recording ran when the audio restarted: it goes on in a new file
    /// once an engine runs again.
    pub(crate) record_again: bool,
}

/// The audio device's calls: one at a time on the worker, with what waits
/// for it. The app shows the audio as lost meanwhile.
#[derive(Debug)]
pub(crate) struct AudioDevice {
    pub(crate) worker: Worker<Done>,
    pub(crate) checked: Instant,
    /// Lists the output devices (a test swaps it).
    pub(crate) list: fn() -> Vec<String>,
    /// Starts an engine (a test swaps it).
    pub(crate) start: fn(&fades_engine::Config) -> Started,
    /// A restart asked while a call was out, and who asked.
    pub(crate) restart_waits: Option<Origin>,
    /// A change of the device asked while a call was out.
    pub(crate) change_waits: bool,
    /// Who the reopen or restart out belongs to.
    pub(crate) origin: Origin,
    /// Tries in a row that found the device not ready (the next look waits
    /// longer: `backoff`).
    pub(crate) failures: u32,
    /// The loss of the audio was told to the person (once per loss).
    pub(crate) told_lost: bool,
    /// When the app last switched the audio session itself (`OWN_SWITCH`):
    /// the output it drops comes back without a word.
    pub(crate) own_switch: Option<Instant>,
    /// What the decks held when the audio was lost, for the engine that
    /// comes next (`Kept`): the audio restarts without unloading them.
    pub(crate) kept: KeptDecks,
    /// Whether anything reads the inputs (`inputs_wanted`), as of the last
    /// frame: a new engine starts with them open or closed.
    pub(crate) inputs_wanted: bool,
    /// What opening the inputs does to the output; the tests set it.
    pub(crate) opening_inputs: crate::inputs_wanted::Opening,
    /// When the device is let go of and taken again.
    pub(crate) rest: crate::audio_rest::Machine,
}

impl Default for AudioDevice {
    fn default() -> Self {
        Self {
            worker: Worker::new("audio-device"),
            checked: Instant::now(),
            list: fades_engine::output_devices,
            start: crate::app::start_engine,
            restart_waits: None,
            change_waits: false,
            origin: Origin::Watch,
            failures: 0,
            told_lost: false,
            own_switch: None,
            kept: KeptDecks::default(),
            inputs_wanted: false,
            opening_inputs: crate::inputs_wanted::Opening::HERE,
            rest: crate::audio_rest::Machine::default(),
        }
    }
}

impl AudioDevice {
    /// Whether the next check of a missing device is due.
    pub(crate) fn check_due(&self, every: Duration) -> bool {
        !self.worker.busy() && self.checked.elapsed() >= backoff(every, self.failures)
    }
}

/// The longest wait between two looks for a device that is not ready.
/// How long after the app switched the audio session itself a dropped
/// output is its own doing (the switch and the reopen take about a second).
pub(crate) const OWN_SWITCH: Duration = Duration::from_secs(3);

/// Whether the app switched the audio session itself within `OWN_SWITCH`.
pub(crate) fn own_switch_recent(at: Option<Instant>) -> bool {
    at.is_some_and(|at| at.elapsed() < OWN_SWITCH)
}

const BACKOFF_MAX: Duration = Duration::from_secs(16);

/// How long to wait before the next look after `failures` in a row: `every`
/// doubled for each, up to `BACKOFF_MAX`.
pub(crate) fn backoff(every: Duration, failures: u32) -> Duration {
    every
        .saturating_mul(1_u32.checked_shl(failures).unwrap_or(u32::MAX))
        .min(BACKOFF_MAX.max(every))
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_session_switch_is_the_apps_own_doing_for_a_moment() {
        assert!(!own_switch_recent(None));
        assert!(own_switch_recent(Some(Instant::now())));
        let long_ago = Instant::now().checked_sub(OWN_SWITCH + Duration::from_secs(1));
        assert!(!own_switch_recent(long_ago));
    }

    use super::*;
    use std::sync::mpsc::sync_channel;
    use std::time::Instant;

    fn wait<R: Send + 'static>(worker: &mut Worker<R>) -> R {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(answer) = worker.poll() {
                return answer;
            }
            assert!(Instant::now() < until, "no answer");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_call_is_answered_once_and_frees_the_worker() {
        let mut worker = Worker::new("test-worker");
        assert!(worker.submit("adding", || 2 + 2));
        assert!(worker.busy());
        assert_eq!(wait(&mut worker), 4);
        assert!(!worker.busy());
        assert_eq!(worker.poll(), None, "applied once");
        assert!(worker.submit("again", || 5));
        assert_eq!(wait(&mut worker), 5);
    }

    #[test]
    fn a_blocked_call_returns_to_the_ui_at_once_and_keeps_the_worker_busy() {
        let (release, blocked) = sync_channel::<()>(0);
        let mut worker = Worker::new("test-blocked");
        let started = Instant::now();
        assert!(worker.submit("blocking", move || {
            let _ = blocked.recv_timeout(Duration::from_secs(60));
            1
        }));
        assert_eq!(worker.poll(), None);
        assert!(!worker.submit("second", || 2), "one call out at a time");
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the UI side never waited for the call"
        );
        assert!(worker.busy(), "lost until the call comes back");
        release.send(()).unwrap();
        assert_eq!(wait(&mut worker), 1);
        assert!(worker.submit("third", || 3), "free again");
        assert_eq!(wait(&mut worker), 3);
    }

    #[test]
    fn a_call_that_panics_fails_and_frees_the_worker() {
        let mut worker = Worker::<u8>::new("test-panic");
        assert!(worker.submit("panicking", || panic!("a driver's bug")));
        let until = Instant::now() + Duration::from_secs(60);
        while worker.busy() {
            assert_eq!(worker.poll(), None, "there is no answer");
            assert!(Instant::now() < until, "busy for good");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(worker.take_failure());
        assert!(!worker.take_failure(), "told once");
        assert!(worker.submit("the next", || 7));
        assert_eq!(wait(&mut worker), 7);
        assert!(!worker.take_failure());
    }

    #[test]
    fn a_slow_call_is_told_once() {
        let (release, blocked) = sync_channel::<()>(0);
        let mut worker = Worker::new("test-slow");
        assert!(worker.submit("slow", move || {
            let _ = blocked.recv();
            0
        }));
        if let Some(out) = &mut worker.out {
            out.since = Instant::now().checked_sub(SLOW_CALL).unwrap();
        }
        assert_eq!(worker.poll(), None);
        assert!(worker.out.as_ref().is_some_and(|o| o.told));
        release.send(()).unwrap();
        wait(&mut worker);
    }

    #[test]
    fn the_wait_between_looks_doubles_up_to_a_limit() {
        let every = Duration::from_secs(2);
        let waits: Vec<u64> = (0..6).map(|n| backoff(every, n).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 16, 16]);
        assert_eq!(backoff(every, 200), BACKOFF_MAX, "no overflow");
    }

    #[test]
    fn a_dead_thread_is_replaced() {
        let mut worker = Worker::<u8>::new("test-dead");
        worker.calls = None;
        assert!(worker.submit("after the loss", || 7));
        assert_eq!(wait(&mut worker), 7);
    }

    #[test]
    fn the_last_calls_are_named_with_their_age() {
        let mut calls = Calls::new();
        let start = Instant::now();
        assert_eq!(describe(&calls, start), "none");
        for what in ["one", "two", "three", "four", "five"] {
            remember(&mut calls, start, what);
        }
        let said = describe(&calls, start + Duration::from_secs(12));
        assert!(said.starts_with("two 12.0 s ago"), "{said}");
        assert!(said.ends_with("five 12.0 s ago"), "{said}");
        assert!(!said.contains("one"), "only the last few: {said}");
    }
}
