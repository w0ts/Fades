//! A jog touch's tail and a let-go's priming wait for the deck's next
//! `process` call: handling the command does no rendering.

use super::*;
use crate::tests::keylock;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

/// A stem deck playing with keylock on `engine`, a little off tempo.
fn stem_deck(engine: KeylockEngine) -> Deck {
    let stem = |hz: f32| {
        let samples = (0..RATE as usize * 10)
            .flat_map(|i| {
                let v = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * 0.5;
                [v, -v]
            })
            .collect();
        Track::from_stereo(RATE, samples)
    };
    let mut deck = Deck::with_stems(RATE);
    deck.handle(Command::LoadStems(Arc::new(Stems([
        stem(220.0),
        stem(330.0),
        stem(440.0),
        stem(550.0),
    ]))));
    deck.set_keylock_engine(keylock(&deck, engine));
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::SetTempo(1.04));
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::Play);
    deck
}

/// One `process_layers` call of `frames` frames: the layers' outputs.
fn block(deck: &mut Deck, frames: usize) -> Vec<f32> {
    let mut layers = vec![vec![0.0f32; 2 * frames]; STEMS + 1];
    let mut outs: Vec<&mut [f32]> = layers.iter_mut().map(Vec::as_mut_slice).collect();
    deck.process_layers(&mut outs);
    layers.concat()
}

fn blocks(deck: &mut Deck, n: usize) -> Vec<f32> {
    (0..n).flat_map(|_| block(deck, BLOCK)).collect()
}

#[test]
fn a_touch_renders_its_tail_in_the_next_process_not_when_handled() {
    let mut deck = stem_deck(KeylockEngine::Fine);
    blocks(&mut deck, 40);
    assert!(deck.stretching);
    deck.handle(Command::ScratchStart);
    deck.handle(Command::ScratchMove(0.01));
    assert_eq!(deck.tail_left, 0, "no tail rendered while handling");
    assert!(deck.switch_due);
    let tail = deck.tail[0].len();
    assert!(tail > 64);
    block(&mut deck, 64);
    assert!(!deck.switch_due);
    assert_eq!(
        deck.tail_left,
        tail - 64,
        "the tail fades out under the scratch"
    );
}

#[test]
fn a_let_go_primes_in_the_next_process_not_when_handled() {
    for engine in [KeylockEngine::Fine, KeylockEngine::Light] {
        let mut deck = stem_deck(engine);
        blocks(&mut deck, 40);
        deck.handle(Command::ScratchStart);
        for _ in 0..10 {
            deck.handle(Command::ScratchMove(0.01));
            block(&mut deck, BLOCK);
        }
        let primed = deck.primed;
        deck.handle(Command::ScratchEnd);
        assert!(deck.prime_due, "{engine:?}");
        assert_eq!(
            deck.primed, primed,
            "{engine:?}: nothing primed while handling"
        );
        let out = blocks(&mut deck, 20);
        assert!(!deck.prime_due && deck.stretching, "{engine:?}");
        assert!(out.iter().any(|x| x.abs() > 0.1), "{engine:?}: plays on");
    }
}

#[test]
fn touching_again_before_the_next_process_skips_the_priming() {
    let mut deck = stem_deck(KeylockEngine::Fine);
    blocks(&mut deck, 40);
    deck.handle(Command::ScratchStart);
    for _ in 0..10 {
        deck.handle(Command::ScratchMove(0.01));
        block(&mut deck, BLOCK);
    }
    let primed = deck.primed;
    deck.handle(Command::ScratchEnd);
    deck.handle(Command::ScratchStart);
    deck.handle(Command::ScratchMove(0.01));
    block(&mut deck, BLOCK);
    assert!(!deck.prime_due && !deck.switch_due);
    assert_eq!(deck.primed, primed, "not primed");
    assert!(deck.state().scratching);
}

/// The jog's commands of each callback, played two ways: the deferred work
/// done right after each command (when the commands used to do it), and
/// left to the next `process` call. Both sound the same, bit for bit.
#[test]
fn deferring_the_touch_and_let_go_work_changes_nothing_heard() {
    let script: [&[Command]; 9] = [
        &[Command::ScratchStart, Command::ScratchMove(0.02)],
        &[Command::ScratchMove(0.03)],
        &[Command::ScratchMove(-0.01)],
        &[Command::ScratchEnd],
        &[],
        &[Command::ScratchStart, Command::ScratchEnd],
        &[],
        &[Command::ScratchStart, Command::ScratchMove(0.02)],
        &[
            Command::ScratchEnd,
            Command::ScratchStart,
            Command::ScratchEnd,
        ],
    ];
    for engine in [KeylockEngine::Fine, KeylockEngine::Light] {
        let [mut at_once, mut deferred] = [true, false].map(|_| stem_deck(engine));
        assert_eq!(blocks(&mut at_once, 40), blocks(&mut deferred, 40));
        for (k, commands) in script.iter().enumerate() {
            for command in *commands {
                at_once.handle(command.clone());
                at_once.finish_scratch_commands();
                deferred.handle(command.clone());
            }
            let (a, b) = (blocks(&mut at_once, 6), blocks(&mut deferred, 6));
            let same = a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits());
            assert!(same, "{engine:?}: callback {k} differs");
        }
    }
}

/// One call of `frames` frames: the layers mixed, interleaved stereo.
fn mixed(deck: &mut Deck, frames: usize) -> Vec<f32> {
    let layers = block(deck, frames);
    let size = 2 * frames;
    (0..size)
        .map(|i| layers.chunks(size).map(|l| l[i]).sum())
        .collect()
}

/// Fine stems let go of at every block size: no layer starts at once, the
/// playhead plays straight until the last has started, then cross-fades
/// into the stretched sound, without a click against the deck playing on.
#[test]
fn a_fine_let_go_starts_its_layers_under_a_bridge_without_a_click() {
    use fades_dsp::click::{LIMITS, measure_stereo};
    for frames in [64, 256, 512, 1024] {
        let calls = |seconds: f64| (seconds * f64::from(RATE) / frames as f64).ceil() as usize;
        let mut deck = stem_deck(KeylockEngine::Fine);
        blocks(&mut deck, 40);
        let steady: Vec<f32> = (0..calls(0.5))
            .flat_map(|_| mixed(&mut deck, frames))
            .collect();
        deck.handle(Command::ScratchStart);
        for _ in 0..calls(0.1) {
            deck.handle(Command::ScratchMove(frames as f64 / f64::from(RATE)));
            mixed(&mut deck, frames);
        }
        deck.handle(Command::ScratchEnd);
        let mut switched = mixed(&mut deck, frames);
        assert!(deck.bridge.held(), "{frames}: plays straight");
        assert!(
            deck.waiting[0],
            "{frames}: the first layer does not start at once"
        );
        let mut released = None;
        for call in 1..calls(1.0) {
            switched.extend(mixed(&mut deck, frames));
            if released.is_none() && !deck.bridge.held() {
                released = Some(call * frames);
            }
        }
        let released = released.expect("the bridge ends");
        assert!(!deck.bridge.active() && !deck.waiting.contains(&true));
        let click = measure_stereo(&switched, &steady);
        println!(
            "{frames} frames: straight for {:.0} ms; {click:?}",
            1e3 * released as f64 / f64::from(RATE)
        );
        assert!(!click.clicks(LIMITS), "{frames} frames: {click:?}");
    }
}
