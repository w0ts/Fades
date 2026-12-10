use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use fades_deck::{
    Command, CueKind, Deck, FineKeylock, Grid, HOTCUES, HotcuePoint, Keylock, KeylockEngine,
    KeylockRange, LoopEdge, Stems, Track,
};
use fades_formats::tempo::{Anchor, TempoMap};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    static FREES: Cell<usize> = const { Cell::new(0) };
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        FREES.with(|c| c.set(c.get() + 1));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

fn frees() -> usize {
    FREES.with(Cell::get)
}

/// A command, then maybe a switch of keylock engine (Fine engines built
/// beforehand).
type Step = (Command, Option<KeylockEngine>);

/// Applies `step` to `deck`, taking Fine engines from `fine` and keeping
/// those the deck hands back in `retired` (freed after the measure).
fn apply(
    deck: &mut Deck,
    (command, engine): Step,
    fine: &mut Vec<FineKeylock>,
    retired: &mut Vec<FineKeylock>,
) {
    deck.handle(command);
    match engine {
        None => {}
        Some(KeylockEngine::Light) => deck.set_keylock_engine(Keylock::Light),
        Some(KeylockEngine::Fine) => {
            let engines = fine.pop().expect("Fine engines built beforehand");
            deck.set_keylock_engine(Keylock::Fine(engines));
        }
    }
    retired.extend(deck.take_retired_keylock());
}

#[test]
fn rendering_and_commands_do_not_allocate() {
    let rate = 44_100;
    let samples: Vec<f32> = (0..rate * 20)
        .flat_map(|i| [(i as f32 * 0.01).sin(), 0.5])
        .collect();
    let stem = || Track::from_stereo(rate as u32, samples.clone());
    let track = Arc::new(stem());
    let stems = Arc::new(Stems([stem(), stem(), stem(), stem()]));
    let mut deck = Deck::new(rate as u32);
    let mut stem_deck = Deck::with_stems(rate as u32);
    let mut out = vec![0.0f32; 2 * 512];
    let mut layers = [[0.0f32; 2 * 512]; 4];
    deck.handle(Command::Load(Arc::clone(&track)));
    stem_deck.handle(Command::LoadStems(Arc::clone(&stems)));

    let commands = [
        Command::SetGrid(Some(Grid::new(128.0, 0.05))),
        Command::SetSnap(true),
        Command::SetQuantize(true),
        Command::Play,
        Command::SetTempo(1.08),
        Command::Hotcue(0),
        Command::AutoLoop { beats: 4.0 },
        Command::LoopScale(0.5),
        Command::BeatJump {
            beats: 8.0,
            stay_in_loop: false,
        },
        Command::MoveLoop {
            edge: LoopEdge::Out,
            beats: None,
            steps: -1,
        },
        Command::SetKeylock(true),
        Command::SetKeylockRange(KeylockRange::Normal),
        Command::SetKeyAdjust(-2.0),
        Command::SetTempo(0.95),
        Command::SetKeyAdjust(1.0),
        Command::Nudge(0.01),
        Command::Hotcue(0),
        Command::LoopToggle,
        Command::SetHotcues([None; HOTCUES], 1),
        Command::JumpToCue(HotcuePoint {
            start_s: 3.0,
            kind: CueKind::Loop,
            loop_s: Some(1.0),
        }),
        Command::Seek { seconds: 10.0 },
        Command::CueDown,
        Command::CueUp,
        Command::CupDown,
        Command::CupUp,
        Command::SetKeylock(false),
        Command::Pause,
    ];
    // Fine after the key change; a jump, a seek, cue moves and stops on
    // Fine (stems start over several blocks); Light again before keylock
    // goes off.
    let steps: Vec<Step> = commands
        .into_iter()
        .enumerate()
        .map(|(i, command)| match i {
            12 => (command, Some(KeylockEngine::Fine)),
            24 => (command, Some(KeylockEngine::Light)),
            _ => (command, None),
        })
        .collect();
    let mut fine: Vec<FineKeylock> = (0..2).map(|_| deck.fine_keylock()).collect();
    let mut stem_fine: Vec<FineKeylock> = (0..2).map(|_| stem_deck.fine_keylock()).collect();
    let mut retired = Vec::with_capacity(16);
    for step in steps.clone() {
        apply(&mut deck, step.clone(), &mut fine, &mut retired);
        deck.process(&mut out);
        apply(&mut stem_deck, step, &mut stem_fine, &mut retired);
        let [a, b, c, d] = &mut layers;
        stem_deck.process_layers(&mut [a, b, c, d]);
    }
    assert_eq!(retired.len(), 2, "Light hands the Fine engines back");

    let before = allocations();
    for step in steps {
        apply(&mut deck, step.clone(), &mut fine, &mut retired);
        apply(&mut stem_deck, step, &mut stem_fine, &mut retired);
        for _ in 0..20 {
            deck.process(&mut out);
            let [a, b, c, d] = &mut layers;
            stem_deck.process_layers(&mut [a, b, c, d]);
            stem_deck.process(&mut out);
            retired.extend(deck.take_retired_keylock());
            retired.extend(stem_deck.take_retired_keylock());
        }
        let _ = deck.state();
    }
    assert_eq!(
        allocations() - before,
        0,
        "the deck allocated on the audio path"
    );
    assert_eq!(retired.len(), 4, "Light hands the Fine engines back");
}

