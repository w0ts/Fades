//! Renders the channels' sources side by side on worker threads.
//!
//! Each callback, every channel that plays a deck or a sample deck renders
//! it (reading, stems, keylock) and puts it through its stem controls on a
//! core of its own: a queue that the workers and the audio thread empty
//! together. The audio thread waits until every channel is back, then runs
//! what needs them all (the effect units, the mixer, the master). A channel
//! runs exactly the same code whichever thread takes it, so the output is
//! the same, bit for bit, as rendering the channels one after the other.
//!
//! No locks and no allocations on the audio thread: a channel's deck, sample
//! deck and stem controls are moved into a box made at start (its places in
//! the renderer hold the box's spares meanwhile), the box travels through
//! fixed-size lock-free queues, and everything is moved back once rendered.
//! Idle workers sleep and are woken when there is work; the audio thread
//! waits by spinning. If a worker is slow to wake, the audio thread renders
//! its channel itself.
//!
//! The workers are started, put at real-time priority and counted ready
//! before the audio thread uses any of them: until then (and for good when
//! one of them cannot get real-time priority) the audio thread renders every channel itself.
//! A worker at normal priority would be the worst case, the audio thread
//! waiting on it. On Apple platforms each worker also joins a work interval
//! of its own, due with the callback (`workgroup`).
//!
//! In a device's callback the wait has an end (`limit_waits`). A channel
//! still out then is silent for the block, and since its box holds the real
//! deck, nothing may touch the channels until it is back (`whole`,
//! `take_back`): the renderer plays silence meanwhile and leaves the
//! commands in their queue, so nothing lands on the box's spares. A channel
//! that stays away a second, or whose worker died, is given up (`given_up`)
//! and the app restarts the engine.

use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::Thread;
use std::time::Duration;

use crossbeam_queue::ArrayQueue;
use fades_deck::{Deck, STEMS};
use fades_dsp::finite::{Place, keep};
use fades_mixer::FilterModel;
use fades_mixer::stem_strip::StemStrip;
use fades_sampler::SampleDeck;

use crate::channel_schedule::{blend, dispatch_order};
use crate::worker_times::{self, Times};
use crate::workgroup::{self, Choice, Joined};
use crate::{DECKS, MAX_BLOCK_FRAMES, SLOTS, workgroup_ffi};

/// Spins of the waiting audio thread before it starts yielding its core.
const SPINS_BEFORE_YIELD: u32 = 1 << 14;

/// The shortest time the audio thread of a device waits for its workers
/// (`wait_limit`): dozens of callbacks, all lost anyway by then. A worker
/// that is only late (a slow wake, a busy core) is back long before.
const PATIENCE: Duration = Duration::from_millis(250);

/// How long `restart` waits for a channel still out.
const RESTART_WAIT: Duration = Duration::from_secs(1);

/// The longest wait for the workers in a block of `frames` frames, in ns:
/// `patience`, or four blocks where that is more (an offline-sized buffer).
fn wait_limit(patience: Duration, frames: usize, sample_rate: u32) -> u64 {
    let block = frames as u64 * 1_000_000_000 / u64::from(sample_rate.max(1));
    (4 * block).max(u64::try_from(patience.as_nanos()).unwrap_or(u64::MAX))
}

/// What a channel plays this callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// Nothing to render here (a live input).
    None,
    Deck,
    Sample,
}

/// Why the audio thread renders every channel by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneThread {
    /// No core to spare for a worker.
    FewCores,
    /// A worker could not get real-time priority.
    NoRealTime,
    /// The caller asked for no workers.
    Requested,
    /// A worker died (a failure outside a channel's rendering).
    WorkerDied,
}

impl OneThread {
    fn describe(self) -> &'static str {
        match self {
            Self::FewCores => "no performance core to spare",
            Self::NoRealTime => "a worker cannot get real-time priority",
            Self::Requested => "no workers asked for",
            Self::WorkerDied => "a worker died",
        }
    }
}

/// How the channels are rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Threading {
    /// On the audio thread alone.
    One(OneThread),
    /// On the audio thread and this many workers.
    Workers(usize),
}

/// How the channels are rendered, from what is known at start (`workers`:
/// the workers the cores allow) and, once the workers have tried, whether
/// one of them could not get real-time priority.
pub(crate) fn threading(workers: usize, real_time_failed: bool) -> Threading {
    if workers == 0 {
        Threading::One(OneThread::FewCores)
    } else if real_time_failed {
        Threading::One(OneThread::NoRealTime)
    } else {
        Threading::Workers(workers)
    }
}

/// What the workers are doing, for the app and the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelThreads {
    /// Workers still starting: the audio thread renders alone meanwhile.
    Starting,
    /// This many workers render beside the audio thread.
    Workers(usize),
    One(OneThread),
}

/// The parts of the renderer a channel's rendering works on.
pub(crate) struct Channels<'a> {
    pub decks: &'a mut [Deck; SLOTS],
    pub samples: &'a mut [Option<Box<SampleDeck>>; SLOTS],
    pub strips: &'a mut [StemStrip; SLOTS],
}

/// One channel's rendering: its parts while they are out, and its output.
struct ChannelWork {
    index: usize,
    source: Source,
    deck: Deck,
    sample: Option<Box<SampleDeck>>,
    strip: StemStrip,
    layers: [Box<[f32]>; STEMS + 1],
    /// The channel's sound, and its stems' share that skips the effects.
    out: Box<[f32]>,
    bypass: Box<[f32]>,
    len: usize,
    filter: (FilterModel, f32),
    /// What rendering this channel has cost lately, in nanoseconds (0:
    /// never measured), and which thread rendered it last (0: the audio
    /// thread, n: worker n - 1). Only the order of the queue depends on it.
    cost_ns: u64,
    ran_by: u8,
    /// This block's rendering, and how late a worker started it (0 on the
    /// audio thread; `worker_times::start_delay`: its wake for the worker's
    /// first channel of the block, not the time spent rendering the ones
    /// before), in ns: for the Diagnose recorder (`callback_ring`). 0 when
    /// the channel rendered nothing.
    run_ns: u32,
    wake_ns: u32,
    /// Why the rendering failed on a worker, to fail on the audio thread.
    panic: Option<Box<dyn Any + Send>>,
}

