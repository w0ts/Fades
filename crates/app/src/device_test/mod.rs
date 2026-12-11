//! The device test: what this device can do, measured while the audio runs,
//! as a grid of scenarios (`matrix`): decks x stem mode x keylock. Each
//! scenario plays on a second engine the test builds and hands to the real
//! one (`Command::Shadow`), which the real callback renders after its own
//! blocks with its sound dropped (its first block, which applies the loads
//! and starts the decks, the test renders itself before handing it over).
//! So the numbers come from the real callback on the device's own clock and
//! the real period (`Stats` and its histogram, as deltas around the counted
//! time), the decks are silent whatever the mixer is set to, and nothing the
//! person loaded or set is touched. Only when there is no audio device the
//! test renders that same engine itself, paced like a device
//! (`Mode::Offline`), and says so in the result.
//!
//! The memory is sampled through all of it (`memory`). The rules for when it
//! may start and when it stops are `guard`; the limits it gives are the
//! `fades-capability` crate's; `apply` turns them into what the app reads.

pub(crate) mod apply;
pub(crate) mod audio;
pub(crate) mod auto;
pub(crate) mod cli;
mod guard;
pub(crate) mod matrix;
mod memory;
pub(crate) mod performance;
pub(crate) mod stems;
pub(crate) mod ui;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fades_capability::{Capability, DeviceId, MeasuredIn, ModelWindow, ScenarioResult};
use fades_engine::load_hist::LoadHistogram;
use fades_engine::{Command, CommandSender, Controller, Renderer, ShadowReturn, StatsReader};
use fades_separate::{MODEL_RATE, Quality};

pub(crate) use guard::{Abort, Busy, Env, Memory, Refusal, may_start};
pub use matrix::Update;

use audio::{PhaseStats, Snap};
use matrix::long::LongRow;
use matrix::timing::Timing;

/// Where the audio load is measured.
#[derive(Debug)]
pub enum Mode {
    /// In the running stream: the test's engine goes into the real one.
    Live {
        sender: CommandSender,
        stats: StatsReader,
    },
    /// No audio device: the test renders its engine itself.
    Offline,
}

/// Where the stem models are: never downloaded by the test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Models {
    pub long: PathBuf,
    pub short: PathBuf,
}

impl Models {
    /// The files next to `file`, named as each model's own file is.
    pub fn beside(file: &Path) -> Self {
        Self {
            long: file.with_file_name(Quality::Long.model_file()),
            short: file.with_file_name(Quality::Short.model_file()),
        }
    }

    pub fn path(&self, quality: Quality) -> &Path {
        match quality {
            Quality::Long => &self.long,
            Quality::Short => &self.short,
        }
    }
}

/// What the runner is given.
#[derive(Debug)]
pub struct Config {
    pub mode: Mode,
    pub rate: u32,
    pub period: u32,
    /// The model the person's own preference gives (the limits are left out
    /// of it, or the result would depend on the last result): the window of
    /// a result whose bench did not run.
    pub quality: Quality,
    pub models: Models,
    /// Whether this system may use the Short model (where it may not, the
    /// Long one is the only one and a slow one only fails live stems).
    pub can_pick_model: bool,
    /// Whether the stem scenarios and the bench run (the desktop entry can
    /// leave them out).
    pub with_stems: bool,
    pub device: DeviceId,
    pub timing: Timing,
    /// Instead of the grid, the long row (`FADES_RUN_PERFORMANCE=long`).
    pub long: Option<LongRow>,
}

impl Config {
    /// How the audio load is measured with this mode.
    pub fn measured_in(&self) -> MeasuredIn {
        match self.mode {
            Mode::Live { .. } => MeasuredIn::Live,
            Mode::Offline => MeasuredIn::Offline,
        }
    }
}

/// How a test ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Finished(Box<Capability>),
    /// Stopped: nothing is saved.
    Stopped(Abort),
    /// The long row ended (none: no live stems here). Only logged, never
    /// saved: it does not change the device's tier.
    Long(Option<ScenarioResult>),
}

#[derive(Debug)]
enum Message {
    Update(Update),
    Done(Outcome),
}

/// What the app tells a running test each frame.
#[derive(Debug, Default)]
pub(crate) struct Watching {
    pub(crate) deck_playing: AtomicBool,
    pub(crate) engine_lost: AtomicBool,
}

/// Where the runner says what it does: the page's rows follow.
pub(crate) struct Notifier {
    tx: Sender<Message>,
    wake: Box<dyn Fn() + Send>,
    last: std::sync::Mutex<Option<Instant>>,
}

