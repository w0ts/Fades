//! Timing of the channel workers, for finding why a callback misses its
//! deadline (`channel_workers`): how long a worker takes to start a channel
//! after the audio thread sent it, how long it renders, and how long the
//! audio thread waits for the last one. Atomics only on the audio and the
//! worker threads; a reporter thread (not real time) takes the numbers once
//! a second and writes one line to the log when a callback went over its
//! budget in that second.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, Weak};
use std::time::{Duration, Instant};

use fades_dsp::finite::{self, Place};

/// Workers with a slot of their own (a higher index shares the last).
pub(crate) const MAX_WORKERS: usize = 8;

/// Callbacks of the real stream (not the shadow engine's), their overruns
/// and the slowest, since the reporter last took them.
static CALLBACKS: AtomicU64 = AtomicU64::new(0);
static OVERRUNS: AtomicU64 = AtomicU64::new(0);
static WORST_NS: AtomicU64 = AtomicU64::new(0);
/// Streamed decks' misses (`fades_deck::streamed::misses`) when the
/// reporter last took them.
static MISSES_SEEN: AtomicU64 = AtomicU64::new(0);
/// Keylock starts prepared off the audio thread and taken
/// (`fades_deck::prepare::taken`), and those made in place instead
/// (`fallbacks`), when the reporter last took them.
static TAKEN_SEEN: AtomicU64 = AtomicU64::new(0);
static FALLBACKS_SEEN: AtomicU64 = AtomicU64::new(0);

/// Channels a worker did not bring back in time (`channel_workers`), and
/// the callbacks that were silent because one was out, ever.
static LATE: AtomicU64 = AtomicU64::new(0);
static SILENT: AtomicU64 = AtomicU64::new(0);

/// `channels` channels were not back in time.
pub(crate) fn note_late(channels: usize) {
    LATE.fetch_add(channels as u64, Ordering::Relaxed);
}

/// A callback was silent because a channel was still out.
pub(crate) fn note_silent_callback() {
    SILENT.fetch_add(1, Ordering::Relaxed);
}

/// What went wrong in the audio path, ever: blocks that were not numbers
/// (`fades_dsp::finite`, per place), late channels and silent callbacks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Faults {
    caught: [u64; Place::ALL.len()],
    late: u64,
    silent: u64,
}

impl Faults {
    fn now() -> Self {
        Self {
            caught: finite::caught(),
            late: LATE.load(Ordering::Relaxed),
            silent: SILENT.load(Ordering::Relaxed),
        }
    }

    /// What came since `seen`.
    fn since(&self, seen: &Self) -> Self {
        Self {
            caught: std::array::from_fn(|i| self.caught[i].saturating_sub(seen.caught[i])),
            late: self.late.saturating_sub(seen.late),
            silent: self.silent.saturating_sub(seen.silent),
        }
    }
}

/// The log line: only what there was.
impl std::fmt::Display for Faults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "audio faults:")?;
        for (place, blocks) in Place::ALL.iter().zip(self.caught) {
            if blocks > 0 {
                let place = place.name();
                write!(f, " {blocks} blocks not numbers, silenced ({place});")?;
            }
        }
        if self.late > 0 || self.silent > 0 {
            let (late, silent) = (self.late, self.silent);
            write!(f, " {late} channels late, {silent} silent callbacks;")?;
        }
        Ok(())
    }
}

/// The real stream's numbers of one second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Globals {
    pub callbacks: u64,
    pub overruns: u64,
    pub worst_ns: u64,
    /// Renders of a deck playing from flash that met a block not read yet
    /// (silence instead).
    pub stream_misses: u64,
    /// Keylock starts prepared off the audio thread and taken, and those
    /// made in place by a deck a preparer serves (late, stale or no set).
    pub prepared: u64,
    pub in_place: u64,
}

impl Globals {
    fn take() -> Self {
        Self {
            callbacks: CALLBACKS.swap(0, Ordering::Relaxed),
            overruns: OVERRUNS.swap(0, Ordering::Relaxed),
            worst_ns: WORST_NS.swap(0, Ordering::Relaxed),
            stream_misses: new_misses(fades_deck::streamed::misses(), &MISSES_SEEN),
            prepared: new_misses(fades_deck::prepare::taken(), &TAKEN_SEEN),
            in_place: new_misses(fades_deck::prepare::fallbacks(), &FALLBACKS_SEEN),
        }
    }
}

