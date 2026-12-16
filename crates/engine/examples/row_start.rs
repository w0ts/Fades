//! The first callbacks of a device test row (`crates/app/src/device_test`):
//! the test builds an engine, queues its effects, four decks' loads and
//! set-up and their play, and hands it to the running stream
//! (`Command::Shadow`). Prints each stream callback, the test engine's part
//! and its part outside its decks' render, and the allocations and frees
//! made during the callback on any thread.
//!
//! `cargo run --release -p fades-engine --example row_start -- [light]
//! [stems] [warmup] [reload] [steps] [reps=N]`:
//! - `light`: Light keylock (else Fine); `stems`: stem files (else tracks);
//! - `warmup`: the engine's first block is rendered before the hand-over
//!   (`Renderer::warm_up`, as the test does);
//! - `reload`: then deck 3 is paused, loaded again and played, as a person
//!   loads a track while others play;
//! - `steps`: no hand-over; each queued command is applied on its own
//!   (`drain_idle`) and timed.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fades_engine::callback_ring::{self, CallbackRecord, CallbackRing};
use fades_engine::{
    Band, Command, Controller, DeckCommand, EffectKind, FxCommand, Grid, HOTCUES, KeylockEngine,
    MixerCommand, Renderer, Stems, SyncCommand, Track, channel_for_device, create_effect,
};

/// Counts allocations and frees on every thread while `COUNTING` is on.
struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static FREES: AtomicUsize = AtomicUsize::new(0);

#[allow(unsafe_code)] // A global allocator is unsafe to implement.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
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
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const RATE: u32 = 48_000;
const PERIOD: u32 = 256;
const DECKS: usize = 4;
const SECONDS: u32 = 30;
const CALLBACKS: usize = 6;

/// What happens after the hand-over, or instead of it.
#[derive(PartialEq, Eq)]
enum Then {
    Nothing,
    Reload,
    Steps,
}

struct Options {
    keylock: KeylockEngine,
    stems: bool,
    warm_up: bool,
    then: Then,
    reps: usize,
}

struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

fn music_like(seed: u64) -> Track {
    let mut noise = Noise(seed | 1);
    let frames = RATE as usize * SECONDS as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(RATE);
        let a = (t * std::f64::consts::TAU * (110.0 + seed as f64)).sin();
        let n = f64::from(noise.next());
        samples.push((0.3 * a + 0.05 * n) as f32);
        samples.push((0.3 * a - 0.05 * n) as f32);
    }
    Track::from_stereo(RATE, samples)
}

fn load_command(stems: bool, seed: u64) -> DeckCommand {
    if stems {
        DeckCommand::LoadStems(Arc::new(Stems(std::array::from_fn(|k| {
            music_like(seed + 7 * k as u64)
        }))))
    } else {
        DeckCommand::Load(Arc::new(music_like(seed)))
    }
}

/// The test's commands for its engine, in its order: the effects on every
/// channel, each deck's load and set-up, then play.
fn row_commands(c: &mut Controller, o: &Options) -> Vec<Command> {
    let mut commands = Vec::new();
    let units = [
        [EffectKind::Delay, EffectKind::Reverb, EffectKind::Flanger],
        [EffectKind::Phaser, EffectKind::Gater, EffectKind::LoFi],
    ];
    for (unit, kinds) in units.into_iter().enumerate() {
        for (slot, kind) in kinds.into_iter().enumerate() {
            let effects = std::array::from_fn(|_| create_effect(kind, RATE));
            commands.extend([
                FxCommand::SetEffect {
                    unit,
                    slot,
                    effects,
                },
                FxCommand::SetAmount(unit, slot, 0.6),
                FxCommand::SetSlotOn(unit, slot, true),
            ]);
        }
        commands.push(FxCommand::SetOn(unit, true));
        commands.extend((0..DECKS).map(|channel| FxCommand::Assign {
            channel,
            unit,
            on: true,
        }));
    }
    let mut commands: Vec<Command> = commands.into_iter().map(Command::Fx).collect();
    for deck in 0..DECKS {
        let grid = Grid::new(124.0 + deck as f64, 0.0);
        commands.extend([
            Command::Deck(deck, load_command(o.stems, 1 + 31 * deck as u64)),
            Command::Deck(deck, DeckCommand::SetGrid(Some(grid))),
            Command::Deck(deck, DeckCommand::SetKeylock(true)),
            Command::Sync(SyncCommand::SetSync(deck, deck > 0)),
            Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)),
            Command::Mixer(MixerCommand::Filter(deck, -0.4)),
        ]);
        commands.extend(c.keylock_command(deck, o.keylock));
    }
    commands.extend((0..DECKS).map(|deck| Command::Deck(deck, DeckCommand::Play)));
    commands
}