impl Notifier {
    /// Says `update`; the many progress ones are not sent more often than
    /// the page draws (`repaint::TEST_PAGE`).
    pub(crate) fn send(&self, update: Update) {
        if matches!(update, Update::Progress(..))
            && let Ok(mut last) = self.last.lock()
        {
            let now = Instant::now();
            if last.is_some_and(|t| now.duration_since(t) < crate::repaint::TEST_PAGE) {
                return;
            }
            *last = Some(now);
        }
        drop(self.tx.send(Message::Update(update)));
        (self.wake)();
    }
}

/// A test running on its own thread (`device-test`).
#[derive(Debug)]
pub struct Handle {
    rx: Receiver<Message>,
    cancel: Arc<AtomicBool>,
    watching: Arc<Watching>,
    updates: Vec<Update>,
}

impl Handle {
    /// Takes what the runner said: the outcome once it is over (what it said
    /// meanwhile waits in [`Handle::take_updates`]).
    pub fn poll(&mut self) -> Option<Outcome> {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Update(u) => self.updates.push(u),
                Message::Done(outcome) => return Some(outcome),
            }
        }
        None
    }

    /// What the runner said since the last time, in order.
    pub fn take_updates(&mut self) -> Vec<Update> {
        std::mem::take(&mut self.updates)
    }

    /// Asks it to stop; it does between two blocks or two windows.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Tells it what the decks and the stream are doing now.
    pub fn watch(&self, deck_playing: bool, engine_lost: bool) {
        self.watching
            .deck_playing
            .store(deck_playing, Ordering::Relaxed);
        self.watching
            .engine_lost
            .store(engine_lost, Ordering::Relaxed);
    }
}

#[cfg(test)]
impl Handle {
    /// A test that runs and never says anything: for the app's wiring
    /// tests, which only need one to be running.
    pub(crate) fn silent() -> Self {
        let (_, rx) = mpsc::channel();
        Self {
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            watching: Arc::new(Watching::default()),
            updates: Vec::new(),
        }
    }
}

/// Starts the test on a thread of its own; `wake` asks the screen to draw.
pub fn start(config: Config, wake: impl Fn() + Send + 'static) -> Handle {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let watching = Arc::new(Watching::default());
    let (c, w) = (Arc::clone(&cancel), Arc::clone(&watching));
    let spawned = std::thread::Builder::new()
        .name("device-test".to_owned())
        .spawn(move || {
            // Under the audio, the screen and the person's own work.
            fades_separate::lower_current_priority();
            let notify = Notifier {
                tx,
                wake: Box::new(wake),
                last: std::sync::Mutex::new(None),
            };
            let outcome = match config.long {
                Some(row) => matrix::lab::run_long(&config, row, &c, &w, &notify)
                    .map_or_else(Outcome::Stopped, Outcome::Long),
                None => match matrix::lab::run_test(&config, &c, &w, &notify) {
                    Ok(capability) => Outcome::Finished(Box::new(capability)),
                    Err(abort) => Outcome::Stopped(abort),
                },
            };
            drop(notify.tx.send(Message::Done(outcome)));
            (notify.wake)();
        });
    if let Err(e) = spawned {
        log::error!("device test: cannot start its thread: {e}");
    }
    Handle {
        rx,
        cancel,
        watching,
        updates: Vec::new(),
    }
}

/// How long the stream may take to give the test engine back: it does at
/// its next callback.
const GIVE_BACK_PATIENCE: Duration = Duration::from_secs(2);

/// The engine of the test, in the stream or on its own.
enum Driver {
    Live {
        controller: Controller,
        pending: Option<Box<Renderer>>,
        /// The device's period in frames: the length of the engine's first
        /// block, rendered before the engine is handed over (`install`).
        frames: usize,
        sender: CommandSender,
        stats: StatsReader,
        began: Snap,
        /// Where the span running began (`Driver::span`), and the slowest
        /// callback of the spans before it.
        span: Snap,
        worst_before: Duration,
        /// The preparer's times, read while the engine is in the stream.
        prepare: Option<fades_engine::PrepareTimes>,
        /// Where the engine comes back once the stream takes it off, to be
        /// freed here (`remove`): not by the app's frames, which do not run
        /// while the screen is off.
        back: ShadowReturn,
    },
    Offline {
        controller: Controller,
        renderer: Box<Renderer>,
        rate: u32,
        frames: usize,
        next: Instant,
        count: PhaseCount,
        prepare: Option<fades_engine::PrepareTimes>,
    },
}