/// The misses since `seen`, of `all` so far; `seen` becomes `all`.
fn new_misses(all: u64, seen: &AtomicU64) -> u64 {
    all.saturating_sub(seen.swap(all, Ordering::Relaxed))
}

/// A real callback took `nanos` against a budget of `budget_ns`.
pub(crate) fn note_callback(nanos: u64, budget_ns: f64) {
    CALLBACKS.fetch_add(1, Ordering::Relaxed);
    WORST_NS.fetch_max(nanos, Ordering::Relaxed);
    if nanos as f64 > budget_ns {
        OVERRUNS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Count, sum and maximum of some durations in nanoseconds.
#[derive(Debug, Default)]
struct Acc {
    count: AtomicU64,
    sum: AtomicU64,
    max: AtomicU64,
}

impl Acc {
    fn add(&self, nanos: u64) {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.sum.fetch_add(nanos, Ordering::Relaxed);
        self.max.fetch_max(nanos, Ordering::Relaxed);
    }

    fn take(&self) -> Summary {
        Summary {
            count: self.count.swap(0, Ordering::Relaxed),
            sum: self.sum.swap(0, Ordering::Relaxed),
            max: self.max.swap(0, Ordering::Relaxed),
        }
    }
}

/// What an `Acc` held when taken.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub count: u64,
    pub sum: u64,
    pub max: u64,
}

impl Summary {
    fn mean_us(self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.sum as f64 / self.count as f64 / 1e3
        }
    }

    fn max_us(self) -> f64 {
        self.max as f64 / 1e3
    }
}

/// How late a worker started a channel at `now`. Its first channel since
/// it woke counts from `sent_at`, the audio thread's first push of the
/// block: that is the wake. A later one counts from `free_since`, when the
/// worker finished the one before: the time it waited in the queue meanwhile
/// is the worker being busy, not late. A `free_since` before `sent_at` (a
/// block before) counts from `sent_at`.
pub(crate) fn start_delay(now: u64, sent_at: u64, free_since: Option<u64>) -> u64 {
    let from = free_since.map_or(sent_at, |free| free.max(sent_at));
    now.saturating_sub(from)
}

/// One worker's side.
#[derive(Debug, Default)]
struct WorkerSide {
    /// How late the worker started each channel (`start_delay`).
    wake: Acc,
    run: Acc,
}

/// The counters of one `ChannelWorkers`.
#[derive(Debug)]
pub(crate) struct Times {
    epoch: Instant,
    pub(crate) sample_rate: u32,
    period_frames: u32,
    /// When the audio thread sent the block's first channel (ns from `epoch`).
    sent_at: AtomicU64,
    /// The audio thread's whole `render` while it sent channels to workers.
    render: Acc,
    /// Its wait for the workers after rendering its own share.
    wait: Acc,
    /// The `unpark` calls.
    unpark: Acc,
    /// Waits that spun long enough to start yielding the core.
    yields: AtomicU64,
    /// Renders that took longer than their block lasts.
    over: AtomicU64,
    workers: [WorkerSide; MAX_WORKERS],
}

impl Times {
    pub(crate) fn new(sample_rate: u32, period_frames: u32) -> Self {
        Self {
            epoch: Instant::now(),
            sample_rate,
            period_frames,
            sent_at: AtomicU64::new(0),
            render: Acc::default(),
            wait: Acc::default(),
            unpark: Acc::default(),
            yields: AtomicU64::new(0),
            over: AtomicU64::new(0),
            workers: Default::default(),
        }
    }

