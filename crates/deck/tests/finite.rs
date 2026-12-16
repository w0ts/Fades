//! A sample that is not a number in a track: whoever renders the deck
//! silences the block it spoils and tells the deck (`restart_sound`), and
//! the deck plays on once it is past it, at the same place and as loud, on
//! both keylock engines, with stems, with and without a preparer.

use std::sync::Arc;

use fades_deck::prepare::Preparer;
use fades_deck::{Command, Deck, Keylock, STEMS, Stems, Track};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const LEAD: usize = 2;
const BLOCKS: usize = RATE as usize / BLOCK;

/// A tone, its frame a quarter of a second in spoiled by `bad`.
fn tone(freq: f32, bad: Option<f32>) -> Track {
    let mut samples: Vec<f32> = (0..RATE as usize * 2)
        .flat_map(|i| {
            let v = (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin() * 0.4;
            [v, v]
        })
        .collect();
    if let Some(bad) = bad {
        samples[RATE as usize / 2] = bad;
    }
    Track::from_stereo(RATE, samples)
}

/// What a deck plays with: stems, the Fine keylock, keylock on, a preparer.
type Case = [bool; 4];

fn deck([stems, fine, keylock, prepared]: Case, bad: Option<f32>) -> Deck {
    let mut deck = if stems {
        Deck::with_stems(RATE)
    } else {
        Deck::new(RATE)
    };
    if fine {
        deck.set_keylock_engine(Keylock::Fine(deck.fine_keylock()));
    }
    deck.prepare_starts(prepared);
    if stems {
        let stem = |k: usize| tone(110.0 * (k + 1) as f32, bad.filter(|_| k == 1));
        let stems: [Track; STEMS] = std::array::from_fn(stem);
        deck.handle(Command::LoadStems(Arc::new(Stems(stems))));
    } else {
        deck.handle(Command::Load(Arc::new(tone(440.0, bad))));
    }
    deck.handle(Command::SetKeylock(keylock));
    deck.handle(Command::SetTempo(1.04));
    deck.handle(Command::Play);
    deck
}

/// Plays `BLOCKS` blocks as the engine does: the peak of each, 0 for one
/// that was silenced, and how many were.
fn play(deck: &mut Deck) -> (Vec<f32>, usize) {
    let mut preparer = Preparer::new(RATE);
    let mut silenced = 0;
    let mut out = [0.0f32; 2 * BLOCK];
    let peaks = (0..BLOCKS)
        .map(|_| {
            deck.process(&mut out);
            if !fades_dsp::finite::all_finite(&out) {
                out.fill(0.0);
                silenced += 1;
                deck.restart_sound();
            }
            while let Some(set) = deck.take_given_back() {
                preparer.give_back(set);
            }
            if let Some(request) = deck.take_request(|_, _| LEAD) {
                deck.offer(preparer.prepare(request).expect("a spare set"));
            }
            out.iter().fold(0.0f32, |m, x| m.max(x.abs()))
        })
        .collect();
    (peaks, silenced)
}

#[test]
fn a_deck_plays_on_past_a_bad_sample() {
    for case in 0..16 {
        let case: Case = [1, 2, 4, 8].map(|bit| case & bit != 0);
        let mut well = deck(case, None);
        let (expected, none) = play(&mut well);
        assert_eq!(none, 0);
        for bad in [f32::NAN, f32::INFINITY] {
            let what = format!("[stems, fine, keylock, prepared] {case:?}, {bad}");
            let mut hurt = deck(case, Some(bad));
            let (peaks, silenced) = play(&mut hurt);
            assert!(silenced > 0, "{what}: the sample is heard");
            // The stretchers read ahead and around it: a tenth of a second.
            assert!(silenced <= 20, "{what}: {silenced} blocks");
            let last = BLOCKS / 4;
            let loud = |p: &[f32]| p[BLOCKS - last..].iter().sum::<f32>() / last as f32;
            let (got, wanted) = (loud(&peaks), loud(&expected));
            assert!(
                (got - wanted).abs() < 0.1 * wanted,
                "{what}: {got}, {wanted}"
            );
            let (a, b) = (hurt.state().position_s, well.state().position_s);
            assert!((a - b).abs() < 1e-3, "{what}: at {a} instead of {b}");
            assert!(hurt.state().playing);
        }
    }
}