#[test]
fn fine_stems_load_and_jump_without_allocating_at_any_block_size() {
    let rate = 48_000;
    let samples: Vec<f32> = (0..rate * 20)
        .flat_map(|i| [(i as f32 * 0.013).sin(), 0.4])
        .collect();
    let stem = || Track::from_stereo(rate as u32, samples.clone());
    let stems = [
        Arc::new(Stems([stem(), stem(), stem(), stem()])),
        Arc::new(Stems([stem(), stem(), stem(), stem()])),
    ];
    for frames in [128, 192, 256, 512] {
        let mut deck = Deck::with_stems(rate as u32);
        let mut layers = [[0.0f32; 2 * 512]; 4];
        deck.handle(Command::LoadStems(Arc::clone(&stems[0])));
        deck.set_keylock_engine(Keylock::Fine(deck.fine_keylock()));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::SetTempo(1.04));
        deck.handle(Command::Play);
        // Loads and jumps while the stems are still starting, a jump while
        // stopped, and play again.
        let commands = [
            Command::Seek { seconds: 5.0 },
            Command::Seek { seconds: 2.0 },
            Command::LoadStems(Arc::clone(&stems[1])),
            Command::SetTempo(0.97),
            Command::Play,
            Command::Pause,
            Command::Seek { seconds: 8.0 },
            Command::Play,
            Command::LoadStems(Arc::clone(&stems[0])),
            Command::Play,
        ];
        let mut render = |deck: &mut Deck| {
            let mut outs = layers.each_mut().map(|layer| &mut layer[..2 * frames]);
            deck.process_layers(&mut outs);
        };
        // A first round grows what grows once.
        for command in commands.clone() {
            deck.handle(command);
            for _ in 0..60 {
                render(&mut deck);
            }
        }
        let before = allocations();
        for (i, command) in commands.into_iter().enumerate() {
            deck.handle(command);
            for _ in 0..(5 + 7 * i % 60) {
                render(&mut deck);
            }
        }
        assert_eq!(
            allocations() - before,
            0,
            "{frames} frames: the deck allocated"
        );
        assert!(deck.take_retired_keylock().is_none());
    }
}

