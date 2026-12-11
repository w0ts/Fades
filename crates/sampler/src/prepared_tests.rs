//! Sample decks whose players' keylock starts a preparer serves
//! (`SampleDeck::prepare_starts`): a trigger does no start work (primes,
//! resets, seeks) on the audio thread. A quantized trigger of a slot
//! standing still plays on the beat as without a preparer; an unquantized
//! one starts from its cell's start once its set is there.

use super::*;
use fades_deck::prepare::Preparer;
use fades_stretch::work;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn tone(seconds: f64) -> Arc<Track> {
    let frames = (seconds * f64::from(RATE)) as usize;
    Arc::new(Track::from_stereo(
        RATE,
        (0..frames)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.5;
                [v, v]
            })
            .collect(),
    ))
}

/// A sample deck at 126 BPM playing cells of 120 (keylock stretches them),
/// served by an inline preparer or not.
struct Rig {
    deck: SampleDeck,
    preparer: Option<Preparer>,
    starts: u64,
}

impl Rig {
    fn new(prepared: bool, quantize: bool) -> Self {
        Self::with(prepared, quantize, tone(4.0))
    }

    /// A rig whose cell plays `track`.
    fn with(prepared: bool, quantize: bool, track: Arc<Track>) -> Self {
        let mut deck = SampleDeck::new(RATE);
        deck.handle(Command::SetBehaviour(Behaviour {
            auto_play: false,
            one_shot_ignores_quantize: false,
            one_shot_ignores_punch: false,
        }));
        deck.handle(Command::SetBaseBpm(126.0));
        deck.handle(Command::SetQuantize {
            on: quantize,
            beats: 1.0,
        });
        deck.handle(Command::LoadCell {
            slot: 0,
            cell: 0,
            audio: CellAudio {
                track,
                params: CellParams::default(),
            },
        });
        deck.prepare_starts(prepared);
        deck.handle(Command::Play(true));
        Self {
            deck,
            preparer: prepared.then(|| Preparer::new(RATE)),
            starts: 0,
        }
    }

    fn handle(&mut self, command: Command) {
        work::take();
        self.deck.handle(command);
        self.starts += work::take().starts();
    }

    /// One block: slot 0's output, then the preparer's round.
    fn block(&mut self) -> Vec<f32> {
        let mut bufs: [Vec<f32>; SLOTS] = std::array::from_fn(|_| vec![0.0; 2 * BLOCK]);
        let [a, b, c, d] = &mut bufs;
        work::take();
        self.deck.process(&mut [a, b, c, d]);
        self.starts += work::take().starts();
        if let Some(preparer) = &mut self.preparer {
            for slot in 0..SLOTS {
                let player = self.deck.player_mut(slot).expect("a slot");
                while let Some(set) = player.take_given_back() {
                    preparer.give_back(set);
                }
                if let Some(request) = player.take_request(|_, _| 1) {
                    let set = preparer.prepare(request).expect("the spare set");
                    player.offer(set);
                }
                while let Some(set) = player.take_given_back() {
                    preparer.give_back(set);
                }
            }
            work::take();
        }
        std::mem::take(&mut bufs[0])
    }

    /// Blocks until slot 0 is heard (at most `most`): how many were silent.
    fn silent_blocks(&mut self, most: usize) -> usize {
        (0..most)
            .find(|_| self.block().iter().any(|x| x.abs() > 1e-3))
            .unwrap_or(most)
    }
}

#[test]
fn the_beat_overshoot_is_where_the_beats_block_starts_past_it() {
    // 120 BPM, blocks of 0.1 s: a fifth of a beat a block.
    let late = beat_overshoot_s(0.3, 1.0, 120.0, 0.1);
    assert!((late - 0.1 * 0.5).abs() < 1e-9, "{late}");
    assert!(
        beat_overshoot_s(0.2, 1.0, 120.0, 0.1).abs() < 1e-9,
        "on the beat"
    );
    assert!((beat_overshoot_s(1.1, 1.0, 120.0, 0.1) - 0.05).abs() < 1e-9);
}

