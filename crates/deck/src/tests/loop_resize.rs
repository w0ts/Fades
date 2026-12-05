//! Shrinking or moving a playing loop so the playhead falls outside it:
//! the playhead comes back into the loop at the same place in the bar,
//! cross-faded, and goes round it without a click.

use fades_dsp::click::{Click, LIMITS, measure_stereo};

use super::*;
use crate::tests::keylock;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const SECONDS: usize = 12;

#[derive(Debug, Clone, Copy)]
enum Play {
    Straight,
    Keylock(KeylockEngine),
}

fn tones(hz: f32) -> Track {
    let samples = (0..RATE as usize * SECONDS)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let v = 0.35 * (t * hz * std::f32::consts::TAU).sin()
                + 0.15 * (t * 7.3 * hz * std::f32::consts::TAU).sin();
            [v, -v]
        })
        .collect();
    Track::from_stereo(RATE, samples)
}

/// A deck at 120 BPM playing a 4-beat loop from 4 s (4.0..6.0 s).
fn looping_deck(stems: bool, play: Play) -> Deck {
    let mut deck = if stems {
        let mut d = Deck::with_stems(RATE);
        d.handle(Command::LoadStems(Arc::new(Stems([
            tones(61.7),
            tones(97.0),
            tones(131.0),
            tones(173.0),
        ]))));
        d
    } else {
        let mut d = Deck::new(RATE);
        d.handle(Command::Load(Arc::new(tones(61.7))));
        d
    };
    deck.handle(Command::SetGrid(Some(Grid::new(120.0, 0.0))));
    if let Play::Keylock(engine) = play {
        deck.set_keylock_engine(keylock(&deck, engine));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::SetTempo(1.04));
    }
    deck.handle(Command::Seek { seconds: 4.0 });
    deck.handle(Command::AutoLoop { beats: 4.0 });
    deck.handle(Command::Play);
    deck
}

/// One block: every layer's output summed, as the channel hears it.
fn block(deck: &mut Deck) -> Vec<f32> {
    let mut layers = vec![vec![0.0f32; 2 * BLOCK]; STEMS + 1];
    let mut outs: Vec<&mut [f32]> = layers.iter_mut().map(Vec::as_mut_slice).collect();
    let n = deck.process_layers(&mut outs);
    (0..2 * BLOCK)
        .map(|i| layers[..n].iter().map(|l| l[i]).sum())
        .collect()
}

/// Plays until the playhead passes `at_s`.
fn play_to(deck: &mut Deck, at_s: f64) -> Vec<f32> {
    let mut out = Vec::new();
    let mut last = deck.state().position_s;
    while last < at_s {
        out.extend(block(deck));
        let now = deck.state().position_s;
        assert!(now > last, "went round before {at_s}");
        last = now;
    }
    out
}

/// Plays to `at_s`, sends `changes` (each batch in a block of its own),
/// and plays 40 blocks more. Returns the output against the same loop
/// played on without the changes, and the playhead after each block, with
/// and without them.
fn around(
    stems: bool,
    play: Play,
    at_s: f64,
    changes: &[&[Command]],
) -> (Click, Vec<f64>, Vec<f64>) {
    let mut deck = looping_deck(stems, play);
    let mut steady = looping_deck(stems, play);
    play_to(&mut deck, at_s);
    play_to(&mut steady, at_s);
    let mut switched = Vec::new();
    let mut unswitched = Vec::new();
    let mut positions = Vec::new();
    let mut steady_positions = Vec::new();
    for b in 0..48usize {
        if let Some(batch) = b.checked_sub(8).and_then(|k| changes.get(k)) {
            for c in *batch {
                deck.handle(c.clone());
            }
        }
        switched.extend(block(&mut deck));
        unswitched.extend(block(&mut steady));
        if b >= 8 {
            positions.push(deck.state().position_s);
            steady_positions.push(steady.state().position_s);
        }
    }
    (
        measure_stereo(&switched, &unswitched),
        positions,
        steady_positions,
    )
}

/// Halved 0.1 s before the end of 4.0..6.0, the playhead lands 50 ms before
/// the end of 4.0..5.0 and goes round it while Light keylock still plays
/// straight after the jump (its output latency).
#[test]
fn a_loop_halved_near_its_end_goes_round_without_a_click() {
    let plays = [
        (false, Play::Straight),
        (false, Play::Keylock(KeylockEngine::Light)),
        (true, Play::Keylock(KeylockEngine::Light)),
    ];
    for (stems, play) in plays {
        let (click, positions, _) = around(stems, play, 5.9, &[&[Command::LoopScale(0.5)]]);
        assert!(!click.clicks(LIMITS), "stems {stems} {play:?}: {click:?}");
        let went_round = positions.windows(2).any(|w| w[1] < w[0]);
        assert!(went_round, "stems {stems} {play:?}: {positions:?}");
        assert!(positions.iter().all(|p| (4.0..5.0).contains(p)));
    }
}

/// Two resizes handled before the deck plays on (a quick turn of an
/// encoder): the second folds the place the first sends the playhead to.
#[test]
fn resizes_in_one_block_keep_the_playhead_in_the_loop() {
    let out_edge = Command::MoveLoop {
        edge: LoopEdge::Out,
        beats: None,
        steps: -1,
    };
    for second in [Command::LoopScale(0.5), out_edge] {
        let twice = [Command::LoopScale(0.5), second.clone()];
        let (click, positions, steady) = around(false, Play::Straight, 5.5, &[&twice]);
        assert!(!click.clicks(LIMITS), "{second:?}: {click:?}");
        assert!(
            positions.iter().all(|p| (4.0..4.5).contains(p)),
            "{second:?}: {positions:?}"
        );
        // On the beat as before: a whole number of beats (0.5 s) away.
        for (p, s) in positions.iter().zip(&steady) {
            let off = (p - s).rem_euclid(0.5);
            assert!(off.min(0.5 - off) < 1e-6, "{second:?}: {p} against {s}");
        }
    }
}