/// What the test renders itself counts, offline.
#[derive(Debug, Default)]
struct PhaseCount {
    hist: LoadHistogram,
    calls: u64,
    overruns: u32,
    worst: Duration,
    /// Where the span running began, and its slowest callback.
    span: Snap,
    span_worst: Duration,
}

impl PhaseCount {
    /// The counts so far as the stream's statistics have them.
    fn snap(&self) -> Snap {
        Snap {
            stats: fades_engine::StatsSnapshot {
                callbacks: self.calls,
                overruns: u64::from(self.overruns),
                ..fades_engine::StatsSnapshot::default()
            },
            hist: self.hist,
        }
    }

    /// The span since the last one (or the phase's start); a new one begins.
    fn span(&mut self) -> PhaseStats {
        let now = self.snap();
        let span = audio::between(&self.span, &now, self.span_worst);
        self.span = now;
        self.span_worst = Duration::ZERO;
        span
    }

    fn stats(&self) -> PhaseStats {
        PhaseStats {
            calls: self.calls,
            p99_permille: self.hist.percentile_permille(0.99),
            mean_permille: self.hist.mean_permille(),
            dropouts: self.overruns,
            worst_ms: self.worst.as_secs_f32() * 1e3,
        }
    }
}

impl Driver {
    fn new(config: &Config) -> Self {
        let (mut renderer, controller) =
            fades_engine::channel_for_device(config.rate, config.period);
        if let Err(e) = renderer.prepare_off_thread() {
            // Its decks start their keylock in place, as they did before.
            log::warn!("device test: no keylock preparer thread: {e}");
        }
        let prepare = renderer.prepare_times();
        match &config.mode {
            Mode::Live { sender, stats } => Self::Live {
                controller,
                back: renderer.shadow_return(),
                pending: Some(Box::new(renderer)),
                frames: config.period as usize,
                sender: sender.clone(),
                stats: stats.clone(),
                began: Snap::default(),
                span: Snap::default(),
                worst_before: Duration::ZERO,
                prepare,
            },
            Mode::Offline => Self::Offline {
                controller,
                renderer: Box::new(renderer),
                rate: config.rate,
                frames: config.period as usize,
                next: Instant::now(),
                count: PhaseCount::default(),
                prepare,
            },
        }
    }

    /// The preparer's start times and the blocks a start lands after, for
    /// the run's log line.
    fn prepare_note(&self) -> String {
        let (Self::Live {
            prepare, frames, ..
        }
        | Self::Offline {
            prepare, frames, ..
        }) = self;
        prepare.as_ref().map_or_else(
            || "no preparer".to_owned(),
            |t| {
                use fades_engine::KeylockEngine::{Fine, Light};
                let each = [(Light, false), (Light, true), (Fine, false), (Fine, true)];
                matrix::measure::prepare_text(
                    each.map(|(e, stems)| t.worst_ns(e, stems)),
                    each.map(|(e, stems)| t.lead(e, stems, *frames)),
                )
            },
        )
    }

    fn controller(&mut self) -> &mut Controller {
        match self {
            Self::Live { controller, .. } | Self::Offline { controller, .. } => controller,
        }
    }

    /// The callbacks over their period and the stream's errors so far: what
    /// the live worker gives way to.
    fn dropouts(&self) -> u64 {
        match self {
            Self::Live { stats, .. } => {
                let s = stats.snapshot();
                s.overruns.saturating_add(s.xruns)
            }
            Self::Offline { count, .. } => u64::from(count.overruns),
        }
    }

    /// The callbacks' load so far, counted per slice of the budget.
    fn histogram(&self) -> LoadHistogram {
        match self {
            Self::Live { stats, .. } => stats.histogram(),
            Self::Offline { count, .. } => count.hist,
        }
    }

    /// Hands the test's engine to the stream, its first block rendered
    /// here (`Renderer::warm_up`): the loads and the decks' start, the
    /// dearest block by far, are not the stream's callback's to do.
    fn install(&mut self) -> Result<(), Abort> {
        if let Self::Live {
            pending,
            frames,
            sender,
            ..
        } = self
            && let Some(mut shadow) = pending.take()
        {
            shadow.warm_up(*frames);
            sender.send(Command::Shadow(Some(shadow))).map_err(|c| {
                log::warn!("device test: the engine's queue is full: {c:?}");
                Abort::Busy
            })?;
        }
        Ok(())
    }