    /// Nanoseconds since the counters started.
    pub(crate) fn now(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    pub(crate) fn mark_sent(&self) {
        self.sent_at.store(self.now(), Ordering::Release);
    }

    pub(crate) fn unparked(&self, since: u64) {
        self.unpark.add(self.now().saturating_sub(since));
    }

    /// The audio thread waited from `since` until now: returns how long.
    pub(crate) fn waited(&self, since: u64) -> u64 {
        let took = self.now().saturating_sub(since);
        self.wait.add(took);
        took
    }

    pub(crate) fn yielded(&self) {
        self.yields.fetch_add(1, Ordering::Relaxed);
    }

    /// A render that sent channels to workers took from `since` until now,
    /// for a block of `frames` frames.
    pub(crate) fn rendered(&self, since: u64, frames: usize) {
        let took = self.now().saturating_sub(since);
        self.render.add(took);
        let budget = frames as f64 * 1e9 / f64::from(self.sample_rate.max(1));
        if took as f64 > budget {
            self.over.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Worker `index` starts a channel now, having finished another at
    /// `free_since` since it woke (`None`: its first): returns now and how
    /// late it started ([`start_delay`]).
    pub(crate) fn worker_started(&self, index: usize, free_since: Option<u64>) -> (u64, u64) {
        let now = self.now();
        let wake = start_delay(now, self.sent_at.load(Ordering::Acquire), free_since);
        self.workers[index.min(MAX_WORKERS - 1)].wake.add(wake);
        (now, wake)
    }

    /// Worker `index` finished the channel it started at `started`: returns
    /// now.
    pub(crate) fn worker_finished(&self, index: usize, started: u64) -> u64 {
        let now = self.now();
        self.workers[index.min(MAX_WORKERS - 1)]
            .run
            .add(now.saturating_sub(started));
        now
    }

    /// Takes everything counted since the last call.
    pub(crate) fn take(&self) -> Window {
        Window {
            render: self.render.take(),
            over: self.over.swap(0, Ordering::Relaxed),
            wait: self.wait.take(),
            unpark: self.unpark.take(),
            yields: self.yields.swap(0, Ordering::Relaxed),
            workers: std::array::from_fn(|i| {
                (self.workers[i].wake.take(), self.workers[i].run.take())
            }),
        }
    }
}

/// One second of numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    pub render: Summary,
    pub over: u64,
    pub wait: Summary,
    pub unpark: Summary,
    pub yields: u64,
    pub workers: [(Summary, Summary); MAX_WORKERS],
}

impl Window {
    /// Whether this second is worth a line: a callback went over its
    /// budget, or a deck playing from flash missed a block.
    pub(crate) fn worth_logging(&self, real: &Globals) -> bool {
        real.overruns > 0 || self.over > 0 || real.stream_misses > 0 || real.in_place > 0
    }

    /// The log line. Workers that started nothing are left out.
    pub(crate) fn line(&self, real: &Globals, budget: Duration) -> String {
        let mut line = format!(
            "audio timing 1 s: {} callbacks, {} over budget ({:.2} ms), worst {:.2} ms; \
             side-by-side renders {} ({} over, worst {:.0} us), wait mean {:.0} us max {:.0} us, \
             unpark mean {:.1} us max {:.0} us, yields {}, stream misses {}, \
             keylock starts prepared {} in place {}",
            real.callbacks,
            real.overruns,
            budget.as_secs_f64() * 1e3,
            real.worst_ns as f64 / 1e6,
            self.render.count,
            self.over,
            self.render.max_us(),
            self.wait.mean_us(),
            self.wait.max_us(),
            self.unpark.mean_us(),
            self.unpark.max_us(),
            self.yields,
            real.stream_misses,
            real.prepared,
            real.in_place,
        );
        for (i, (wake, run)) in self.workers.iter().enumerate() {
            if wake.count > 0 {
                let _ = write!(
                    line,
                    "; worker {i}: {} channels, wake mean {:.0} us max {:.0} us, run mean {:.0} us max {:.0} us",
                    wake.count,
                    wake.mean_us(),
                    wake.max_us(),
                    run.mean_us(),
                    run.max_us(),
                );
            }
        }
        line
    }
}

impl Times {
    fn budget(&self) -> Duration {
        Duration::from_secs_f64(f64::from(self.period_frames) / f64::from(self.sample_rate.max(1)))
    }
}

/// The counters of every running `ChannelWorkers` (the real engine's and
/// the device test's shadow engine's), for the reporter.
static REGISTRY: Mutex<Vec<Weak<Times>>> = Mutex::new(Vec::new());
static REPORTER: Once = Once::new();

/// Adds `times` to what the reporter watches, and starts the reporter the
/// first time. Not for the audio thread (it locks and spawns).
pub(crate) fn register(times: &Arc<Times>) {
    if let Ok(mut all) = REGISTRY.lock() {
        all.retain(|t| t.strong_count() > 0);
        all.push(Arc::downgrade(times));
    }
    REPORTER.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("audio-timing".into())
            .spawn(report_forever);
        if let Err(e) = spawned {
            log::warn!("the audio timing reporter did not start: {e}");
        }
    });
}

