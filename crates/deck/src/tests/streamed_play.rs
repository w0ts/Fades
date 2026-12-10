//! A deck plays the same bits from a raw file as from memory: the same
//! track (or stems, or stems separating) rendered both ways through play,
//! keylock, seeks, hot cues, loops, reverse and a scratch, each callback
//! compared bit for bit. The reader runs between callbacks, as its thread
//! would.

use crate::streamed::raw::tests::temp_path;
use crate::streamed::{Form, Layout, RawFile, SLOTS, Streamed};

use super::*;

const RATE: u32 = 44_100;
const OUT: u32 = 48_000;
const CALLBACK: usize = 256;

fn signal(frames: usize, seed: u32) -> Vec<f32> {
    let mut noise = seed;
    (0..2 * frames)
        .map(|i| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let t = (i / 2) as f32 / RATE as f32;
            let hz = 110.0 * (seed % 5 + 1) as f32;
            0.6 * (t * hz * std::f32::consts::TAU).sin()
                + 0.1 * ((noise >> 8) as f32 / (1 << 24) as f32 - 0.5)
        })
        .collect()
}

/// `layers` written to a raw file, played from a pool.
fn streamed(layers: &[&Track]) -> Arc<Streamed> {
    let layout = Layout {
        rate: RATE,
        frames: layers[0].frames(),
        layers: layers.len(),
        form: Form::F32,
    };
    let raw = RawFile::create(temp_path("play"), layout).unwrap();
    for b in 0..layout.blocks() {
        let span = layout.block_frames(b);
        let parts: Vec<&[f32]> = layers
            .iter()
            .map(|t| &t.samples()[2 * span.start..2 * span.end])
            .collect();
        raw.write_block(b, &parts).unwrap();
    }
    Arc::new(Streamed::new(Arc::new(raw), 0..layers.len(), SLOTS))
}

/// What both decks are told, and how many callbacks they play after it.
fn script() -> Vec<(Vec<Command>, usize)> {
    let mut hotcues = [None; HOTCUES];
    hotcues[0] = Some(HotcuePoint {
        start_s: 3.3,
        kind: CueKind::Cue,
        loop_s: None,
    });
    vec![
        (
            vec![Command::RestoreCues {
                cue_s: Some(0.5),
                hotcues,
            }],
            1,
        ),
        (vec![Command::Play], 200),
        (
            vec![Command::SetTempo(1.08), Command::SetKeylock(true)],
            200,
        ),
        (vec![Command::Seek { seconds: 14.2 }], 150),
        (vec![Command::Hotcue(0)], 150),
        (vec![Command::AutoLoop { beats: 2.0 }], 400),
        (vec![Command::LoopToggle, Command::SetKeylock(false)], 50),
        (vec![Command::Reverse(true)], 120),
        (vec![Command::Reverse(false), Command::ScratchStart], 2),
        (vec![Command::ScratchMove(0.3)], 40),
        (vec![Command::ScratchMove(-0.5)], 40),
        (vec![Command::ScratchEnd], 100),
        (
            vec![Command::BeatJump {
                beats: -16.0,
                stay_in_loop: false,
            }],
            100,
        ),
        (vec![Command::Pause], 40),
    ]
}

/// Runs the script on both decks; `render` plays one callback and gives
/// what it played. The reader runs first (its thread runs ahead of the
/// deck), and again before every callback.
fn compare(
    ram: &mut Deck,
    file: &mut Deck,
    pool: &Streamed,
    render: impl Fn(&mut Deck) -> Vec<f32>,
) {
    while pool.step() > 0 {}
    let mut heard = false;
    for (step, (commands, callbacks)) in script().into_iter().enumerate() {
        for command in commands {
            ram.handle(command.clone());
            file.handle(command);
        }
        for c in 0..callbacks {
            while pool.step() > 0 {}
            let (a, b) = (render(ram), render(file));
            let first = a
                .iter()
                .zip(&b)
                .position(|(x, y)| x.to_bits() != y.to_bits());
            assert!(
                first.is_none(),
                "step {step} callback {c} differs at {first:?}"
            );
            heard |= a.iter().any(|&v| v != 0.0);
        }
    }
    assert!(heard, "it played");
}

#[test]
fn a_streamed_track_plays_the_same_bits_as_in_memory() {
    let track = Arc::new(Track::from_stereo(RATE, signal(RATE as usize * 24, 7)));
    let pool = streamed(&[&track]);
    let mut ram = Deck::new(OUT);
    let mut file = Deck::new(OUT);
    ram.handle(Command::Load(Arc::clone(&track)));
    file.handle(Command::LoadStreamed(Arc::clone(&pool)));
    compare(&mut ram, &mut file, &pool, |d| run(d, CALLBACK));
}