impl ChannelWork {
    fn new(index: usize, sample_rate: u32) -> Self {
        let buffer = || vec![0.0f32; 2 * MAX_BLOCK_FRAMES].into_boxed_slice();
        Self {
            index,
            source: Source::None,
            deck: Deck::new(sample_rate),
            sample: None,
            strip: StemStrip::new(f64::from(sample_rate)),
            layers: std::array::from_fn(|_| buffer()),
            out: buffer(),
            bypass: buffer(),
            len: 0,
            filter: (FilterModel::default(), 0.0),
            cost_ns: 0,
            ran_by: 0,
            run_ns: 0,
            wake_ns: 0,
            panic: None,
        }
    }

    /// Swaps the channel's parts with the box's.
    fn swap(&mut self, channels: &mut Channels<'_>) {
        let i = self.index;
        match self.source {
            Source::None => {}
            Source::Deck => std::mem::swap(&mut channels.decks[i], &mut self.deck),
            Source::Sample => std::mem::swap(&mut channels.samples[i], &mut self.sample),
        }
        std::mem::swap(&mut channels.strips[i], &mut self.strip);
    }

    fn run(&mut self) {
        #[cfg(test)]
        assert!(
            tests::FAIL.load(std::sync::atomic::Ordering::Relaxed) != self.len,
            "a channel's render fails"
        );
        render(
            self.source,
            &mut self.deck,
            self.sample.as_deref_mut(),
            &mut self.strip,
            &mut Buffers {
                layers: &mut self.layers,
                out: &mut self.out,
                bypass: &mut self.bypass,
            },
            self.len,
            self.filter,
        );
    }

    /// `run`, keeping a panic in `panic` (raised again on the audio thread
    /// once every box is back): whichever thread renders it.
    fn run_caught(&mut self, times: &Times, by: u8) {
        let started = times.now();
        self.panic = std::panic::catch_unwind(AssertUnwindSafe(|| self.run())).err();
        self.ran(times, started, by);
    }

    /// Notes what rendering the channel, from `started` until now, cost.
    fn ran(&mut self, times: &Times, started: u64, by: u8) {
        let took = times.now().saturating_sub(started);
        self.cost_ns = blend(self.cost_ns, took);
        self.ran_by = by;
        self.run_ns = u32::try_from(took).unwrap_or(u32::MAX);
        if by == 0 {
            self.wake_ns = 0;
        }
    }
}

struct Buffers<'a> {
    layers: &'a mut [Box<[f32]>; STEMS + 1],
    out: &'a mut [f32],
    bypass: &'a mut [f32],
}

/// Renders `len` samples of a channel's source into `buffers.out` (and the
/// stems' bypass share into `buffers.bypass`), with the strip's `filter`. A
/// block that does not come out as numbers is silent, and what made it
/// starts over: the stretchers and the stems' filters would keep it.
fn render(
    source: Source,
    deck: &mut Deck,
    sample: Option<&mut SampleDeck>,
    strip: &mut StemStrip,
    buffers: &mut Buffers<'_>,
    len: usize,
    filter: (FilterModel, f32),
) {
    let mut sample = sample;
    let [a, b, c, d, mix] = &mut *buffers.layers;
    let mut stems = [&mut a[..len], &mut b[..len], &mut c[..len], &mut d[..len]];
    let (out, bypass) = (&mut buffers.out[..len], &mut buffers.bypass[..len]);
    match source {
        Source::None => strip.rest(len / 2),
        Source::Sample => {
            if let Some(sample) = sample.as_deref_mut() {
                sample.process(&mut stems);
            }
            strip.process(&mut stems, out, bypass, filter);
        }
        Source::Deck if deck.has_stems() => {
            let [a, b, c, d] = stems;
            let mut layers = [a, b, c, d, &mut mix[..len]];
            // A stem nobody hears is parked: no reading, no stretching.
            deck.set_silent_stems(strip.silent_stems());
            deck.process_layers(&mut layers);
            let [a, b, c, d, mix] = layers;
            strip.process(&mut [a, b, c, d], out, bypass, filter);
            // Where the stems are not separated yet the mix plays, like a
            // plain track: the stem controls have nothing to act on there.
            if deck.is_growing() {
                for (x, m) in out.iter_mut().zip(mix.iter()) {
                    *x += m;
                }
            }
        }
        Source::Deck => {
            strip.rest(len / 2);
            deck.process(out);
        }
    }
    if !(keep(Place::Source, out) & keep(Place::Source, bypass)) {
        out.fill(0.0);
        bypass.fill(0.0);
        strip.reset();
        match (source, sample) {
            (Source::Sample, Some(sample)) => sample.restart_sound(),
            (Source::Deck, _) => deck.restart_sound(),
            _ => {}
        }
    }
}

struct Shared {
    todo: ArrayQueue<Box<ChannelWork>>,
    done: ArrayQueue<Box<ChannelWork>>,
    stop: AtomicBool,
    /// Workers that have real-time priority and wait for work.
    ready: AtomicUsize,
    /// A worker could not get real-time priority.
    no_real_time: AtomicBool,
    /// A worker died: a channel it had is gone with it.
    died: AtomicBool,
    /// How long the workers take to wake and to render, and the audio
    /// thread's wait for them (`worker_times`).
    times: Arc<Times>,
    /// Whether the workers join a work interval of their own (`workgroup`),
    /// one device period in mach ticks (an instance's length), when the
    /// audio thread last sent channels on that clock, and the workers'
    /// status bits (`workgroup::member_bit`, `failed_bit`).
    workgroup: Choice,
    period_ticks: u64,
    sent_ticks: AtomicU64,
    workgroup_status: AtomicU8,
}

