//! The renderer allocates and frees nothing while it plays, on the audio
//! thread or on the workers that render the channels beside it; neither when
//! a sample that is not a number makes a channel start over.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use fades_engine::{
    CellAudio, CellParams, ChannelThreads, Command, DeckCommand, Grid, KeylockEngine, OneThread,
    SampleCommand, SampleDeck, SampleDeckCommand, StemCommand, StemMaster, StemMasterSettings,
    Stems, SyncCommand, Track, channel_with_workers,
};

/// Counts allocations and frees on every thread: the workers' count too.
struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static FREES: AtomicUsize = AtomicUsize::new(0);

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        FREES.fetch_add(1, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// One test: the counts are the whole process's.
#[test]
fn channels_rendered_side_by_side_do_not_allocate() {
    plays_without_allocating(false);
    plays_without_allocating(true);
}

/// A sample deck playing `track`.
fn sample_deck(rate: u32, track: &Track) -> Box<SampleDeck> {
    let mut sample = SampleDeck::new(rate);
    for command in [
        SampleCommand::LoadCell {
            slot: 0,
            cell: 0,
            audio: CellAudio {
                track: Arc::new(track.clone()),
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
    Box::new(sample)
}

/// With `bad` samples that are not numbers in the material, mastered stems
/// on the first deck and a sample deck on the last.
fn plays_without_allocating(bad: bool) {
    let rate = 48_000u32;
    let mut samples: Vec<f32> = (0..rate * 4)
        .flat_map(|i| [(i as f32 * 0.02).sin() * 0.3, 0.1])
        .collect();
    if bad {
        // From the 40th block on, every 30 blocks of 256 frames.
        for i in (2 * 40 * 256..samples.len()).step_by(2 * 30 * 256) {
            samples[i] = f32::NAN;
        }
    }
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
    if bad {
        let mut settings = StemMasterSettings::default();
        settings.compressor.enabled = true;
        let master = Box::new(StemMaster::new(&settings, f64::from(rate)));
        for command in [
            Command::Stem(0, StemCommand::Mastering(Some(master))),
            Command::SampleDeck(3, SampleDeckCommand::Install(sample_deck(rate, &track))),
        ] {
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
    let counts = || [&ALLOCATIONS, &FREES].map(|c| c.load(Ordering::Relaxed));
    let caught = fades_dsp::finite::caught();
    let before = counts();
    for _ in 0..200 {
        renderer.render(&mut out, 2, None);
    }
    assert_eq!(counts(), before, "allocations and frees while playing");
    assert_eq!(
        fades_dsp::finite::caught() != caught,
        bad,
        "bad samples met"
    );
    assert!(out.iter().any(|x| x.abs() > 0.01), "the decks are heard");
}