#[test]
fn jog_touches_and_let_goes_on_fine_stems_do_not_allocate() {
    let rate = 44_100;
    let samples: Vec<f32> = (0..rate * 20)
        .flat_map(|i| [(i as f32 * 0.013).sin(), 0.4])
        .collect();
    let stem = || Track::from_stereo(rate as u32, samples.clone());
    let mut deck = Deck::with_stems(rate as u32);
    let mut layers = [[0.0f32; 2 * 256]; 4];
    deck.handle(Command::LoadStems(Arc::new(Stems([
        stem(),
        stem(),
        stem(),
        stem(),
    ]))));
    deck.set_keylock_engine(Keylock::Fine(deck.fine_keylock()));
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::SetTempo(1.04));
    deck.handle(Command::Play);
    // A touch, a let-go, both in one callback, and a let-go touched again.
    let callbacks: [&[Command]; 6] = [
        &[Command::ScratchStart, Command::ScratchMove(0.05)],
        &[Command::ScratchEnd],
        &[Command::ScratchStart, Command::ScratchEnd],
        &[Command::ScratchStart, Command::ScratchMove(-0.05)],
        &[Command::ScratchEnd, Command::ScratchStart],
        &[Command::ScratchEnd],
    ];
    let mut render = |deck: &mut Deck| {
        let [a, b, c, d] = &mut layers;
        deck.process_layers(&mut [a, b, c, d]);
    };
    for _ in 0..40 {
        render(&mut deck);
    }
    let before = allocations();
    for commands in callbacks {
        for command in commands {
            deck.handle(command.clone());
        }
        for _ in 0..20 {
            render(&mut deck);
        }
    }
    assert_eq!(allocations() - before, 0, "the deck allocated");
}

/// A tempo that rises a little at every beat: a pin a beat.
fn ramp_map(from_bpm: f64, beats: i64) -> TempoMap {
    let mut t = 0.03;
    let anchors = (0..=beats)
        .map(|beat| {
            let pin = Anchor { time_s: t, beat };
            t += 60.0 / (from_bpm + 0.25 * beat as f64);
            pin
        })
        .collect();
    TempoMap::new(anchors, from_bpm).unwrap()
}

fn grid_commands(grid: Grid) -> [Command; 12] {
    [
        Command::SetGrid(Some(grid)),
        Command::SetSnap(true),
        Command::SetQuantize(true),
        Command::Play,
        Command::AutoLoop { beats: 4.0 },
        Command::MoveLoop {
            edge: LoopEdge::Both,
            beats: Some(1.0),
            steps: 3,
        },
        Command::LoopToggle,
        Command::BeatJump {
            beats: 8.0,
            stay_in_loop: false,
        },
        Command::Hotcue(1),
        Command::Seek { seconds: 12.5 },
        Command::Hotcue(1),
        Command::BeatJump {
            beats: -16.0,
            stay_in_loop: false,
        },
    ]
}

#[test]
fn a_variable_grid_plays_and_changes_without_allocating_or_freeing() {
    let rate = 44_100;
    let samples: Vec<f32> = (0..rate * 30)
        .flat_map(|i| [(i as f32 * 0.01).sin(), 0.5])
        .collect();
    let track = Arc::new(Track::from_stereo(rate as u32, samples));
    let mut deck = Deck::new(rate as u32);
    let mut out = vec![0.0f32; 2 * 256];
    deck.handle(Command::Load(Arc::clone(&track)));
    let grids = [
        Grid::shared(ramp_map(120.0, 64)),
        Grid::shared(ramp_map(97.0, 48)),
        Grid::new(128.0, 0.05),
        Grid::shared(ramp_map(140.0, 80)),
    ];
    let mut steps: Vec<Command> = grids.into_iter().flat_map(grid_commands).collect();
    let mut retired = Vec::with_capacity(16);
    let (before, freed) = (allocations(), frees());
    for command in steps.drain(..) {
        deck.handle(command);
        retired.extend(deck.take_retired_grid());
        for _ in 0..40 {
            deck.process(&mut out);
            let _ = (deck.state(), deck.beat_position(), deck.local_bpm());
        }
    }
    deck.handle(Command::Unload);
    retired.extend(deck.take_retired_grid());
    assert_eq!(allocations() - before, 0, "the deck allocated");
    assert_eq!(frees() - freed, 0, "the deck freed memory");
    // Each map comes back once: two swapped out, the last by the unload
    // (the grid held by value frees nothing).
    assert_eq!(retired.len(), 3, "the maps come back to be freed");
    assert!(retired.iter().all(|g| g.map().is_some()));
}