/// The worker threads and every channel's rendering box.
pub(crate) struct ChannelWorkers {
    shared: Arc<Shared>,
    threads: Box<[Thread]>,
    /// Workers started (`threads`), and why there are none, if so planned.
    expected: usize,
    one_thread: Option<OneThread>,
    /// The old queue order (the slots', not the dearest first): only the
    /// tests that compare the two set it.
    pub(crate) slot_order: bool,
    work: [Option<Box<ChannelWork>>; SLOTS],
    /// The last block's channels sent to workers (bit n: channel n) and the
    /// audio thread's wait for them, in ns (`last_block`).
    last_sent: u8,
    last_wait_ns: u32,
    /// The shortest time after which a channel counts as late (`wait`);
    /// none: the wait has no end, outside a device's callback.
    patience: Option<Duration>,
    /// The frames of silence played while a channel was out.
    silent_frames: usize,
    given_up: bool,
}

impl std::fmt::Debug for ChannelWorkers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelWorkers")
            .field("threads", &self.threads.len())
            .finish_non_exhaustive()
    }
}

impl ChannelWorkers {
    /// Starts `threads` workers (none: the audio thread renders every
    /// channel), at real-time priority for a device calling back every
    /// `period_frames` frames. Allocates and spawns: never on the audio
    /// thread. The workers are used once they are all ready (see
    /// `threads_now`).
    pub(crate) fn new(sample_rate: u32, threads: usize, period_frames: u32) -> Self {
        let plan = match threads {
            0 => Threading::One(OneThread::Requested),
            n => Threading::Workers(n),
        };
        Self::planned(sample_rate, plan, period_frames)
    }

