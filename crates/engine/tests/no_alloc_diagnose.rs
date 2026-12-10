//! With the Diagnose switch on, the renderer still allocates nothing while
//! it plays: every callback's record goes into the ring made at the start
//! (`callback_ring`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use fades_engine::{
    ChannelThreads, Command, DeckCommand, Grid, KeylockEngine, Stems, SyncCommand, Track, activity,
    callback_ring, channel_with_workers,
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

#[test]
fn recording_the_callbacks_does_not_allocate() {
    let rate = 48_000u32;
    let samples: Vec<f32> = (0..rate * 4)
        .flat_map(|i| [(i as f32 * 0.02).sin() * 0.3, 0.1])
        .collect();
    let track = Track::from_stereo(rate, samples);
    let (mut renderer, mut controller) = channel_with_workers(rate, 3);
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
}