    /// Takes it away again and frees it here, once the stream has let go
    /// of it: a scenario frees what it built before the next one builds.
    fn remove(&mut self) {
        let Self::Live {
            sender,
            back,
            pending: None,
            ..
        } = self
        else {
            // Offline, or never handed over: it goes with the driver.
            return;
        };
        if let Err(c) = sender.send(Command::Shadow(None)) {
            log::warn!("device test: could not take the test decks away: {c:?}");
            return;
        }
        let began = Instant::now();
        loop {
            if let Some(engine) = back.take() {
                drop(engine);
                return;
            }
            if began.elapsed() >= GIVE_BACK_PATIENCE {
                // The stream stopped: it is freed with the stream, or by the
                // app's frames.
                log::warn!(
                    "device test: the stream did not give the test engine back within {GIVE_BACK_PATIENCE:?}"
                );
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn snapshot(stats: &StatsReader) -> Snap {
        Snap {
            stats: stats.snapshot(),
            hist: stats.histogram(),
        }
    }

    /// Starts counting a phase.
    fn begin(&mut self) {
        match self {
            Self::Live {
                stats,
                began,
                span,
                worst_before,
                ..
            } => {
                // The slowest callback is the one since this.
                let _ = stats.take_worst();
                *began = Self::snapshot(stats);
                *span = *began;
                *worst_before = Duration::ZERO;
            }
            Self::Offline { count, .. } => *count = PhaseCount::default(),
        }
    }

    /// What the phase counted so far, while it goes on.
    fn so_far(&self) -> PhaseStats {
        match self {
            Self::Live {
                stats,
                began,
                worst_before,
                ..
            } => audio::between(
                began,
                &Self::snapshot(stats),
                stats.peek_worst().max(*worst_before),
            ),
            Self::Offline { count, .. } => count.stats(),
        }
    }

    /// What the phase counted since the last span (or its start); a new
    /// span begins. The phase's own figures stay whole.
    fn span(&mut self) -> PhaseStats {
        match self {
            Self::Live {
                stats,
                span,
                worst_before,
                ..
            } => {
                let worst = stats.take_worst();
                *worst_before = (*worst_before).max(worst);
                let now = Self::snapshot(stats);
                let counted = audio::between(span, &now, worst);
                *span = now;
                counted
            }
            Self::Offline { count, .. } => count.span(),
        }
    }

    /// What the phase came to.
    fn end(&mut self) -> PhaseStats {
        match self {
            Self::Live {
                stats,
                began,
                worst_before,
                ..
            } => {
                let worst = stats.take_worst().max(*worst_before);
                audio::between(began, &Self::snapshot(stats), worst)
            }
            Self::Offline { count, .. } => count.stats(),
        }
    }

    /// One turn of waiting: the stream runs by itself; offline, the periods
    /// that are due are rendered and timed, then it sleeps until the next.
    fn step(&mut self) {
        match self {
            Self::Live { controller, .. } => {
                controller.collect_garbage();
                std::thread::sleep(Duration::from_millis(20));
            }
            Self::Offline {
                controller,
                renderer,
                rate,
                frames,
                next,
                count,
                ..
            } => {
                let period = Duration::from_secs_f64(*frames as f64 / f64::from(*rate));
                let mut out = vec![0.0f32; *frames * 2];
                let mut due = 0;
                while *next <= Instant::now() && due < 64 {
                    let started = Instant::now();
                    renderer.render(&mut out, 2, None);
                    let took = started.elapsed();
                    count.calls += 1;
                    count.worst = count.worst.max(took);
                    count.span_worst = count.span_worst.max(took);
                    let load = (took.as_secs_f64() / period.as_secs_f64() * 1000.0) as u64;
                    count.hist.record(load);
                    if load > 1000 {
                        count.overruns += 1;
                    }
                    *next += period;
                    due += 1;
                }
                // A device that did not keep up does not get the late
                // periods all at once afterwards.
                if due == 64 {
                    *next = Instant::now();
                }
                std::thread::sleep(next.saturating_duration_since(Instant::now()).min(period));
                controller.collect_garbage();
            }
        }
    }
}

/// The time one window of a deck at its normal speed has, in seconds.
pub fn hop_s(quality: Quality) -> f32 {
    quality.geometry().stride() as f32 / MODEL_RATE as f32
}

pub fn window_of(quality: Quality) -> ModelWindow {
    match quality {
        Quality::Long => ModelWindow::Long,
        Quality::Short => ModelWindow::Short,
    }
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Which device this is, as far as a safe call tells.
pub fn this_device() -> DeviceId {
    let cores = fades_separate::cores();
    let byte = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
    DeviceId {
        platform: std::env::consts::OS.to_owned(),
        model: None,
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        physical_mib: u32::try_from(crate::memory::physical() >> 20).unwrap_or(u32::MAX),
        cores_active: byte(cores.active),
        cores_fast: byte(cores.performance),
    }
}

/// The period of a stream that may not say.
pub fn period_of(frames: Option<u32>) -> u32 {
    frames.unwrap_or(fades_engine::DEFAULT_BUFFER_FRAMES)
}

/// The capability file, next to the settings.
pub fn file() -> std::path::PathBuf {
    crate::prefs::settings_path().with_file_name("device-capability.json")
}

/// Reads the capability file (an empty store when there is none).
pub fn read_store() -> fades_capability::Store {
    let Ok(text) = std::fs::read_to_string(file()) else {
        return fades_capability::Store::default();
    };
    let loaded = fades_capability::store::read(&text);
    if loaded.dropped > 0 {
        log::warn!(
            "device test: {} unreadable results in {} were ignored",
            loaded.dropped,
            file().display()
        );
    }
    loaded.store
}

/// Writes it, whole, through a temporary file renamed over the old one.
pub fn write_store(store: &fades_capability::Store) -> std::io::Result<()> {
    let path = file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, fades_capability::store::write(store))?;
    std::fs::rename(&temporary, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_are_the_two_files_beside_the_one_given() {
        let m = Models::beside(Path::new("/m/anything.onnx"));
        assert_eq!(
            m.path(Quality::Long),
            Path::new("/m").join(Quality::Long.model_file())
        );
        assert_eq!(
            m.path(Quality::Short),
            Path::new("/m").join(Quality::Short.model_file())
        );
    }

    #[test]
    fn a_span_counts_what_came_since_the_last_one_and_the_phase_stays_whole() {
        let mut count = PhaseCount::default();
        let record = |count: &mut PhaseCount, load: u64, ms: u64| {
            count.hist.record(load);
            count.calls += 1;
            count.overruns += u32::from(load > 1000);
            let took = Duration::from_millis(ms);
            count.worst = count.worst.max(took);
            count.span_worst = count.span_worst.max(took);
        };
        for _ in 0..100 {
            record(&mut count, 300, 3);
        }
        record(&mut count, 1200, 12);
        let first = count.span();
        assert_eq!((first.calls, first.dropouts), (101, 1));
        assert!((first.worst_ms - 12.0).abs() < 1e-3);
        for _ in 0..50 {
            record(&mut count, 500, 5);
        }
        let second = count.span();
        assert_eq!((second.calls, second.dropouts), (50, 0), "only its own");
        assert!((second.worst_ms - 5.0).abs() < 1e-3, "its own slowest");
        assert!(second.mean_permille > first.mean_permille);
        let phase = count.stats();
        assert_eq!(
            (phase.calls, phase.dropouts),
            (151, 1),
            "the phase is whole"
        );
        assert!((phase.worst_ms - 12.0).abs() < 1e-3);
        assert_eq!(count.span().calls, 0, "nothing since");
    }

    #[test]
    fn the_handle_keeps_what_was_said_until_it_is_taken_and_hands_the_outcome_last() {
        let (tx, rx) = mpsc::channel();
        let mut h = Handle {
            rx,
            cancel: Arc::default(),
            watching: Arc::default(),
            updates: Vec::new(),
        };
        let s = fades_capability::cost_order()[0];
        tx.send(Message::Update(Update::Started(s))).unwrap();
        assert_eq!(h.poll(), None);
        tx.send(Message::Update(Update::Retrying(s))).unwrap();
        tx.send(Message::Done(Outcome::Stopped(Abort::Cancelled)))
            .unwrap();
        assert_eq!(h.poll(), Some(Outcome::Stopped(Abort::Cancelled)));
        assert_eq!(h.take_updates(), [Update::Started(s), Update::Retrying(s)]);
        assert_eq!(h.take_updates().len(), 0);
    }

    #[test]
    fn progress_is_not_sent_more_often_than_the_page_draws_and_the_rest_always_is() {
        let (tx, rx) = mpsc::channel();
        let n = Notifier {
            tx,
            wake: Box::new(|| {}),
            last: std::sync::Mutex::new(None),
        };
        let s = fades_capability::cost_order()[0];
        for i in 0..50 {
            n.send(Update::Progress(s, i as f32 / 50.0, None));
        }
        n.send(Update::Retrying(s));
        let got: Vec<_> = rx.try_iter().collect();
        assert_eq!(got.len(), 2, "one progress and the retry");
    }
}