fn layers_of(deck: &mut Deck) -> Vec<f32> {
    let mut outs = vec![vec![0.0; 2 * CALLBACK]; MAX_LAYERS];
    let mut refs: Vec<&mut [f32]> = outs.iter_mut().map(Vec::as_mut_slice).collect();
    deck.process_layers(&mut refs);
    outs.concat()
}

#[test]
fn streamed_stems_play_the_same_bits_as_in_memory() {
    let stems: [Track; STEMS] = std::array::from_fn(|s| {
        Track::from_stereo(RATE, signal(RATE as usize * 24, 11 + s as u32))
    });
    let pool = streamed(&stems.each_ref());
    let mut ram = Deck::with_stems(OUT);
    let mut file = Deck::with_stems(OUT);
    ram.handle(Command::LoadStems(Arc::new(Stems(stems))));
    file.handle(Command::LoadStreamed(Arc::clone(&pool)));
    assert!(file.has_stems());
    compare(&mut ram, &mut file, &pool, layers_of);
}

#[test]
fn stems_separating_to_flash_play_the_same_bits_as_in_memory() {
    let frames = RATE as usize * 24;
    let mix = Arc::new(Track::from_stereo(RATE, signal(frames, 3)));
    let layout = Layout {
        rate: RATE,
        frames,
        layers: STEMS,
        form: Form::Stems16,
    };
    let raw = Arc::new(RawFile::create(temp_path("grow"), layout).unwrap());
    let pool = Arc::new(Streamed::new(raw, 0..STEMS, SLOTS));
    let in_ram = Arc::new(GrowingStems::new(Arc::clone(&mix)));
    let on_flash = Arc::new(GrowingStems::streamed(Arc::clone(&mix), Arc::clone(&pool)).unwrap());
    // Every other block is separated: the decks play the mix where the
    // stems are missing, the stems where they are there.
    for b in (0..in_ram.blocks()).step_by(2) {
        let n = in_ram.block_frames(b).len();
        let block = Arc::new(StemBlock::new(std::array::from_fn(|s| {
            signal(n, 20 + s as u32).into_boxed_slice()
        })));
        assert!(in_ram.publish(b, Arc::clone(&block)));
        assert!(on_flash.publish(b, block));
    }
    let mut ram = Deck::with_stems(OUT);
    let mut file = Deck::with_stems(OUT);
    ram.handle(Command::Load(Arc::clone(&mix)));
    file.handle(Command::Load(Arc::clone(&mix)));
    assert!(ram.handle(Command::Grow(in_ram)).is_some());
    assert!(file.handle(Command::Grow(on_flash)).is_some());
    compare(&mut ram, &mut file, &pool, layers_of);
}

/// A deck playing from flash, read around its start.
fn playing_streamed(seconds: usize) -> (Deck, Arc<Streamed>) {
    let track = Arc::new(Track::from_stereo(RATE, signal(RATE as usize * seconds, 5)));
    let pool = streamed(&[&track]);
    let mut deck = Deck::new(OUT);
    deck.handle(Command::LoadStreamed(Arc::clone(&pool)));
    deck.handle(Command::Play);
    while pool.step() > 0 {}
    run(&mut deck, CALLBACK * 20);
    (deck, pool)
}

#[test]
fn a_jump_to_a_place_not_read_yet_waits_playing_and_lands_in_time() {
    let (mut deck, pool) = playing_streamed(60);
    let issued = deck.state().position_s;
    deck.handle(Command::Seek { seconds: 50.0 });
    let holds = crate::streamed::counters().holds;
    let waiting = run(&mut deck, CALLBACK * 10);
    assert!(deck.state().position_s < 5.0, "still where it was");
    assert!(waiting.iter().any(|&v| v != 0.0), "and audible");
    assert!(
        crate::streamed::counters().holds > holds,
        "the wait is counted"
    );
    let waited = deck.state().position_s - issued;
    while pool.step() > 0 {}
    run(&mut deck, CALLBACK * 4);
    let landed = deck.state().position_s;
    assert!(
        landed > 50.0 + waited,
        "lands as far on as it played: {landed}"
    );
    assert!(landed < 50.0 + waited + 0.1, "{landed}");
}

#[test]
fn a_deck_started_where_nothing_is_read_holds_still_until_it_is() {
    let (mut deck, pool) = playing_streamed(60);
    deck.handle(Command::Pause);
    run(&mut deck, CALLBACK * 4);
    deck.handle(Command::Seek { seconds: 40.0 });
    deck.handle(Command::Play);
    let holds = crate::streamed::counters().holds;
    assert!(
        run(&mut deck, CALLBACK * 4).iter().all(|&v| v == 0.0),
        "silent"
    );
    assert!((deck.state().position_s - 40.0).abs() < 1e-9, "and still");
    assert!(crate::streamed::counters().holds > holds);
    while pool.step() > 0 {}
    let out = run(&mut deck, CALLBACK * 4);
    assert!(out.iter().any(|&v| v != 0.0), "plays once the block is in");
    assert!(deck.state().position_s > 40.0);
}
