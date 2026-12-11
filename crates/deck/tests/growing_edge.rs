//! A growing deck whose separation runs just behind its playhead (live
//! stems on a device that only just keeps up): its stems arrive, take over,
//! run out, and the mix comes back, again and again. None of those returns
//! starts a layer on the deck's own thread, even when the preparer's sets
//! come late, and a return the stems no longer need gives its set back at
//! once (one set goes round every deck of the engine).

use std::collections::VecDeque;
use std::sync::Arc;

use fades_deck::activity::PARKED_SHIFT;
use fades_deck::growing::{self, GrowingStems, StemBlock};
use fades_deck::prepare::{Prepared, Preparer};
use fades_deck::{Command, Deck, Keylock, Track};
use fades_stretch::work;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const TEMPO: f64 = 1.04;

fn sine(level: f32, from: usize, to: usize) -> Vec<f32> {
    (from..to)
        .flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * level;
            [v, v]
        })
        .collect()
}

/// A mix of `blocks` separation blocks, none of its stems there yet.
fn growing_mix(blocks: usize) -> Arc<GrowingStems> {
    let frames = blocks * growing::BLOCK;
    let mix = Arc::new(Track::from_stereo(RATE, sine(0.4, 0, frames)));
    Arc::new(GrowingStems::new(mix))
}

fn publish(g: &GrowingStems, b: usize) {
    let range = g.block_frames(b);
    let stem = || sine(0.1, range.start, range.end).into_boxed_slice();
    assert!(g.publish(b, Arc::new(StemBlock::new(std::array::from_fn(|_| stem())))));
}

/// A deck playing a growing mix, served as the engine serves it
/// (`prepare_link`): one set goes round, a request is answered between
/// blocks, offered at the start of a later block (`late` says how many
/// blocks after its landing, request by request from the stems' arrival
/// on; the deck's start before that is on time), and the separation
/// publishes each block once the playhead is `behind` frames into it.
struct Edge {
    deck: Deck,
    growing: Arc<GrowingStems>,
    preparer: Preparer,
    lead: usize,
    late: fn(usize) -> usize,
    behind: usize,
    /// Requests answered so far; the set out (requested, or in the deck).
    requests: usize,
    out: bool,
    answers: VecDeque<(u64, Box<Prepared>)>,
    block: u64,
    /// Start work on the deck's own thread.
    starts: u64,
}

impl Edge {
    fn new(fine: bool, lead: usize, late: fn(usize) -> usize, behind: usize) -> Self {
        let growing = growing_mix(4);
        let mut deck = Deck::with_stems(RATE);
        if fine {
            deck.set_keylock_engine(Keylock::Fine(deck.fine_keylock()));
        }
        deck.prepare_starts(true);
        deck.handle(Command::Load(Arc::clone(growing.mix_arc())));
        deck.handle(Command::SetTempo(TEMPO));
        deck.handle(Command::SetKeylock(true));
        let mut edge = Self {
            deck,
            growing,
            preparer: Preparer::new(RATE),
            lead,
            late: |_| 0,
            behind,
            requests: 0,
            out: false,
            answers: VecDeque::new(),
            block: 0,
            starts: 0,
        };
        edge.run(4);
        edge.deck.handle(Command::Play);
        edge.run(8);
        assert_eq!(
            edge.deck.prepare_counts(),
            (1, 0),
            "played on a prepared set"
        );
        edge.deck.handle(Command::Grow(Arc::clone(&edge.growing)));
        edge.starts = 0;
        edge.requests = 0;
        edge.late = late;
        edge
    }

    fn playhead(&self) -> usize {
        (self.deck.state().position_s * f64::from(RATE)) as usize
    }

    /// The separation: every block the playhead is `behind` frames into.
    fn separate(&self) {
        let at = self.playhead();
        for b in 0..self.growing.blocks() {
            let start = self.growing.block_frames(b).start;
            if !self.growing.is_ready(b) && at >= start + self.behind {
                publish(&self.growing, b);
            }
        }
    }