    /// `new` for a `plan` from `plan_for`.
    pub(crate) fn planned(sample_rate: u32, plan: Threading, period_frames: u32) -> Self {
        let wanted = match plan {
            Threading::Workers(n) => n,
            Threading::One(why) => {
                log::info!(
                    "channels rendered on the audio thread alone: {}",
                    why.describe()
                );
                0
            }
        };
        let shared = Arc::new(Shared {
            todo: ArrayQueue::new(SLOTS),
            done: ArrayQueue::new(SLOTS),
            stop: AtomicBool::new(false),
            ready: AtomicUsize::new(0),
            no_real_time: AtomicBool::new(false),
            died: AtomicBool::new(false),
            times: Arc::new(Times::new(sample_rate, period_frames)),
            workgroup: workgroup::choice(),
            period_ticks: workgroup::period_ticks(sample_rate, period_frames),
            sent_ticks: AtomicU64::new(0),
            workgroup_status: AtomicU8::new(0),
        });
        worker_times::register(&shared.times);
        let threads: Box<[Thread]> = (0..wanted)
            .filter_map(|i| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("fades-channel-{i}"))
                    .spawn(move || work(&shared, i, sample_rate, period_frames, wanted))
                    .inspect_err(|e| log::error!("could not start channel worker {i}: {e}"))
                    .ok()
                    .map(|handle| handle.thread().clone())
            })
            .collect();
        Self {
            shared,
            expected: threads.len(),
            one_thread: match plan {
                Threading::One(why) => Some(why),
                Threading::Workers(_) => None,
            },
            threads,
            slot_order: false,
            work: std::array::from_fn(|i| Some(Box::new(ChannelWork::new(i, sample_rate)))),
            last_sent: 0,
            last_wait_ns: 0,
            patience: None,
            silent_frames: 0,
            given_up: false,
        }
    }

    /// How to render on this machine: the cores say.
    pub(crate) fn plan_for() -> Threading {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        threading(worker_count(cores, performance_cores(), reserve()), false)
    }

    /// What renders the channels now: safe to ask from any thread.
    pub(crate) fn threads_now(&self) -> ChannelThreads {
        if let Some(why) = self.one_thread {
            ChannelThreads::One(why)
        } else if self.shared.died.load(Ordering::Acquire) {
            ChannelThreads::One(OneThread::WorkerDied)
        } else if self.shared.no_real_time.load(Ordering::Acquire) {
            ChannelThreads::One(OneThread::NoRealTime)
        } else if self.expected == 0 {
            ChannelThreads::One(OneThread::FewCores)
        } else if self.shared.ready.load(Ordering::Acquire) < self.expected {
            ChannelThreads::Starting
        } else {
            ChannelThreads::Workers(self.expected)
        }
    }

    /// Whether the workers may be sent channels: every one has real-time
    /// priority and waits for work. Three atomic loads, nothing more.
    fn usable(&self) -> bool {
        self.expected > 0
            && !self.shared.no_real_time.load(Ordering::Relaxed)
            && !self.shared.died.load(Ordering::Relaxed)
            && self.shared.ready.load(Ordering::Acquire) >= self.expected
    }

    /// Renders `frames` frames of every channel's `sources`, side by side
    /// when more than one has something to play. Afterwards `output` holds
    /// what each rendered, and nothing for one that is still out (`whole`).
    /// Only with every channel home.
    pub(crate) fn render(
        &mut self,
        channels: &mut Channels<'_>,
        sources: [Source; SLOTS],
        filter: (FilterModel, f32),
        frames: usize,
    ) {
        let len = 2 * frames;
        let busy: [bool; SLOTS] = std::array::from_fn(|i| match sources[i] {
            Source::None => false,
            Source::Deck => channels.decks[i].state().loaded,
            Source::Sample => true,
        });
        let side_by_side = self.usable() && busy.iter().filter(|&&b| b).count() > 1;
        let began = side_by_side.then(|| self.shared.times.now());
        let mut costs = [0u64; SLOTS];
        for (i, cost) in costs.iter_mut().enumerate() {
            if let Some(work) = &mut self.work[i] {
                (work.source, work.len, work.filter) = (sources[i], len, filter);
                *cost = work.cost_ns;
                (work.run_ns, work.wake_ns) = (0, 0);
            }
        }
        self.last_sent = 0;
        let (order, count) = if side_by_side {
            self.queue_order(&costs, busy)
        } else {
            ([0; SLOTS], 0)
        };
        let mut sent = 0usize;
        for &i in &order[..count] {
            let Some(mut work) = self.work[i].take() else {
                continue;
            };
            work.swap(channels);
            if sent == 0 {
                self.shared.times.mark_sent();
                if self.shared.workgroup == Choice::On {
                    // When the workers' instance began: one clock read and a
                    // store.
                    let now = workgroup_ffi::now_ticks();
                    self.shared.sent_ticks.store(now, Ordering::Release);
                }
            }
            match self.shared.todo.push(work) {
                Ok(()) => {
                    sent += 1;
                    self.last_sent |= 1 << i;
                }
                // Cannot happen (the queue holds every channel): render here.
                Err(mut work) => {
                    work.run_caught(&self.shared.times, 0);
                    self.finish(channels, work);
                }
            }
        }
        // The audio thread renders one channel itself.
        let unparking = self.shared.times.now();
        for thread in self.threads.iter().take(sent.saturating_sub(1)) {
            thread.unpark();
        }
        self.shared.times.unparked(unparking);
        // In place: silence costs nothing, and one channel alone gains
        // nothing from a worker.
        for i in 0..SLOTS {
            if sources[i] != Source::None && !(side_by_side && busy[i]) {
                self.render_in_place(channels, i, filter);
            }
        }
        #[cfg(test)]
        late_tests::before_sharing(len, sent);
        while let Some(mut work) = self.shared.todo.pop() {
            sent -= 1;
            // Caught like on a worker: the box goes back, the panic is raised after.
            work.run_caught(&self.shared.times, 0);
            self.finish(channels, work);
        }
        let waiting = self.shared.times.now();
        self.wait(channels, sent, waiting, frames);
        self.last_wait_ns = 0;
        if let Some(began) = began {
            let waited = self.shared.times.waited(waiting);
            self.last_wait_ns = u32::try_from(waited).unwrap_or(u32::MAX);
            self.shared.times.rendered(began, frames);
        }
        self.raise_failure();
    }

    /// A channel's rendering failed, on whichever thread: fails here, with
    /// every box that came back in its place.
    pub(crate) fn raise_failure(&mut self) {
        if let Some(panic) = self.work.iter_mut().flatten().find_map(|w| w.panic.take()) {
            std::panic::resume_unwind(panic);
        }
    }

    /// The busy channels in the order they are queued: the dearest first.
    fn queue_order(&self, costs: &[u64; SLOTS], busy: [bool; SLOTS]) -> ([usize; SLOTS], usize) {
        if self.slot_order {
            let mut order = [0usize; SLOTS];
            let mut count = 0;
            for i in (0..SLOTS).filter(|&i| busy[i]) {
                order[count] = i;
                count += 1;
            }
            return (order, count);
        }
        dispatch_order(costs, busy)
    }

    /// Renders channel `i` on the audio thread, where it is. A failure is
    /// kept like a worker's: other channels may be out, and are waited for
    /// before it is raised.
    fn render_in_place(
        &mut self,
        channels: &mut Channels<'_>,
        i: usize,
        filter: (FilterModel, f32),
    ) {
        let Some(work) = &mut self.work[i] else {
            return;
        };
        let started = self.shared.times.now();
        let rendered = std::panic::catch_unwind(AssertUnwindSafe(|| {
            #[cfg(test)]
            assert!(
                tests::FAIL_IN_PLACE.load(std::sync::atomic::Ordering::Relaxed) != work.len,
                "a channel's render fails in place"
            );
            render(
                work.source,
                &mut channels.decks[i],
                channels.samples[i].as_deref_mut(),
                &mut channels.strips[i],
                &mut Buffers {
                    layers: &mut work.layers,
                    out: &mut work.out,
                    bypass: &mut work.bypass,
                },
                work.len,
                filter,
            );
        }));
        work.panic = rendered.err();
        work.ran(&self.shared.times, started, 0);
    }

    /// Waits for the `sent` channels the workers render, since `waiting`,
    /// in a block of `frames` frames; in a device's callback, or once a
    /// worker died, no longer than `wait_limit`. The clock is only read once
    /// the spins are over.
    fn wait(&mut self, channels: &mut Channels<'_>, mut sent: usize, waiting: u64, frames: usize) {
        let mut spins = 0u32;
        while sent > 0 {
            if let Some(work) = self.shared.done.pop() {
                sent -= 1;
                self.finish(channels, work);
            } else if spins < SPINS_BEFORE_YIELD {
                spins += 1;
                std::hint::spin_loop();
            } else {
                if spins == SPINS_BEFORE_YIELD {
                    spins += 1;
                    self.shared.times.yielded();
                }
                // A dead worker's channel never comes: no wait without end then.
                let died = self.shared.died.load(Ordering::Relaxed);
                if let Some(patience) = self.patience.or(died.then_some(PATIENCE)) {
                    let limit = wait_limit(patience, frames, self.shared.times.sample_rate);
                    if self.shared.times.now().saturating_sub(waiting) > limit {
                        worker_times::note_late(sent);
                        return;
                    }
                }
                std::thread::yield_now();
            }
        }
    }

    /// The renderer plays in a device's callback from now on: a wait for
    /// the workers has an end.
    pub(crate) fn limit_waits(&mut self) {
        self.patience = Some(PATIENCE);
    }

    /// Waits as `other` does (an engine rendering inside another's callback).
    pub(crate) fn wait_like(&mut self, other: &Self) {
        self.patience = other.patience;
    }

    /// Whether every channel's box is here, and so its deck, sample deck and
    /// stem controls in their places: what is there meanwhile are the box's
    /// spares, and neither commands nor the screen may meet them.
    pub(crate) fn whole(&self) -> bool {
        self.work.iter().all(Option::is_some)
    }

    /// Puts back the channels that came in late, without waiting. Whether
    /// every one is home now.
    pub(crate) fn take_back(&mut self, channels: &mut Channels<'_>) -> bool {
        while let Some(work) = self.shared.done.pop() {
            self.finish(channels, work);
        }
        let whole = self.whole();
        if whole {
            (self.silent_frames, self.given_up) = (0, false);
        }
        whole
    }

    /// `frames` frames of silence were played because a channel is out. A
    /// second of them, or a dead worker, and the channel is given up.
    pub(crate) fn note_silence(&mut self, frames: usize) {
        worker_times::note_silent_callback();
        self.silent_frames = self.silent_frames.saturating_add(frames);
        let second = self.shared.times.sample_rate as usize;
        if self.silent_frames >= second || self.shared.died.load(Ordering::Acquire) {
            self.given_up = true;
        }
    }

    /// Whether a channel is out for good: only a new engine plays again.
    pub(crate) fn given_up(&self) -> bool {
        self.given_up
    }

    /// New workers (`planned`) in the place of these, which retire on their
    /// own. A channel still out is waited for first, a second at most: its
    /// deck is in it. One that does not come is given up, and nothing is
    /// replaced. Sleeps, allocates and spawns: never on the audio thread.
    pub(crate) fn restart(
        &mut self,
        channels: &mut Channels<'_>,
        plan: Threading,
        period_frames: u32,
    ) {
        let nap = Duration::from_millis(5);
        let mut waited = Duration::ZERO;
        while !self.take_back(channels) {
            if waited >= RESTART_WAIT {
                log::error!("a channel never came back from its worker: the engine has to restart");
                self.given_up = true;
                return;
            }
            std::thread::sleep(nap);
            waited += nap;
        }
        let patience = self.patience;
        *self = Self::planned(self.shared.times.sample_rate, plan, period_frames);
        self.patience = patience;
    }

    /// Puts a rendered channel's parts back in their places.
    fn finish(&mut self, channels: &mut Channels<'_>, mut work: Box<ChannelWork>) {
        work.swap(channels);
        let i = work.index;
        self.work[i] = Some(work);
    }

    /// The timing counters since the last call.
    #[cfg(test)]
    pub(crate) fn timing(&self) -> crate::worker_times::Window {
        self.shared.times.take()
    }

    /// Which thread rendered channel `i` last (0: the audio thread, n:
    /// worker n - 1).
    #[cfg(test)]
    pub(crate) fn ran_by(&self, i: usize) -> u8 {
        self.work[i].as_ref().map_or(0, |w| w.ran_by)
    }

    /// Which thread rendered channel `i` last, and how long it took
    /// (smoothed, in nanoseconds).
    #[cfg(test)]
    pub(crate) fn last_run(&self, i: usize) -> (u8, u64) {
        self.work[i]
            .as_ref()
            .map_or((0, 0), |w| (w.ran_by, w.cost_ns))
    }

    /// The last block, for the Diagnose recorder: fills each channel's
    /// rendering time, wake and thread, the channels sent to workers and the
    /// audio thread's wait for them.
    pub(crate) fn last_block(&self, record: &mut crate::callback_ring::CallbackRecord) {
        self.last_channels(&mut record.channels);
        record.side_by_side = self.last_sent;
        record.wait_ns = self.last_wait_ns;
        record.workgroup = self.shared.workgroup_status.load(Ordering::Relaxed);
    }

    /// Each channel's rendering time, wake and thread in the last block.
    pub(crate) fn last_channels(
        &self,
        channels: &mut [crate::callback_ring::ChannelRecord; SLOTS],
    ) {
        for (channel, work) in channels.iter_mut().zip(&self.work) {
            if let Some(work) = work {
                (channel.run_ns, channel.wake_ns, channel.ran_by) =
                    (work.run_ns, work.wake_ns, work.ran_by);
            }
        }
    }

    /// Channel `i`'s sound as last rendered, and its stems' share that skips
    /// the effects.
    pub(crate) fn output(&self, i: usize, len: usize) -> Option<(&[f32], &[f32])> {
        self.work[i]
            .as_ref()
            .map(|w| (&w.out[..len], &w.bypass[..len]))
    }
}

