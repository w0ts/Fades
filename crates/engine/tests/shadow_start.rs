//! The device test's start: an engine with decks loaded, set up and played,
//! all in its queue at once, handed to a running stream (`Command::Shadow`).
//! The stream's callbacks from the first one, which renders the new engine
//! for the first time (or, warmed up, its second block), allocate nothing
//! and free nothing, on the audio thread or on the workers.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use fades_engine::{
    Band, ChannelThreads, Command, Controller, DeckCommand, EffectKind, FxCommand, Grid,
    KeylockEngine, MixerCommand, Renderer, Stems, SyncCommand, Track, channel_with_workers,
    create_effect,
};

/// Counts allocations and frees on every thread while `COUNTING` is on.
struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static FREES: AtomicUsize = AtomicUsize::new(0);

#[allow(unsafe_code)] // A global allocator is unsafe to implement.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if COUNTING.load(Ordering::Relaxed) {
            FREES.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const RATE: u32 = 48_000;
const FRAMES: usize = 256;
const DECKS: usize = 4;

fn track(seed: usize) -> Track {
    let samples = (0..RATE as usize * 4)
        .flat_map(|i| {
            let x = (i as f32 * 0.01 * (1 + seed) as f32).sin() * 0.3;
            [x, 0.1]
        })
        .collect();
    Track::from_stereo(RATE, samples)
}

fn send(controller: &mut Controller, command: Command) {
    controller.send(command).expect("room in the queue");
}

/// The test's effects on every channel, then its decks: plain tracks and
/// stems, Fine and Light keylock, grids, sync, EQ and filter, all playing.
fn queue_the_start(controller: &mut Controller) {
    for (slot, kind) in [EffectKind::Delay, EffectKind::Reverb, EffectKind::Flanger]
        .into_iter()
        .enumerate()
    {
        let effects = std::array::from_fn(|_| create_effect(kind, RATE));
        send(
            controller,
            Command::Fx(FxCommand::SetEffect {
                unit: 0,
                slot,
                effects,
            }),
        );
        send(controller, Command::Fx(FxCommand::SetSlotOn(0, slot, true)));
    }
    send(controller, Command::Fx(FxCommand::SetOn(0, true)));
    for deck in 0..DECKS {
        let load = if deck % 2 == 0 {
            DeckCommand::LoadStems(Arc::new(Stems(std::array::from_fn(|k| track(deck + k)))))
        } else {
            DeckCommand::Load(Arc::new(track(deck)))
        };
        let grid = Grid::new(124.0 + deck as f64, 0.0);
        for command in [
            Command::Fx(FxCommand::Assign {
                channel: deck,
                unit: 0,
                on: true,
            }),
            Command::Deck(deck, load),
            Command::Deck(deck, DeckCommand::SetGrid(Some(grid))),
            Command::Deck(deck, DeckCommand::SetKeylock(true)),
            Command::Sync(SyncCommand::SetSync(deck, deck > 0)),
            Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)),
            Command::Mixer(MixerCommand::Filter(deck, -0.4)),
        ] {
            send(controller, command);
        }
        let engine = if deck < 2 {
            KeylockEngine::Fine
        } else {
            KeylockEngine::Light
        };
        if let Some(command) = controller.keylock_command(deck, engine) {
            send(controller, command);
        }
        send(controller, Command::Deck(deck, DeckCommand::Play));
    }
}

/// The workers render only once they are ready: waits for them.
fn workers_ready(renderer: &Renderer) {
    for _ in 0..500 {
        if renderer.channel_threads() != ChannelThreads::Starting {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The allocations and frees of the stream's callbacks from the one that
/// takes the test's engine in, to the one that gives it back.
fn start_counts(warm: bool) -> (usize, usize) {
    let (mut stream, mut stream_controller) = channel_with_workers(RATE, 1);
    let (mut test, mut test_controller) = channel_with_workers(RATE, 1);
    queue_the_start(&mut test_controller);
    workers_ready(&stream);
    workers_ready(&test);
    let mut out = vec![0.0f32; 2 * FRAMES];
    stream.render(&mut out, 2, None);
    if warm {
        test.warm_up(FRAMES);
    }
    send(
        &mut stream_controller,
        Command::Shadow(Some(Box::new(test))),
    );
    let counted = counts(|| {
        for _ in 0..40 {
            stream.render(&mut out, 2, None);
        }
        send(&mut stream_controller, Command::Shadow(None));
        stream.render(&mut out, 2, None);
    });
    let state = test_controller.state();
    assert!(
        state.decks[..DECKS].iter().all(|d| d.playing),
        "the test's decks played in the stream"
    );
    counted
}

/// The counts of `f`, on every thread.
fn counts(f: impl FnOnce()) -> (usize, usize) {
    ALLOCATIONS.store(0, Ordering::SeqCst);
    FREES.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    f();
    COUNTING.store(false, Ordering::SeqCst);
    (
        ALLOCATIONS.load(Ordering::SeqCst),
        FREES.load(Ordering::SeqCst),
    )
}

/// Runs without the test harness (`harness = false` in `Cargo.toml`): the
/// harness's own thread allocates right after it starts a test (its list of
/// running tests, the channel it waits on), and the counts, taken on every
/// thread, would take those in. Here the process's threads are this one and
/// the engines' workers, all of them what the test measures.
fn main() {
    a_test_engine_handed_to_the_stream_allocates_and_frees_nothing_there();
    println!("shadow_start: ok");
}

fn a_test_engine_handed_to_the_stream_allocates_and_frees_nothing_there() {
    assert_eq!(counts(|| drop(std::hint::black_box(vec![1u8]))), (1, 1));
    for warm in [false, true] {
        let (allocated, freed) = start_counts(warm);
        assert_eq!(allocated, 0, "allocations, warmed up: {warm}");
        assert_eq!(freed, 0, "frees, warmed up: {warm}");
    }
}
