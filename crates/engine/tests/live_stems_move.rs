//! Live stems held in memory that move to a raw file while the deck plays
//! them (memory ran short): the deck switches to the file between two
//! callbacks and plays on with the same bits, without an allocation on the
//! audio thread, and the stems in memory go back through the garbage.

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::sync::Arc;

use fades_engine::streamed::{Form, Layout, RawFile, SLOTS, Want};
use fades_engine::{
    Command, DeckCommand, GrowingStems, MixerCommand, STEM_BLOCK, STEMS, StemBlock, StemCommand,
    StemControls, Streamed, Track, channel_with_workers,
};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

#[allow(unsafe_code, reason = "a counting allocator wraps the system's")]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: AllocLayout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: AllocLayout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: AllocLayout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

const RATE: u32 = 44_100;
const PERIOD: usize = 256;

/// Stereo test material: `frames` frames of two tones, `seed` apart.
fn tones(frames: usize, seed: f32) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            [
                0.4 * (t * (110.0 + 40.0 * seed)).sin(),
                0.3 * (t * (170.0 + 25.0 * seed) + seed).sin(),
            ]
        })
        .collect()
}

/// Stem block `b` of `growing`: a different signal for each stem.
fn block(growing: &GrowingStems, b: usize) -> Arc<StemBlock> {
    let span = growing.block_frames(b);
    Arc::new(StemBlock::new(std::array::from_fn(|s| {
        let all = tones(span.end, (s + 1) as f32);
        all[2 * span.start..].to_vec().into_boxed_slice()
    })))
}

/// Loads `mix` on deck 0 with `growing` live stems, the stems' controls set
/// apart (one at half, one muted), keylock on at a tempo off 1 (the
/// stretchers run) and the master untouched. Nothing plays yet.
fn set_up(
    controller: &mut fades_engine::Controller,
    mix: &Arc<Track>,
    growing: &Arc<GrowingStems>,
) {
    let half = StemControls {
        volume: 0.5,
        ..StemControls::default()
    };
    let mute = StemControls {
        mute: true,
        ..StemControls::default()
    };
    for c in [
        Command::Deck(0, DeckCommand::Load(Arc::clone(mix))),
        Command::Deck(0, DeckCommand::Grow(Arc::clone(growing))),
        Command::Deck(0, DeckCommand::SetKeylock(true)),
        Command::Deck(0, DeckCommand::SetTempo(1.04)),
        Command::Stem(0, StemCommand::Controls(1, half)),
        Command::Stem(0, StemCommand::Controls(3, mute)),
        Command::Mixer(MixerCommand::MasterVolume(1.0)),
        Command::Mixer(MixerCommand::Limiter(false)),
        Command::Mixer(MixerCommand::Headroom(0.0)),
    ] {
        controller.send(c).unwrap();
    }
}

fn bits(out: &[f32]) -> Vec<u32> {
    out.iter().map(|v| v.to_bits()).collect()
}

/// The stems of `from`, written to a new raw file at `path` (what the
/// stems worker does off the audio thread), its pool filled around
/// `position` as the reader does.
fn moved(from: &GrowingStems, path: std::path::PathBuf, position: f64) -> Arc<GrowingStems> {
    let mix = from.mix_arc();
    let layout = Layout {
        rate: RATE,
        frames: mix.frames(),
        layers: STEMS,
        form: Form::Stems16,
    };
    let raw = Arc::new(RawFile::create(path, layout).unwrap());
    let pool = Arc::new(Streamed::new(raw, 0..STEMS, SLOTS));
    let to = Arc::new(GrowingStems::streamed(Arc::clone(mix), Arc::clone(&pool)).unwrap());
    for b in 0..from.blocks() {
        if let Some(stems) = from.block(b) {
            assert!(to.publish(b, stems));
        }
    }
    pool.hint(&Want {
        position,
        tempo: 1.04,
        ..Want::default()
    });
    while pool.step() > 0 {}
    to
}