/// `f` timed, with the allocations and frees made meanwhile.
fn counted(f: impl FnOnce()) -> (Duration, usize, usize) {
    ALLOCS.store(0, Ordering::SeqCst);
    FREES.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    let t = Instant::now();
    f();
    let took = t.elapsed();
    COUNTING.store(false, Ordering::SeqCst);
    (
        took,
        ALLOCS.load(Ordering::SeqCst),
        FREES.load(Ordering::SeqCst),
    )
}

/// One stream callback, printed, then the rest of its period.
fn call(main: &mut Renderer, ring: &CallbackRing, seen: &mut u64, label: &str) {
    let mut out = [0.0f32; PERIOD as usize * 2];
    let (took, allocs, frees) = counted(|| main.render(&mut out, 2, None));
    let mut records: Vec<CallbackRecord> = Vec::with_capacity(8);
    *seen = ring.read_after(*seen, &mut records);
    let (nested, channels) = records.last().map_or((0, 0), |r| {
        (r.nested_ns / 1000, r.nested_channels_ns / 1000)
    });
    println!(
        "  {label}: {:6} us, test engine {nested:6} us, outside its decks {:6} us; \
         {allocs} allocs, {frees} frees",
        took.as_micros(),
        nested.saturating_sub(channels),
    );
    std::thread::sleep(Duration::from_secs_f64(f64::from(PERIOD) / f64::from(RATE)));
}

/// Each command applied on its own, timed (those over 30 us printed).
fn steps(test: &mut Renderer, c: &mut Controller, commands: Vec<Command>) {
    for command in commands {
        let label: String = format!("{command:?}").chars().take(60).collect();
        c.send(command).expect("room in the queue");
        let (took, allocs, frees) = counted(|| {
            test.drain_idle();
        });
        if took > Duration::from_micros(30) {
            println!("  {:6} us {allocs}/{frees}  {label}", took.as_micros());
        }
    }
    c.collect_garbage();
}

/// Deck 3 paused, loaded again with its grid and cue, then played.
fn reload(main: &mut Renderer, ring: &CallbackRing, test_c: &mut Controller, o: &Options) {
    test_c
        .send(Command::Deck(3, DeckCommand::Pause))
        .expect("room in the queue");
    let mut out = [0.0f32; PERIOD as usize * 2];
    for _ in 0..40 {
        main.render(&mut out, 2, None);
    }
    let mut seen = ring.written();
    for command in [
        Command::Deck(3, load_command(o.stems, 90)),
        Command::Deck(3, DeckCommand::SetGrid(Some(Grid::new(126.0, 0.0)))),
        Command::Deck(
            3,
            DeckCommand::RestoreCues {
                cue_s: Some(12.0),
                hotcues: [None; HOTCUES],
            },
        ),
    ] {
        test_c.send(command).expect("room in the queue");
    }
    for n in 0..3 {
        call(main, ring, &mut seen, &format!("load {n}"));
    }
    test_c
        .send(Command::Deck(3, DeckCommand::Play))
        .expect("room in the queue");
    for n in 0..3 {
        call(main, ring, &mut seen, &format!("play {n}"));
    }
    test_c.collect_garbage();
}

fn row(o: &Options) {
    let (mut main, mut main_c) = channel_for_device(RATE, PERIOD);
    let ring = main_c.callback_ring();
    let mut out = [0.0f32; PERIOD as usize * 2];
    // The stream runs before the test starts.
    for _ in 0..50 {
        main.render(&mut out, 2, None);
    }
    let (mut test, mut test_c) = channel_for_device(RATE, PERIOD);
    let commands = row_commands(&mut test_c, o);
    if o.then == Then::Steps {
        steps(&mut test, &mut test_c, commands);
        return;
    }
    for command in commands {
        test_c.send(command).expect("room in the queue");
    }
    // The test engine's workers start during the row's set-up.
    std::thread::sleep(Duration::from_millis(50));
    if o.warm_up {
        let t = Instant::now();
        test.warm_up(PERIOD as usize);
        println!("  warm_up: {} us", t.elapsed().as_micros());
    }
    main_c
        .send(Command::Shadow(Some(Box::new(test))))
        .expect("room in the queue");
    let mut seen = ring.written();
    for n in 0..CALLBACKS {
        call(&mut main, &ring, &mut seen, &format!("callback {n}"));
    }
    if o.then == Then::Reload {
        reload(&mut main, &ring, &mut test_c, o);
    }
    main_c
        .send(Command::Shadow(None))
        .expect("room in the queue");
    main.render(&mut out, 2, None);
    main_c.collect_garbage();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let o = Options {
        keylock: if has("light") {
            KeylockEngine::Light
        } else {
            KeylockEngine::Fine
        },
        stems: has("stems"),
        warm_up: has("warmup"),
        then: if has("steps") {
            Then::Steps
        } else if has("reload") {
            Then::Reload
        } else {
            Then::Nothing
        },
        reps: args
            .iter()
            .find_map(|a| a.strip_prefix("reps=")?.parse().ok())
            .unwrap_or(3),
    };
    callback_ring::set_enabled(true);
    for rep in 0..o.reps {
        println!("row {rep}:");
        row(&o);
    }
}
