//! With the Diagnose switch on, the renderer still allocates nothing while
//! it plays: every callback's record goes into the ring made at the start
//! (`callback_ring`). With the device test's engine inside it
//! (`Command::Shadow`) too, and that engine's channels are in the records.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use fades_engine::{
    ChannelThreads, Command, Controller, DeckCommand, Grid, KeylockEngine, Renderer, Stems,
    SyncCommand, Track, activity, callback_ring, channel_with_workers,
};

/// Counts allocations on every thread: the workers' count too.
struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const RATE: u32 = 48_000;

/// An engine with `workers` worker threads, its first two decks playing
/// stems with the fine keylock, one synced to the other; its workers ready.
fn two_decks_playing(workers: usize) -> (Renderer, Controller) {
    let samples: Vec<f32> = (0..RATE * 4)
        .flat_map(|i| [(i as f32 * 0.02).sin() * 0.3, 0.1])
        .collect();
    let track = Track::from_stereo(RATE, samples);
    let (renderer, mut controller) = channel_with_workers(RATE, workers);
    for deck in 0..2 {
        let stems = Arc::new(Stems(std::array::from_fn(|_| track.clone())));
        for command in [
            DeckCommand::LoadStems(stems),
            DeckCommand::SetGrid(Some(Grid::new(120.0 + 3.0 * deck as f64, 0.0))),
            DeckCommand::SetKeylock(true),
            DeckCommand::Play,
        ] {
            controller.send(Command::Deck(deck, command)).unwrap();
        }
        controller
            .send(Command::Sync(SyncCommand::SetSync(deck, deck > 0)))
            .unwrap();
        if let Some(command) = controller.keylock_command(deck, KeylockEngine::Fine) {
            controller.send(command).unwrap();
        }
    }
    for _ in 0..500 {
        if renderer.channel_threads() != ChannelThreads::Starting {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    (renderer, controller)
}

#[test]
fn recording_the_callbacks_does_not_allocate() {
    let (mut renderer, mut controller) = two_decks_playing(3);
    let ring = controller.callback_ring();
    let mut out = vec![0.0f32; 2 * 256];
    for _ in 0..20 {
        renderer.render(&mut out, 2, None);
    }
    assert_eq!(ring.written(), 0, "nothing is recorded while it is off");
    callback_ring::set_enabled(true);
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    for _ in 0..200 {
        renderer.render(&mut out, 2, None);
    }
    let allocated = ALLOCATIONS.load(Ordering::Relaxed) - before;
    callback_ring::set_enabled(false);
    assert_eq!(allocated, 0, "allocations while recording");
    assert_eq!(ring.written(), 200, "one record per callback");
    let mut records = Vec::new();
    ring.read_after(0, &mut records);
    let last = records.last().unwrap();
    assert_eq!(last.frames, 256);
    assert!(last.took_ns > 0 && last.channels_ns > 0);
    assert!(last.channels_ns <= last.took_ns);
    for deck in 0..2 {
        let channel = last.channels[deck];
        assert!(channel.run_ns > 0, "deck {deck} rendered");
        assert_ne!(channel.activity & activity::PLAYING, 0);
        assert_ne!(channel.activity & activity::FINE, 0);
    }
    assert!(
        records.windows(2).all(|w| w[0].start_ns < w[1].start_ns),
        "in order on the shared clock"
    );
    if renderer.channel_threads() == ChannelThreads::Workers(3) {
        assert_ne!(last.side_by_side, 0, "two decks render side by side");
        let on_worker = last.channels[..2].iter().find(|c| c.ran_by > 0).unwrap();
        assert!(on_worker.wake_ns > 0, "a worker's wake is measured");
    }
    assert_eq!(last.nested_ns, 0, "no test engine, no nested part");
    the_test_engine_inside_is_recorded_without_allocating(&mut renderer, &mut controller);
}

/// The device test's engine rendered inside the callback: still nothing
/// allocated, and its channels are in the records beside this engine's.
fn the_test_engine_inside_is_recorded_without_allocating(
    renderer: &mut Renderer,
    controller: &mut Controller,
) {
    let (shadow, _shadow_controller) = two_decks_playing(2);
    controller
        .send(Command::Shadow(Some(Box::new(shadow))))
        .unwrap();
    let ring = controller.callback_ring();
    let mut out = vec![0.0f32; 2 * 256];
    for _ in 0..20 {
        renderer.render(&mut out, 2, None);
    }
    callback_ring::set_enabled(true);
    let (seen, before) = (ring.written(), ALLOCATIONS.load(Ordering::Relaxed));
    for _ in 0..200 {
        renderer.render(&mut out, 2, None);
    }
    let allocated = ALLOCATIONS.load(Ordering::Relaxed) - before;
    callback_ring::set_enabled(false);
    assert_eq!(allocated, 0, "allocations while recording the test engine");
    let mut records = Vec::new();
    assert_eq!(ring.read_after(seen, &mut records), seen + 200);
    let last = records.last().unwrap();
    assert!(last.nested_channels_ns > 0, "its channels were timed");
    assert!(last.nested_channels_ns <= last.nested_ns);
    assert!(last.channels_ns + last.nested_ns <= last.took_ns);
    for deck in 0..2 {
        let channel = last.nested[deck];
        assert!(channel.run_ns > 0, "test deck {deck} rendered");
        assert_ne!(channel.activity & activity::PLAYING, 0);
        assert_ne!(channel.activity & activity::FINE, 0);
    }
    assert_eq!(last.nested[2].activity, 0, "an empty test deck");
    assert!(last.channels[0].run_ns > 0, "its own decks are still there");
}
