//! The renderer allocates nothing while it plays, on the audio thread or on
//! the workers that render the channels beside it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use fades_engine::{
    ChannelThreads, Command, DeckCommand, Grid, KeylockEngine, OneThread, Stems, SyncCommand,
    Track, channel_with_workers,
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
fn channels_rendered_side_by_side_do_not_allocate() {
    let rate = 48_000u32;
    let samples: Vec<f32> = (0..rate * 4)
        .flat_map(|i| [(i as f32 * 0.02).sin() * 0.3, 0.1])
        .collect();
    let track = Track::from_stereo(rate, samples);
    let (mut renderer, mut controller) = channel_with_workers(rate, 3);
    for deck in 0..4 {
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
        let engine = if deck % 2 == 0 {
            KeylockEngine::Fine
        } else {
            KeylockEngine::Light
        };
        if let Some(command) = controller.keylock_command(deck, engine) {
            controller.send(command).unwrap();
        }
    }
    // The workers render only once they are ready: wait for them.
    for _ in 0..500 {
        if renderer.channel_threads() != ChannelThreads::Starting {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // macOS always gives the workers real-time priority; elsewhere it
    // depends on the machine (Windows gives it, Linux often does not), and
    // the fallback to one thread is what plays then.
    match renderer.channel_threads() {
        ChannelThreads::Workers(3) => {}
        ChannelThreads::One(OneThread::NoRealTime) if !cfg!(target_os = "macos") => {}
        other => panic!("workers at real-time priority: {other:?}"),
    }
    let mut out = vec![0.0f32; 2 * 256];
    // Takes the commands in and starts every layer.
    for _ in 0..20 {
        renderer.render(&mut out, 2, None);
    }
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    for _ in 0..200 {
        renderer.render(&mut out, 2, None);
    }
    let allocated = ALLOCATIONS.load(Ordering::Relaxed) - before;
    assert_eq!(allocated, 0, "allocations while playing");
    assert!(out.iter().any(|x| x.abs() > 0.01), "the decks are heard");
}