impl Drop for ChannelWorkers {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        for thread in &self.threads {
            thread.unpark();
        }
    }
}

/// Workers to start: one per channel beyond the audio thread's, but only
/// as many as there are fast cores to spare. With `performance` cores known
/// (Apple silicon has fast and slow ones), the audio thread and the rest of
/// the app keep `reserve` of them (two on a computer, one on an iPhone or
/// iPad, which has two in all): a worker that lands on a slow core takes
/// about three times as long and holds the whole block back. Otherwise,
/// every core but the audio thread's.
pub(crate) fn worker_count(cores: usize, performance: Option<usize>, reserve: usize) -> usize {
    let spare = match performance {
        Some(fast) => fast.saturating_sub(reserve).max(1),
        None => cores.saturating_sub(1),
    };
    (DECKS - 1).min(spare)
}

/// The fast cores an iPhone or iPad has, when the system does not say: the
/// known layout of the Apple chips by core count (2 fast cores up to 6
/// cores, A11 to A18; 4 above, the M-series iPads). The same rule as
/// `fades_separate::threads::ios_performance_cores`, which the engine cannot
/// call (it does not depend on that crate).
pub(crate) fn fast_cores_by_count(cores: usize) -> usize {
    if cores <= 6 { 2.min(cores) } else { 4 }
}

/// Fast cores to leave to the audio thread and the app: two on a computer,
/// one where the chip has only two (iPhone, iPad).
fn reserve() -> usize {
    if cfg!(target_os = "ios") { 1 } else { 2 }
}

/// The machine's performance cores, where it has two kinds (Apple silicon:
/// `hw.perflevel0.physicalcpu`; an iPhone or iPad without that name: by the
/// core count); `None` when unknown. Asked once: the count cannot change
/// while the app runs.
fn performance_cores() -> Option<usize> {
    static CORES: OnceLock<Option<usize>> = OnceLock::new();
    *CORES.get_or_init(|| {
        if !cfg!(target_vendor = "apple") {
            return None;
        }
        let asked = crate::sched_ffi::sysctl_count(c"hw.perflevel0.physicalcpu");
        let cores = asked.or_else(|| {
            cfg!(target_os = "ios").then(|| {
                fast_cores_by_count(std::thread::available_parallelism().map_or(1, usize::from))
            })
        });
        log::info!("performance cores: {cores:?} (system said {asked:?})");
        cores
    })
}

/// Says when its worker ends by a failure of its own, outside a channel's
/// rendering (`run_caught`): the channel it had is gone.
struct Watched<'a>(&'a Shared, usize);

impl Drop for Watched<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.died.store(true, Ordering::Release);
            log::error!("channel worker {} died", self.1);
        }
    }
}