#[test]
fn parking_and_bringing_back_stems_does_not_allocate() {
    let rate = 48_000;
    let samples: Vec<f32> = (0..rate * 12)
        .flat_map(|i| [(i as f32 * 0.013).sin(), 0.4])
        .collect();
    let stem = || Track::from_stereo(rate as u32, samples.clone());
    for engine in [KeylockEngine::Light, KeylockEngine::Fine] {
        let mut deck = Deck::with_stems(rate as u32);
        deck.handle(Command::LoadStems(Arc::new(Stems([
            stem(),
            stem(),
            stem(),
            stem(),
        ]))));
        if engine == KeylockEngine::Fine {
            deck.set_keylock_engine(Keylock::Fine(deck.fine_keylock()));
        }
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::SetTempo(1.03));
        deck.handle(Command::Play);
        let mut layers = [[0.0f32; 2 * 256]; 4];
        let mut round = |deck: &mut Deck| {
            for b in 0..60 {
                let silent = [b % 20 < 10, b % 30 < 7, false, b > 40];
                deck.set_silent_stems(silent);
                let [a, b, c, d] = &mut layers;
                deck.process_layers(&mut [a, b, c, d]);
            }
        };
        // A first round grows what grows once.
        round(&mut deck);
        let before = allocations();
        round(&mut deck);
        deck.handle(Command::Seek { seconds: 4.0 });
        round(&mut deck);
        assert_eq!(allocations() - before, 0, "{engine:?} allocated");
    }
}

/// A deck playing stems from a raw file, its reader filling the pool on
/// its own thread: rendering, jumps (some to places not read yet, which
/// wait or hold) and loops allocate nothing on the audio path.
#[test]
fn streamed_stems_play_and_jump_without_allocating() {
    use fades_deck::streamed::{Form, Layout, RawFile, SLOTS, Streamed, watch};
    let rate = 48_000_usize;
    let frames = rate * 40;
    let layout = Layout {
        rate: rate as u32,
        frames,
        layers: 4,
        form: Form::F32,
    };
    let path = std::env::temp_dir().join(format!("fades-no-alloc-{}.raw", std::process::id()));
    let raw = RawFile::create(path, layout).expect("a temporary file");
    let samples: Vec<f32> = (0..2 * fades_deck::streamed::BLOCK)
        .map(|i| (i as f32 * 0.013).sin())
        .collect();
    for b in 0..layout.blocks() {
        let n = layout.block_frames(b).len();
        let part = &samples[..2 * n];
        raw.write_block(b, &[part, part, part, part]).unwrap();
    }
    let pool = Arc::new(Streamed::new(Arc::new(raw), 0..4, SLOTS));
    watch(&pool);
    let mut deck = Deck::with_stems(rate as u32);
    deck.handle(Command::LoadStreamed(Arc::clone(&pool)));
    deck.handle(Command::SetGrid(Some(Grid::new(124.0, 0.1))));
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::Play);
    let mut layers = [[0.0f32; 2 * 256]; 4];
    let mut round = |deck: &mut Deck| {
        for _ in 0..40 {
            let [a, b, c, d] = &mut layers;
            deck.process_layers(&mut [a, b, c, d]);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    round(&mut deck);
    let before = allocations();
    for command in [
        Command::Seek { seconds: 30.0 },
        Command::AutoLoop { beats: 4.0 },
        Command::LoopToggle,
        Command::BeatJump {
            beats: -32.0,
            stay_in_loop: false,
        },
        Command::Reverse(true),
        Command::Reverse(false),
        Command::Seek { seconds: 2.0 },
        Command::Pause,
    ] {
        deck.handle(command);
        round(&mut deck);
    }
    assert_eq!(allocations() - before, 0, "a streamed deck allocated");
}