fn report_forever() {
    let mut seen = Faults::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let faults = Faults::now();
        if faults != seen {
            log::warn!("{}", faults.since(&seen));
            seen = faults;
        }
        let real = Globals::take();
        // Nothing is allocated unless a line is written: the guard is kept
        // while the engines are looked at.
        let Ok(all) = REGISTRY.lock() else {
            continue;
        };
        for times in all.iter().filter_map(Weak::upgrade) {
            let window = times.take();
            // An engine that rendered nothing side by side (the real one
            // while the test's shadow plays) has nothing to say.
            if window.render.count > 0 && window.worth_logging(&real) {
                log::warn!("{}", window.line(&real, times.budget()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_faults_line_says_only_what_there_was() {
        let seen = Faults {
            caught: [1, 0, 0, 0, 2],
            late: 1,
            silent: 4,
        };
        let mut now = seen;
        assert_eq!(now.since(&seen), Faults::default());
        now.caught[4] = 5;
        let line = now.since(&seen).to_string();
        let place = Place::ALL[4].name();
        assert_eq!(
            line,
            format!("audio faults: 3 blocks not numbers, silenced ({place});")
        );
        (now.caught, now.late, now.silent) = (seen.caught, 2, 14);
        assert_eq!(
            now.since(&seen).to_string(),
            "audio faults: 1 channels late, 10 silent callbacks;"
        );
    }

    #[test]
    fn a_summary_gives_mean_and_maximum() {
        let acc = Acc::default();
        acc.add(1_000);
        acc.add(3_000);
        let s = acc.take();
        assert_eq!((s.count, s.sum, s.max), (2, 4_000, 3_000));
        assert!((s.mean_us() - 2.0).abs() < 1e-9);
        assert_eq!(acc.take(), Summary::default(), "taken once");
        assert_eq!(Summary::default().mean_us(), 0.0);
    }

    #[test]
    fn a_second_is_logged_only_when_a_block_went_over() {
        let times = Times::new(48_000, 256);
        let real = Globals::default();
        assert!(!times.take().worth_logging(&real));
        times.over.store(1, Ordering::Relaxed);
        let window = times.take();
        assert!(window.worth_logging(&real));
        assert!(window.worth_logging(&Globals {
            overruns: 1,
            ..real
        }));
        assert!(window.line(&real, times.budget()).contains("1 over"));
        let missed = Globals {
            stream_misses: 3,
            ..real
        };
        assert!(times.take().worth_logging(&missed), "a block not read");
        let fallback = Globals {
            in_place: 2,
            ..real
        };
        assert!(times.take().worth_logging(&fallback), "a start in place");
        assert!(
            window
                .line(&fallback, times.budget())
                .contains("keylock starts prepared 0 in place 2")
        );
        assert!(
            window
                .line(&missed, times.budget())
                .contains("stream misses 3")
        );
        assert_eq!(times.budget(), Duration::from_secs_f64(256.0 / 48_000.0));
    }

    #[test]
    fn stream_misses_count_once() {
        let seen = AtomicU64::new(0);
        assert_eq!(new_misses(4, &seen), 4);
        assert_eq!(new_misses(4, &seen), 0);
        assert_eq!(new_misses(9, &seen), 5);
    }

    #[test]
    fn a_worker_is_late_only_for_its_wake_not_for_its_earlier_channels() {
        // Sent at 1000 ns; the worker woke 17 us later, rendered 2.5 ms,
        // and took its next channel 1 us after finishing.
        assert_eq!(start_delay(18_000, 1_000, None), 17_000, "the wake");
        assert_eq!(
            start_delay(2_519_000, 1_000, Some(2_518_000)),
            1_000,
            "the next channel waited for the worker, which was busy"
        );
        // A finish from a block before counts from this block's send.
        assert_eq!(start_delay(9_000, 5_000, Some(4_000)), 4_000);
        assert_eq!(start_delay(5_000, 9_000, None), 0, "never negative");
    }

    #[test]
    fn only_workers_that_ran_appear_in_the_line() {
        let times = Times::new(48_000, 256);
        times.mark_sent();
        let (started, _) = times.worker_started(1, None);
        times.worker_finished(1, started);
        let line = times
            .take()
            .line(&Globals::default(), Duration::from_millis(5));
        assert!(line.contains("worker 1:"));
        assert!(!line.contains("worker 0:"));
    }
}