fn work(shared: &Shared, index: usize, sample_rate: u32, period_frames: u32, total: usize) {
    let _watched = Watched(shared, index);
    // The user-interactive class first: the real-time policy below must come
    // after, or the class would replace it.
    if !crate::sched_ffi::set_user_interactive() {
        log::warn!("channel worker {index}: the user-interactive class was refused");
    }
    // Real-time priority like the audio thread's, so that other programs do
    // not hold a channel back. Without it a worker is worse than none (the
    // audio thread waits on it): say so once and leave the channels to the
    // audio thread for good.
    let _real_time = match audio_thread_priority::promote_current_thread_to_real_time(
        period_frames,
        sample_rate,
    ) {
        Ok(handle) => handle,
        Err(e) => {
            if !shared.no_real_time.swap(true, Ordering::AcqRel) {
                log::warn!(
                    "channel worker without real-time priority ({e}): \
                         the channels are rendered on the audio thread alone"
                );
            }
            return;
        }
    };
    // This thread only renders: a panic here keeps the hook's work short.
    crate::stream_guard::mark_audio_render();
    // A work interval of its own, joined until the worker stops (the
    // membership is dropped first, then the interval).
    let interval = workgroup::interval(shared.workgroup);
    let (member, joined) = workgroup::join(shared.workgroup, interval.as_ref());
    note_joined(shared, index, joined);
    if shared.ready.fetch_add(1, Ordering::AcqRel) + 1 == total {
        log::info!(
            "{total} channel workers ready, at real-time priority; work interval {}",
            joined_summary(shared, total, joined)
        );
    }
    // Whether this worker's last instance failed to open.
    let mut failed = false;
    loop {
        // When this worker last finished a channel since it woke: a channel
        // taken after that waited for the worker, not for its wake.
        let mut free_since = None;
        // The instance of the work interval opened for these channels.
        let mut open = false;
        while let Some(mut work) = shared.todo.pop() {
            if let (Some(member), None) = (&member, free_since) {
                let start = shared.sent_ticks.load(Ordering::Acquire);
                open = workgroup::open(member, start, shared.period_ticks);
                if failed == open {
                    failed = !open;
                    let bit = workgroup::failed_bit(index);
                    if failed {
                        shared.workgroup_status.fetch_or(bit, Ordering::Relaxed);
                    } else {
                        shared.workgroup_status.fetch_and(!bit, Ordering::Relaxed);
                    }
                }
            }
            #[cfg(test)]
            late_tests::worker_took(work.len);
            let (started, wake) = shared.times.worker_started(index, free_since);
            work.wake_ns = u32::try_from(wake).unwrap_or(u32::MAX);
            work.run_caught(&shared.times, u8::try_from(index + 1).unwrap_or(u8::MAX));
            free_since = Some(shared.times.worker_finished(index, started));
            // Cannot fail: the queue holds every channel.
            let returned = shared.done.push(work);
            debug_assert!(returned.is_ok(), "the done queue holds every channel");
        }
        if let (Some(member), true) = (&member, open)
            && member.finish().is_err()
        {
            // Cannot happen (this member opened it): shown like a failed open.
            failed = true;
            let bit = workgroup::failed_bit(index);
            shared.workgroup_status.fetch_or(bit, Ordering::Relaxed);
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        std::thread::park();
    }
    // Leaving: the membership is dropped here, on this thread.
    let bits = workgroup::member_bit(index) | workgroup::failed_bit(index);
    shared.workgroup_status.fetch_and(!bits, Ordering::Relaxed);
    drop(member);
}

/// Notes worker `index`'s join in the status bits; the first failure of
/// the process is logged.
fn note_joined(shared: &Shared, index: usize, joined: Joined) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    match joined {
        Joined::Member(_) => {
            let bit = workgroup::member_bit(index);
            shared.workgroup_status.fetch_or(bit, Ordering::Relaxed);
        }
        Joined::Off(_) => {}
        Joined::NoInterval | Joined::Failed(_) => {
            if !WARNED.swap(true, Ordering::Relaxed) {
                log::warn!(
                    "channel worker {index}: no work interval ({joined:?}); \
                     it renders without one"
                );
            }
        }
    }
}

/// The ready line's account of the work interval: `last`, the last ready
/// worker's join.
fn joined_summary(shared: &Shared, total: usize, last: Joined) -> String {
    match shared.workgroup {
        Choice::Off(_) => shared.workgroup.describe().to_owned(),
        Choice::On => {
            let status = shared.workgroup_status.load(Ordering::Relaxed);
            let members = (status & 0x0F).count_ones();
            match last {
                Joined::Member(threads) => format!(
                    "on: joined by {members} of {total} (the system advises {threads} threads)"
                ),
                other => format!("on: joined by {members} of {total} (last: {other:?})"),
            }
        }
    }
}

