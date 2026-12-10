//! The device test: what this device can do, measured while the audio runs,
//! as a grid of scenarios (`matrix`): decks x stem mode x keylock. Each
//! scenario plays on a second engine the test builds and hands to the real
//! one (`Command::Shadow`), which the real callback renders after its own
//! blocks with its sound dropped. So the numbers come from the real callback
//! on the device's own clock and the real period (`Stats` and its histogram,
//! as deltas around the counted time), the decks are silent whatever the
//! mixer is set to, and nothing the person loaded or set is touched. Only
//! when there is no audio device the test renders that same engine itself,
//! paced like a device (`Mode::Offline`), and says so in the result.
//!
//! The memory is sampled through all of it (`memory`). The rules for when it
//! may start and when it stops are `guard`; the limits it gives are the
//! `fades-capability` crate's; `apply` turns them into what the app reads.

pub(crate) mod apply;
pub(crate) mod audio;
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

use fades_capability::{Capability, DeviceId, MeasuredIn, ModelWindow};
use fades_engine::load_hist::LoadHistogram;
use fades_engine::{Command, CommandSender, Controller, Renderer, StatsReader};
use fades_separate::{MODEL_RATE, Quality};

pub(crate) use guard::{Abort, Busy, Env, Memory, Refusal, may_start};
pub use matrix::Update;

use audio::{PhaseStats, Snap};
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
    /// Says `update`; the many progress ones are not sent more than every
    /// 100 ms.
    pub(crate) fn send(&self, update: Update) {
        if matches!(update, Update::Progress(..))
            && let Ok(mut last) = self.last.lock()
        {
            let now = Instant::now();
            if last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(100)) {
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
            let outcome = match matrix::lab::run_test(&config, &c, &w, &notify) {
                Ok(capability) => Outcome::Finished(Box::new(capability)),
                Err(abort) => Outcome::Stopped(abort),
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

/// The engine of the test, in the stream or on its own.
enum Driver {
    Live {
        controller: Controller,
        pending: Option<Box<Renderer>>,
        sender: CommandSender,
        stats: StatsReader,
        began: Snap,
    },
    Offline {
        controller: Controller,
        renderer: Box<Renderer>,
        rate: u32,
        frames: usize,
        next: Instant,
        count: PhaseCount,
    },
}

/// What the test renders itself counts, offline.
#[derive(Debug, Default)]
struct PhaseCount {
    hist: LoadHistogram,
    calls: u64,
    overruns: u32,
    worst: Duration,
}

impl PhaseCount {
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
        let (renderer, controller) = fades_engine::channel_for_device(config.rate, config.period);
        match &config.mode {
            Mode::Live { sender, stats } => Self::Live {
                controller,
                pending: Some(Box::new(renderer)),
                sender: sender.clone(),
                stats: stats.clone(),
                began: Snap::default(),
            },
            Mode::Offline => Self::Offline {
                controller,
                renderer: Box::new(renderer),
                rate: config.rate,
                frames: config.period as usize,
                next: Instant::now(),
                count: PhaseCount::default(),
            },
        }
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

    /// Hands the test's engine to the stream.
    fn install(&mut self) -> Result<(), Abort> {
        if let Self::Live {
            pending, sender, ..
        } = self
            && let Some(shadow) = pending.take()
        {
            sender.send(Command::Shadow(Some(shadow))).map_err(|c| {
                log::warn!("device test: the engine's queue is full: {c:?}");
                Abort::Busy
            })?;
        }
        Ok(())
    }

    /// Takes it away again (the stream drops it off the audio thread).
    fn remove(&mut self) {
        if let Self::Live { sender, .. } = self
            && let Err(c) = sender.send(Command::Shadow(None))
        {
            log::warn!("device test: could not take the test decks away: {c:?}");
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
            Self::Live { stats, began, .. } => {
                // The slowest callback is the one since this.
                let _ = stats.take_worst();
                *began = Self::snapshot(stats);
            }
            Self::Offline { count, .. } => *count = PhaseCount::default(),
        }
    }

    /// What the phase counted so far, while it goes on.
    fn so_far(&self) -> PhaseStats {
        match self {
            Self::Live { stats, began, .. } => {
                audio::between(began, &Self::snapshot(stats), Duration::ZERO)
            }
            Self::Offline { count, .. } => count.stats(),
        }
    }

    /// What the phase came to.
    fn end(&mut self) -> PhaseStats {
        match self {
            Self::Live { stats, began, .. } => {
                let worst = stats.take_worst();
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
    fn progress_is_not_sent_more_than_ten_times_a_second_and_the_rest_always_is() {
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
