//! Live stems that go to a raw file as they are separated play the same
//! bits as live stems held in memory, without an allocation on the audio
//! thread, and their file goes once the deck lets them go.

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::sync::Arc;

use fades_engine::streamed::{Form, Layout, RawFile, SLOTS};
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

/// Loads `mix` on deck 0 of `controller`, with `growing` live stems when
/// given, the stems' controls set apart (one at half, one muted) and the
/// master untouched. Nothing plays yet.
fn set_up(
    controller: &mut fades_engine::Controller,
    mix: &Arc<Track>,
    growing: Option<&Arc<GrowingStems>>,
) {
    let mut commands = vec![Command::Deck(0, DeckCommand::Load(Arc::clone(mix)))];
    if let Some(g) = growing {
        commands.push(Command::Deck(0, DeckCommand::Grow(Arc::clone(g))));
    }
    let half = StemControls {
        volume: 0.5,
        ..StemControls::default()
    };
    let mute = StemControls {
        mute: true,
        ..StemControls::default()
    };
    commands.extend([
        Command::Stem(0, StemCommand::Controls(1, half)),
        Command::Stem(0, StemCommand::Controls(3, mute)),
        Command::Mixer(MixerCommand::MasterVolume(1.0)),
        Command::Mixer(MixerCommand::Limiter(false)),
        Command::Mixer(MixerCommand::Headroom(0.0)),
    ]);
    for c in commands {
        controller.send(c).unwrap();
    }
}

fn bits(out: &[f32]) -> Vec<u32> {
    out.iter().map(|v| v.to_bits()).collect()
}

#[test]
fn streamed_live_stems_sound_the_same_without_allocating_and_their_file_goes() {
    let frames = 2 * STEM_BLOCK + 10_000;
    let mix = Arc::new(Track::from_stereo(RATE, tones(frames, 0.0)));
    let path = std::env::temp_dir().join(format!(
        "fades-streamed-live-stems-{}.raw",
        std::process::id()
    ));
    let layout = Layout {
        rate: RATE,
        frames,
        layers: STEMS,
        form: Form::Stems16,
    };
    let raw = Arc::new(RawFile::create(path.clone(), layout).unwrap());
    let pool = Arc::new(Streamed::new(raw, 0..STEMS, SLOTS));
    let in_ram = Arc::new(GrowingStems::new(Arc::clone(&mix)));
    let on_flash = Arc::new(GrowingStems::streamed(Arc::clone(&mix), Arc::clone(&pool)).unwrap());
    let (mut ram, mut ram_c) = channel_with_workers(RATE, 0);
    let (mut flash, mut flash_c) = channel_with_workers(RATE, 0);
    let (mut plain, mut plain_c) = channel_with_workers(RATE, 0);
    set_up(&mut ram_c, &mix, Some(&in_ram));
    set_up(&mut flash_c, &mix, Some(&on_flash));
    set_up(&mut plain_c, &mix, None);
    let publish = |b: usize| {
        let stems = block(&in_ram, b);
        assert!(in_ram.publish(b, Arc::clone(&stems)));
        assert!(on_flash.publish(b, stems));
    };
    publish(0);
    // The reader (stepped here, as its thread does) has the start in
    // before the deck first looks: stems on flash are ready where they are
    // in the pool, so the deck takes them over at the same moment.
    while pool.step() > 0 {}
    let mut a = vec![0.0f32; 2 * PERIOD];
    let mut b = vec![0.0f32; 2 * PERIOD];
    let mut c = vec![0.0f32; 2 * PERIOD];
    ram.render(&mut a, 2, None);
    flash.render(&mut b, 2, None);
    plain.render(&mut c, 2, None);
    for controller in [&mut ram_c, &mut flash_c, &mut plain_c] {
        controller
            .send(Command::Deck(0, DeckCommand::Play))
            .unwrap();
    }
    let misses = fades_engine::streamed::misses();
    let callbacks = (frames - PERIOD) / PERIOD;
    let (mut allocated, mut heard) = (0, false);
    for n in 0..callbacks {
        // The separation runs ahead of the decks: block 1 a second in,
        // block 2 two seconds in, each well before the decks get there.
        if n == 170 || n == 340 {
            publish(n / 170);
        }
        ram.render(&mut a, 2, None);
        let before = allocations();
        flash.render(&mut b, 2, None);
        allocated += allocations() - before;
        plain.render(&mut c, 2, None);
        while pool.step() > 0 {}
        assert_eq!(
            bits(&a),
            bits(&b),
            "callback {n}: the same bits as in memory"
        );
        heard |= bits(&a) != bits(&c);
    }
    assert_eq!(allocated, 0, "the audio thread allocated");
    assert_eq!(fades_engine::streamed::misses(), misses, "no block missing");
    assert!(heard, "the decks played the stems, not only the mix");
    assert!(on_flash.is_complete() && path.exists());
    flash_c.send(Command::Deck(0, DeckCommand::Unload)).unwrap();
    // The unload fades out over a few callbacks before the deck lets go.
    for _ in 0..100 {
        flash.render(&mut b, 2, None);
    }
    flash_c.collect_garbage();
    assert!(path.exists(), "still held here");
    drop((on_flash, pool));
    assert!(!path.exists(), "the raw file goes with the stems");
}