    fn give_back(&mut self) {
        while let Some(set) = self.deck.take_given_back() {
            self.preparer.give_back(set);
            self.out = false;
        }
    }

    fn block(&mut self) {
        self.separate();
        while self
            .answers
            .front()
            .is_some_and(|(at, _)| *at <= self.block)
        {
            if let Some((_, set)) = self.answers.pop_front() {
                self.deck.offer(set);
            }
        }
        let mut out = [0.0; 2 * BLOCK];
        work::take();
        self.deck.process(&mut out);
        self.starts += work::take().starts();
        self.block += 1;
        self.give_back();
        if self.out {
            return;
        }
        let lead = self.lead;
        if let Some(request) = self.deck.take_request(|_, _| lead) {
            let set = self.preparer.prepare(request).expect("the spare set");
            // On time: offered at the start of the next block. Late: after
            // its landing (`lead` blocks on).
            let late = (self.late)(self.requests);
            let at = self.block + if late > 0 { (lead + late) as u64 } else { 0 };
            self.answers.push_back((at, set));
            self.requests += 1;
            self.out = true;
        }
        work::take();
    }

    /// Runs `blocks` blocks; how many times the mix came back.
    fn run(&mut self, blocks: usize) -> usize {
        let mut returns = 0;
        for _ in 0..blocks {
            let mix_parked = self.mix_parked();
            self.block();
            if mix_parked && !self.mix_parked() {
                returns += 1;
            }
        }
        returns
    }

    fn mix_parked(&self) -> bool {
        self.deck.activity() >> PARKED_SHIFT & 1 == 1
    }

    fn in_place(&self) -> u64 {
        self.deck.prepare_counts().1
    }
}

/// Blocks a deck at `TEMPO` takes over the four separation blocks.
fn whole_track() -> usize {
    (4.0 * growing::BLOCK as f64 / TEMPO / BLOCK as f64) as usize
}

#[test]
fn the_stems_edge_starts_nothing_in_place() {
    let on_time: fn(usize) -> usize = |_| 0;
    // Every other set comes a block after its landing (a preparer slower
    // than the lead it was measured for).
    let every_other: fn(usize) -> usize = |i| usize::from(i % 2 == 0);
    for fine in [false, true] {
        for (late, name) in [(on_time, "on time"), (every_other, "every other late")] {
            let what = format!("fine {fine}, sets {name}");
            let mut edge = Edge::new(fine, 3, late, 2_048);
            let returns = edge.run(whole_track() - 40);
            assert_eq!(edge.in_place(), 0, "{what}: layers started in place");
            assert_eq!(edge.starts, 0, "{what}: start work on the deck's thread");
            assert!(
                returns >= 2,
                "{what}: the mix came back at the stems' edge {returns} times"
            );
            assert!(
                edge.deck.prepare_counts().0 >= 4,
                "{what}: returns landed on prepared sets"
            );
        }
    }
}

#[test]
fn stems_heard_too_briefly_give_their_set_back() {
    for fine in [false, true] {
        let what = format!("fine {fine}");
        // Each block published so late that its stems are there around the
        // playhead for some 25 blocks only, fewer than the set takes (a
        // lead of 32): they run out before it lands. The next block's stems
        // come some 240 blocks later.
        let behind = growing::BLOCK - 12_000;
        let mut edge = Edge::new(fine, 32, |_| 0, behind);
        let (mut held, mut longest) = (0, 0);
        for _ in 0..whole_track() - 40 {
            edge.block();
            held = if edge.out { held + 1 } else { 0 };
            longest = longest.max(held);
        }
        assert_eq!(edge.in_place(), 0, "{what}: layers started in place");
        assert_eq!(edge.starts, 0, "{what}: start work on the deck's thread");
        assert!(
            longest < 64,
            "{what}: a return nobody needs any more held the one set {longest} blocks"
        );
    }
}