#[test]
fn a_quantized_trigger_of_a_still_slot_plays_on_the_beat_with_no_start_work() {
    let mut silent = Vec::new();
    let mut outs = Vec::new();
    for prepared in [false, true] {
        let mut rig = Rig::new(prepared, true);
        for _ in 0..10 {
            rig.block();
        }
        rig.starts = 0;
        rig.handle(Command::Trigger {
            slot: 0,
            cell: 0,
            pressed: true,
        });
        silent.push(rig.silent_blocks(200));
        let out: Vec<f32> = (0..40).flat_map(|_| rig.block()).collect();
        if prepared {
            assert_eq!(rig.starts, 0, "start work on the audio thread");
        } else {
            assert!(rig.starts > 0, "the baseline starts in place");
        }
        outs.push(out);
    }
    assert_eq!(silent[0], silent[1], "on the same beat");
    let worst = outs[0]
        .iter()
        .zip(&outs[1])
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-3, "plays as in place, differs by {worst}");
}

#[test]
fn an_unquantized_trigger_starts_from_its_cell_start_once_its_set_is_there() {
    let mut rig = Rig::new(true, false);
    for _ in 0..10 {
        rig.block();
    }
    rig.starts = 0;
    rig.handle(Command::Trigger {
        slot: 0,
        cell: 0,
        pressed: true,
    });
    let silent = rig.silent_blocks(20);
    assert!(silent <= 2, "{silent} silent blocks");
    for _ in 0..20 {
        rig.block();
    }
    assert_eq!(rig.starts, 0, "start work on the audio thread");
    // Heard from its start: 21 blocks played at 126 / 120.
    let played = 21.0 * BLOCK as f64 / f64::from(RATE) * 126.0 / 120.0;
    let at = rig.deck.state().slots[0].position_s;
    assert!((at - played).abs() < 0.002, "at {at}, played {played}");
}

/// Runs one block of `rig`'s deck without serving its players.
fn block_unserved(rig: &mut Rig) {
    let mut bufs: [Vec<f32>; SLOTS] = std::array::from_fn(|_| vec![0.0; 2 * BLOCK]);
    let [a, b, c, d] = &mut bufs;
    rig.deck.process(&mut [a, b, c, d]);
}

#[test]
fn a_replaced_sample_decks_late_set_never_reaches_the_new_one() {
    let track = tone(4.0);
    let trigger = || Command::Trigger {
        slot: 0,
        cell: 0,
        pressed: true,
    };
    // The old deck's player asks; its set is on its way when the deck is
    // replaced by one playing the same cell.
    let mut old = Rig::with(true, false, Arc::clone(&track));
    for _ in 0..10 {
        old.block();
    }
    old.handle(trigger());
    block_unserved(&mut old);
    let player = old.deck.player_mut(0).expect("a slot");
    let stale = player.take_request(|_, _| 1).expect("the old player asks");
    let mut new = Rig::with(true, false, track);
    for _ in 0..10 {
        new.block();
    }
    new.handle(trigger());
    block_unserved(&mut new);
    let preparer = new.preparer.as_mut().expect("a preparer");
    let stale = preparer.prepare(stale).expect("the spare set");
    let player = new.deck.player_mut(0).expect("a slot");
    let own = player.take_request(|_, _| 1).expect("the new player asks");
    // The late set reaches the slot the old player had.
    player.offer(stale);
    assert_eq!(
        player.prepare_counts(),
        (0, 0),
        "the old player's set taken"
    );
    let back = player.take_given_back().expect("given back");
    preparer.give_back(back);
    let own = preparer.prepare(own).expect("the spare set");
    new.deck.player_mut(0).expect("a slot").offer(own);
    new.starts = 0;
    let silent = new.silent_blocks(20);
    assert!(silent <= 2, "{silent} silent blocks");
    assert_eq!(new.starts, 0, "start work on the audio thread");
    let player = new.deck.player_mut(0).expect("a slot");
    assert_eq!(player.prepare_counts(), (1, 0), "its own set taken");
}