#[cfg(test)]
mod late_tests;

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::{ChannelThreads, ChannelWorkers, OneThread, Threading, threading};

    use fades_sampler::{CellAudio, CellParams, Command as SampleCommand};

    use crate::{
        Command, Controller, DeckCommand, Grid, KeylockEngine, Renderer, SampleDeckCommand, Stems,
        SyncCommand, Track, channel_with_workers,
    };

    /// Channels rendering blocks of this many samples fail (`ChannelWork::run`);
    /// 0: none. Only the test that sets it renders blocks of that size.
    pub(super) static FAIL: AtomicUsize = AtomicUsize::new(0);
    /// The same, for channels rendered in place on the audio thread
    /// (`render_in_place`): what plays where no worker has real-time priority.
    pub(super) static FAIL_IN_PLACE: AtomicUsize = AtomicUsize::new(0);

    const RATE: u32 = 48_000;
    const BLOCK: usize = 192;

    fn track(freq: f32) -> Track {
        let step = freq * std::f32::consts::TAU / RATE as f32;
        let samples = (0..RATE as usize * 6)
            .flat_map(|i| {
                let x = (i as f32 * step).sin() * 0.3;
                [x, -x]
            })
            .collect();
        Track::from_stereo(RATE, samples)
    }

    /// Fine stems, Light stems, a plain track and a sample deck, synced.
    fn set_up(controller: &mut Controller) {
        let stems =
            |base: f32| Arc::new(Stems(std::array::from_fn(|k| track(base * (k + 1) as f32))));
        let mut sample = fades_sampler::SampleDeck::new(RATE);
        for command in [
            SampleCommand::SetBaseBpm(124.0),
            SampleCommand::LoadCell {
                slot: 0,
                cell: 0,
                audio: CellAudio {
                    track: Arc::new(track(330.0)),
                    params: CellParams::default(),
                },
            },
            SampleCommand::Play(true),
            SampleCommand::Trigger {
                slot: 0,
                cell: 0,
                pressed: true,
            },
        ] {
            sample.handle(command);
        }
        let commands = [
            Command::Deck(0, DeckCommand::LoadStems(stems(110.0))),
            Command::Deck(1, DeckCommand::LoadStems(stems(150.0))),
            Command::Deck(2, DeckCommand::Load(Arc::new(track(440.0)))),
            Command::SampleDeck(3, SampleDeckCommand::Install(Box::new(sample))),
        ];
        for command in commands {
            controller.send(command).unwrap();
        }
        for deck in 0..3 {
            for command in [
                DeckCommand::SetGrid(Some(Grid::new(120.0 + 4.0 * deck as f64, 0.0))),
                DeckCommand::SetKeylock(true),
                DeckCommand::Play,
            ] {
                controller.send(Command::Deck(deck, command)).unwrap();
            }
            controller
                .send(Command::Sync(SyncCommand::SetSync(deck, deck > 0)))
                .unwrap();
        }
        let fine = controller.keylock_command(0, KeylockEngine::Fine).unwrap();
        controller.send(fine).unwrap();
    }

    /// What happens at block `b`: jumps, tempo, a loop, a scratch.
    fn events(b: usize) -> Vec<Command> {
        let deck = |d, c| vec![Command::Deck(d, c)];
        match b {
            40 => deck(0, DeckCommand::Seek { seconds: 2.5 }),
            70 => deck(0, DeckCommand::SetTempo(1.04)),
            90 => deck(1, DeckCommand::Seek { seconds: 1.0 }),
            110 => deck(0, DeckCommand::AutoLoop { beats: 1.0 }),
            150 => deck(2, DeckCommand::ScratchStart),
            155 => deck(2, DeckCommand::ScratchMove(0.05)),
            165 => deck(2, DeckCommand::ScratchEnd),
            180 => deck(0, DeckCommand::LoopToggle),
            200 => deck(1, DeckCommand::Pause),
            _ => Vec::new(),
        }
    }

    pub(super) fn engine(workers: usize) -> (Renderer, Controller) {
        let (renderer, mut controller) = channel_with_workers(RATE, workers);
        set_up(&mut controller);
        (renderer, controller)
    }

    /// An engine rendering as `plan` says.
    fn engine_planned(plan: Threading) -> (Renderer, Controller) {
        let (renderer, mut controller) =
            crate::build(RATE, ChannelWorkers::planned(RATE, plan, 256));
        set_up(&mut controller);
        (renderer, controller)
    }

    /// Waits until the workers have started (or given up).
    pub(super) fn started(renderer: &Renderer) -> ChannelThreads {
        for _ in 0..500 {
            match renderer.channel_threads() {
                ChannelThreads::Starting => std::thread::sleep(Duration::from_millis(10)),
                now => return now,
            }
        }
        panic!("the workers never started");
    }

    /// Workers that are ready render side by side; where the machine gives
    /// no real-time priority (not macOS) the fallback is what is checked.
    fn assert_side_by_side(now: ChannelThreads, workers: usize) {
        match now {
            ChannelThreads::Workers(n) => assert_eq!(n, workers),
            ChannelThreads::One(OneThread::NoRealTime) if !cfg!(target_os = "macos") => {}
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn workers_fit_the_fast_cores_and_leave_some_of_them() {
        use super::{fast_cores_by_count, worker_count};
        // A large Apple chip (12 fast cores), a small one (4 fast, 6 slow).
        assert_eq!(worker_count(16, Some(12), 2), 3);
        assert_eq!(worker_count(10, Some(4), 2), 2);
        assert_eq!(worker_count(8, Some(2), 2), 1);
        assert_eq!(worker_count(8, Some(3), 2), 1);
        // An iPhone or iPad keeps one of its fast cores for the audio thread:
        // 2 fast cores give 1 worker, the M-series' 4 give 3.
        assert_eq!(worker_count(6, Some(2), 1), 1);
        assert_eq!(worker_count(8, Some(4), 1), 3);
        assert_eq!(
            worker_count(6, Some(1), 1),
            1,
            "never none from the fast cores"
        );
        // One kind of core: every core but the audio thread's.
        assert_eq!(worker_count(16, None, 2), 3);
        assert_eq!(worker_count(2, None, 2), 1);
        assert_eq!(worker_count(1, None, 2), 0);
        // The known layout of the chips, when the system does not say.
        assert_eq!(fast_cores_by_count(6), 2);
        assert_eq!(fast_cores_by_count(2), 2);
        assert_eq!(fast_cores_by_count(1), 1);
        assert_eq!(fast_cores_by_count(8), 4);
    }

    #[test]
    fn a_channel_that_fails_on_any_thread_comes_back_and_plays_on() {
        // Blocks of a size no other test renders: only these fail.
        const ODD: usize = 77;
        let (mut renderer, mut controller) = engine(1);
        let now = started(&renderer);
        assert_side_by_side(now, 1);
        // Where the workers are up the failure is on one of them; where no
        // worker has real-time priority every channel renders in place.
        let fail = if matches!(now, ChannelThreads::Workers(_)) {
            &FAIL
        } else {
            &FAIL_IN_PLACE
        };
        let mut out = [0.0f32; 4 * ODD];
        renderer.render(&mut out, 4, Some((2, 3)));
        fail.store(2 * ODD, Ordering::Relaxed);
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            renderer.render(&mut out, 4, Some((2, 3)));
        }));
        fail.store(0, Ordering::Relaxed);
        assert!(failed.is_err(), "the failure reaches the audio callback");
        let boxes = &renderer.channel_workers.work;
        assert!(
            boxes.iter().all(Option::is_some),
            "every channel's box is back"
        );
        let mut heard = 0.0f32;
        for _ in 0..20 {
            renderer.render(&mut out, 4, Some((2, 3)));
            heard = out.iter().fold(heard, |m, x| m.max(x.abs()));
        }
        assert!(heard > 0.1, "the decks play on: {heard}");
        assert!(controller.state().decks[0].playing);
    }

    const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

    /// FNV-1a over the bit patterns of `block`, continuing from `hash`.
    fn fnv(hash: u64, block: &[f32]) -> u64 {
        block.iter().fold(hash, |h, x| {
            x.to_bits()
                .to_le_bytes()
                .iter()
                .fold(h, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
        })
    }

    #[test]
    fn channels_rendered_side_by_side_sound_the_same_as_one_by_one() {
        let (mut serial, mut serial_control) = engine(0);
        let mut parallel: Vec<_> = [1, 3].into_iter().map(engine).collect();
        // The audio thread alone, as a caller can ask for it.
        parallel.push(engine_planned(Threading::One(OneThread::Requested)));
        let mut expected = [0.0f32; 4 * BLOCK];
        let mut got = [0.0f32; 4 * BLOCK];
        let mut heard = 0.0f32;
        // A hash of every sample of every block, per engine: serial first.
        let mut hashes = vec![FNV_START; 1 + parallel.len()];
        for b in 0..240 {
            for control in
                std::iter::once(&mut serial_control).chain(parallel.iter_mut().map(|(_, c)| c))
            {
                for command in events(b) {
                    control.send(command).unwrap();
                }
            }
            if b == 20 {
                // The first blocks played while the workers were starting.
                assert_side_by_side(started(&parallel[0].0), 1);
                assert_side_by_side(started(&parallel[1].0), 3);
                assert_eq!(
                    started(&parallel[2].0),
                    ChannelThreads::One(OneThread::Requested)
                );
            }
            serial.render(&mut expected, 4, Some((2, 3)));
            heard = expected.iter().fold(heard, |m, x| m.max(x.abs()));
            hashes[0] = fnv(hashes[0], &expected);
            for (n, (renderer, _)) in parallel.iter_mut().enumerate() {
                renderer.render(&mut got, 4, Some((2, 3)));
                hashes[1 + n] = fnv(hashes[1 + n], &got);
                let same = expected
                    .iter()
                    .zip(&got)
                    .all(|(a, b)| a.to_bits() == b.to_bits());
                assert!(same, "block {b} differs");
            }
        }
        assert!(heard > 0.1, "the decks are heard: {heard}");
        eprintln!(
            "output hash: audio thread alone {:016x}, 1 worker {:016x}, 3 workers {:016x}, preference {:016x}",
            hashes[0], hashes[1], hashes[2], hashes[3]
        );
        assert!(
            hashes.iter().all(|h| *h == hashes[0]),
            "the hashes are equal"
        );
        let state = serial_control.state();
        assert_eq!(state.decks[0].keylock_engine, KeylockEngine::Fine);
        assert!(state.sample_deck[3].is_some());
    }

    #[test]
    fn the_way_to_one_thread_is_decided_from_what_is_known() {
        // (workers the cores allow, real-time failed)
        let one = Threading::One;
        assert_eq!(threading(3, false), Threading::Workers(3));
        assert_eq!(threading(0, false), one(OneThread::FewCores));
        assert_eq!(threading(3, true), one(OneThread::NoRealTime));
        assert_eq!(threading(0, true), one(OneThread::FewCores));
    }

    #[test]
    fn workers_that_cannot_get_real_time_priority_are_never_used() {
        let (mut renderer, _control) = engine(3);
        let (mut serial, _serial_control) = engine(0);
        started(&renderer);
        // What a worker does when its promotion fails.
        renderer
            .channel_workers
            .shared
            .no_real_time
            .store(true, Ordering::Release);
        assert_eq!(
            renderer.channel_threads(),
            ChannelThreads::One(OneThread::NoRealTime)
        );
        assert!(!renderer.channel_workers.usable());
        let (mut expected, mut got) = ([0.0f32; 4 * BLOCK], [0.0f32; 4 * BLOCK]);
        for b in 0..30 {
            serial.render(&mut expected, 4, Some((2, 3)));
            renderer.render(&mut got, 4, Some((2, 3)));
            let same = expected
                .iter()
                .zip(&got)
                .all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(same, "block {b} differs");
        }
        assert!(
            renderer.channel_workers.shared.todo.is_empty(),
            "nothing was sent to a worker"
        );
    }

    #[test]
    fn workers_join_a_work_interval_where_the_platform_has_one() {
        let (mut renderer, _control) = engine(3);
        let now = started(&renderer);
        let mut out = [0.0f32; 4 * BLOCK];
        for _ in 0..30 {
            renderer.render(&mut out, 4, Some((2, 3)));
        }
        let mut record = crate::callback_ring::CallbackRecord::default();
        renderer.channel_workers.last_block(&mut record);
        let on = renderer.channel_workers.shared.workgroup == super::Choice::On;
        if on && now == ChannelThreads::Workers(3) {
            assert_eq!(record.workgroup & 0x0F, 0b111, "every worker joined");
            assert_eq!(record.workgroup >> 4, 0, "every instance opened");
        } else {
            assert_eq!(record.workgroup, 0, "no work interval: {now:?}");
        }
        // Stopped, the workers leave.
        let status = Arc::clone(&renderer.channel_workers.shared);
        drop(renderer);
        for _ in 0..500 {
            if status.workgroup_status.load(Ordering::Relaxed) == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the workers never left their work interval");
    }

    #[test]
    fn restarting_the_workers_starts_them_before_they_are_used() {
        let (mut renderer, _control) = engine(3);
        started(&renderer);
        // As many as this machine allows: they start before they are used.
        renderer.restart_workers(128);
        let mut out = [0.0f32; 4 * BLOCK];
        renderer.render(&mut out, 4, Some((2, 3)));
        assert_ne!(
            started(&renderer),
            ChannelThreads::Starting,
            "the workers settle"
        );
    }
}