#[test]
fn live_stems_moved_to_flash_mid_play_sound_the_same_and_the_memory_goes() {
    let frames = 3 * STEM_BLOCK + 10_000;
    let mix = Arc::new(Track::from_stereo(RATE, tones(frames, 0.0)));
    let path =
        std::env::temp_dir().join(format!("fades-live-stems-move-{}.raw", std::process::id()));
    // Deck A keeps its stems in memory to the end; deck B moves them.
    let kept = Arc::new(GrowingStems::new(Arc::clone(&mix)));
    let in_ram = Arc::new(GrowingStems::new(Arc::clone(&mix)));
    let (mut a, mut a_c) = channel_with_workers(RATE, 0);
    let (mut b, mut b_c) = channel_with_workers(RATE, 0);
    set_up(&mut a_c, &mix, &kept);
    set_up(&mut b_c, &mix, &in_ram);
    for n in 0..2 {
        let stems = block(&kept, n);
        assert!(kept.publish(n, Arc::clone(&stems)));
        assert!(in_ram.publish(n, stems));
    }
    let (mut plain, mut plain_c) = channel_with_workers(RATE, 0);
    for c in [
        Command::Deck(0, DeckCommand::Load(Arc::clone(&mix))),
        Command::Deck(0, DeckCommand::SetKeylock(true)),
        Command::Deck(0, DeckCommand::SetTempo(1.04)),
        Command::Mixer(MixerCommand::MasterVolume(1.0)),
        Command::Mixer(MixerCommand::Limiter(false)),
        Command::Mixer(MixerCommand::Headroom(0.0)),
    ] {
        plain_c.send(c).unwrap();
    }
    let mut out_plain = vec![0.0f32; 2 * PERIOD];
    plain.render(&mut out_plain, 2, None);
    plain_c.send(Command::Deck(0, DeckCommand::Play)).unwrap();
    let mut on_flash: Option<Arc<GrowingStems>> = None;
    let mut out_a = vec![0.0f32; 2 * PERIOD];
    let mut out_b = vec![0.0f32; 2 * PERIOD];
    a.render(&mut out_a, 2, None);
    b.render(&mut out_b, 2, None);
    a_c.send(Command::Deck(0, DeckCommand::Play)).unwrap();
    b_c.send(Command::Deck(0, DeckCommand::Play)).unwrap();
    let misses = fades_engine::streamed::misses();
    let callbacks = (frames - 2 * PERIOD) * 100 / 104 / PERIOD;
    // The move lands in the middle of block 1, while the stems play.
    let swap_at = (STEM_BLOCK + STEM_BLOCK / 2) / PERIOD;
    let (mut allocated, mut heard_stems) = (0, false);
    let weak_ram = Arc::downgrade(&in_ram);
    let mut in_ram = Some(in_ram);
    for n in 0..callbacks {
        if n == swap_at {
            let from = in_ram.take().expect("still in memory");
            let to = moved(&from, path.clone(), (n * PERIOD) as f64 * 1.04);
            b_c.send(Command::Deck(0, DeckCommand::Grow(Arc::clone(&to))))
                .unwrap();
            on_flash = Some(to);
            // What the deck still holds is the last of the stems in memory.
            drop(from);
        }
        // The separation runs on, ahead of the decks, into the store each
        // deck has now.
        for (at, k) in [(swap_at + 20, 2), (swap_at + 60, 3)] {
            if n == at {
                let stems = block(&kept, k);
                assert!(kept.publish(k, Arc::clone(&stems)));
                assert!(on_flash.as_ref().unwrap().publish(k, stems));
            }
        }
        a.render(&mut out_a, 2, None);
        let before = allocations();
        b.render(&mut out_b, 2, None);
        allocated += allocations() - before;
        if let Some(f) = &on_flash {
            while f.streams().unwrap().step() > 0 {}
        }
        assert_eq!(
            bits(&out_a),
            bits(&out_b),
            "callback {n}: the same bits whichever store the stems are in"
        );
        plain.render(&mut out_plain, 2, None);
        heard_stems |= n > swap_at && bits(&out_b) != bits(&out_plain);
        if n == swap_at + 1 {
            b_c.collect_garbage();
            assert!(
                weak_ram.upgrade().is_none(),
                "the stems in memory went back through the garbage"
            );
        }
    }
    assert_eq!(allocated, 0, "the audio thread allocated");
    assert_eq!(fades_engine::streamed::misses(), misses, "no block missing");
    assert!(
        heard_stems,
        "the deck played the stems after the move, not only the mix"
    );
    drop(on_flash);
    b_c.send(Command::Deck(0, DeckCommand::Unload)).unwrap();
    for _ in 0..100 {
        b.render(&mut out_b, 2, None);
    }
    b_c.collect_garbage();
    assert!(!path.exists(), "the raw file goes with the stems");
}
