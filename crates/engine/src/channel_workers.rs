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

use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::Thread;

use crossbeam_queue::ArrayQueue;
use fades_deck::{Deck, STEMS};
use fades_mixer::FilterModel;
use fades_mixer::stem_strip::StemStrip;
use fades_sampler::SampleDeck;

use crate::{DECKS, MAX_BLOCK_FRAMES, SLOTS};

/// Spins of the waiting audio thread before it starts yielding its core.
const SPINS_BEFORE_YIELD: u32 = 1 << 14;

/// What a channel plays this callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// Nothing to render here (a live input).
    None,
    Deck,
    Sample,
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
    fn run_caught(&mut self) {
        self.panic = std::panic::catch_unwind(AssertUnwindSafe(|| self.run())).err();
    }
}

struct Buffers<'a> {
    layers: &'a mut [Box<[f32]>; STEMS + 1],
    out: &'a mut [f32],
    bypass: &'a mut [f32],
}

/// Renders `len` samples of a channel's source into `buffers.out` (and the
/// stems' bypass share into `buffers.bypass`).
fn render(
    source: Source,
    deck: &mut Deck,
    sample: Option<&mut SampleDeck>,
    strip: &mut StemStrip,
    buffers: &mut Buffers<'_>,
    len: usize,
    filter: (FilterModel, f32),
) {
    let [a, b, c, d, mix] = &mut *buffers.layers;
    let mut stems = [&mut a[..len], &mut b[..len], &mut c[..len], &mut d[..len]];
    let (out, bypass) = (&mut buffers.out[..len], &mut buffers.bypass[..len]);
    match source {
        Source::None => {}
        Source::Sample => {
            if let Some(sample) = sample {
                sample.process(&mut stems);
            }
            strip.process(&mut stems, out, bypass, filter);
        }
        Source::Deck if deck.has_stems() => {
            let [a, b, c, d] = stems;
            let mut layers = [a, b, c, d, &mut mix[..len]];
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
        Source::Deck => deck.process(out),
    }
}

struct Shared {
    todo: ArrayQueue<Box<ChannelWork>>,
    done: ArrayQueue<Box<ChannelWork>>,
    stop: AtomicBool,
}

/// The worker threads and every channel's rendering box.
pub(crate) struct ChannelWorkers {
    shared: Arc<Shared>,
    threads: Box<[Thread]>,
    work: [Option<Box<ChannelWork>>; SLOTS],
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
    /// thread.
    pub(crate) fn new(sample_rate: u32, threads: usize, period_frames: u32) -> Self {
        let shared = Arc::new(Shared {
            todo: ArrayQueue::new(SLOTS),
            done: ArrayQueue::new(SLOTS),
            stop: AtomicBool::new(false),
        });
        let threads = (0..threads)
            .filter_map(|i| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("fades-channel-{i}"))
                    .spawn(move || work(&shared, sample_rate, period_frames))
                    .inspect_err(|e| log::error!("could not start channel worker {i}: {e}"))
                    .ok()
                    .map(|handle| handle.thread().clone())
            })
            .collect();
        Self {
            shared,
            threads,
            work: std::array::from_fn(|i| Some(Box::new(ChannelWork::new(i, sample_rate)))),
        }
    }

    /// The workers to start by default (`worker_count`) on this machine.
    pub(crate) fn default_threads() -> usize {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        worker_count(cores, performance_cores())
    }

    /// Renders `frames` frames of every channel's `sources`, side by side
    /// when more than one has something to play. Afterwards `output` holds
    /// what each rendered.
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
        let side_by_side = !self.threads.is_empty() && busy.iter().filter(|&&b| b).count() > 1;
        let mut sent = 0usize;
        for i in 0..SLOTS {
            let Some(work) = &mut self.work[i] else {
                continue;
            };
            (work.source, work.len, work.filter) = (sources[i], len, filter);
            if sources[i] == Source::None {
                continue;
            }
            if !(side_by_side && busy[i]) {
                // In place: silence costs nothing, and one channel alone
                // gains nothing from a worker.
                render(
                    sources[i],
                    &mut channels.decks[i],
                    channels.samples[i].as_deref_mut(),
                    &mut channels.strips[i],
                    &mut Buffers {
                        layers: &mut work.layers,
                        out: &mut work.out,
                        bypass: &mut work.bypass,
                    },
                    len,
                    filter,
                );
                continue;
            }
            let Some(mut work) = self.work[i].take() else {
                continue;
            };
            work.swap(channels);
            match self.shared.todo.push(work) {
                Ok(()) => sent += 1,
                // Cannot happen (the queue holds every channel): render here.
                Err(mut work) => {
                    work.run_caught();
                    self.finish(channels, work);
                }
            }
        }
        // The audio thread renders one channel itself.
        for thread in self.threads.iter().take(sent.saturating_sub(1)) {
            thread.unpark();
        }
        while let Some(mut work) = self.shared.todo.pop() {
            sent -= 1;
            // Caught like on a worker: the box goes back, the panic is raised after.
            work.run_caught();
            self.finish(channels, work);
        }
        self.wait(channels, sent);
        if let Some(panic) = self.work.iter_mut().flatten().find_map(|w| w.panic.take()) {
            // A channel failed on a worker: fail here, as it would have.
            std::panic::resume_unwind(panic);
        }
    }

    /// Waits for the `sent` channels the workers render.
    fn wait(&mut self, channels: &mut Channels<'_>, mut sent: usize) {
        let mut spins = 0u32;
        while sent > 0 {
            if let Some(work) = self.shared.done.pop() {
                sent -= 1;
                self.finish(channels, work);
            } else if spins < SPINS_BEFORE_YIELD {
                spins += 1;
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// Puts a rendered channel's parts back in their places.
    fn finish(&mut self, channels: &mut Channels<'_>, mut work: Box<ChannelWork>) {
        work.swap(channels);
        let i = work.index;
        self.work[i] = Some(work);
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
/// the app keep two of them: a worker that lands on a slow core takes about
/// three times as long and holds the whole block back. Otherwise, every
/// core but the audio thread's.
pub(crate) fn worker_count(cores: usize, performance: Option<usize>) -> usize {
    let spare = match performance {
        Some(fast) => fast.saturating_sub(2).max(1),
        None => cores.saturating_sub(1),
    };
    (DECKS - 1).min(spare)
}

/// The machine's performance cores, where it has two kinds (macOS on Apple
/// silicon: `hw.perflevel0.physicalcpu`); `None` when unknown.
fn performance_cores() -> Option<usize> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.perflevel0.physicalcpu"])
        .output()
        .ok()?;
    let cores = parse_count(&String::from_utf8_lossy(&out.stdout));
    log::info!("performance cores: {cores:?}");
    cores
}

fn parse_count(text: &str) -> Option<usize> {
    text.trim().parse().ok().filter(|&n| n > 0)
}

fn work(shared: &Shared, sample_rate: u32, period_frames: u32) {
    // Real-time priority like the audio thread's, so that other programs do
    // not hold a channel back.
    let _real_time =
        audio_thread_priority::promote_current_thread_to_real_time(period_frames, sample_rate)
            .inspect_err(|e| log::warn!("channel worker without real-time priority: {e}"));
    // This thread only renders: a panic here keeps the hook's work short.
    crate::stream_guard::mark_audio_render();
    loop {
        while let Some(mut work) = shared.todo.pop() {
            work.run_caught();
            // Cannot fail: the queue holds every channel.
            let returned = shared.done.push(work);
            debug_assert!(returned.is_ok(), "the done queue holds every channel");
        }
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use fades_sampler::{CellAudio, CellParams, Command as SampleCommand};

    use crate::{
        Command, Controller, DeckCommand, Grid, KeylockEngine, Renderer, SampleDeckCommand, Stems,
        SyncCommand, Track, channel_with_workers,
    };

    /// Channels rendering blocks of this many samples fail (`ChannelWork::run`);
    /// 0: none. Only the test that sets it renders blocks of that size.
    pub(super) static FAIL: AtomicUsize = AtomicUsize::new(0);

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

    fn engine(workers: usize) -> (Renderer, Controller) {
        let (renderer, mut controller) = channel_with_workers(RATE, workers);
        set_up(&mut controller);
        (renderer, controller)
    }

    #[test]
    fn workers_fit_the_fast_cores_and_leave_two_of_them() {
        use super::{parse_count, worker_count};
        // A large Apple chip (12 fast cores), a small one (4 fast, 6 slow).
        assert_eq!(worker_count(16, Some(12)), 3);
        assert_eq!(worker_count(10, Some(4)), 2);
        assert_eq!(worker_count(8, Some(2)), 1);
        assert_eq!(worker_count(8, Some(3)), 1);
        // One kind of core: every core but the audio thread's.
        assert_eq!(worker_count(16, None), 3);
        assert_eq!(worker_count(2, None), 1);
        assert_eq!(worker_count(1, None), 0);
        assert_eq!(parse_count("4\n"), Some(4));
        assert_eq!(parse_count(""), None);
        assert_eq!(parse_count("0"), None);
    }

    #[test]
    fn a_channel_that_fails_on_any_thread_comes_back_and_plays_on() {
        // Blocks of a size no other test renders: only these fail.
        const ODD: usize = 77;
        let (mut renderer, mut controller) = engine(1);
        let mut out = [0.0f32; 4 * ODD];
        renderer.render(&mut out, 4, Some((2, 3)));
        FAIL.store(2 * ODD, Ordering::Relaxed);
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            renderer.render(&mut out, 4, Some((2, 3)));
        }));
        FAIL.store(0, Ordering::Relaxed);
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

    #[test]
    fn channels_rendered_side_by_side_sound_the_same_as_one_by_one() {
        let (mut serial, mut serial_control) = engine(0);
        let mut parallel: Vec<_> = [1, 3].into_iter().map(engine).collect();
        let mut expected = [0.0f32; 4 * BLOCK];
        let mut got = [0.0f32; 4 * BLOCK];
        let mut heard = 0.0f32;
        for b in 0..240 {
            for control in
                std::iter::once(&mut serial_control).chain(parallel.iter_mut().map(|(_, c)| c))
            {
                for command in events(b) {
                    control.send(command).unwrap();
                }
            }
            serial.render(&mut expected, 4, Some((2, 3)));
            heard = expected.iter().fold(heard, |m, x| m.max(x.abs()));
            for (renderer, _) in &mut parallel {
                renderer.render(&mut got, 4, Some((2, 3)));
                let same = expected
                    .iter()
                    .zip(&got)
                    .all(|(a, b)| a.to_bits() == b.to_bits());
                assert!(same, "block {b} differs");
            }
        }
        assert!(heard > 0.1, "the decks are heard: {heard}");
        let state = serial_control.state();
        assert_eq!(state.decks[0].keylock_engine, KeylockEngine::Fine);
        assert!(state.sample_deck[3].is_some());
    }
}
