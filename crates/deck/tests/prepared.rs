//! Keylock starts prepared off the audio thread (`fades_deck::prepare`): a
//! deck a preparer serves does no start work (primes, resets, Fine's first
//! output, Light's seeks) in its commands and its render, lands jumps
//! exactly `lead` blocks after them, and sounds as the same start made in
//! place at that block. Without a preparer, the deck does that work itself
//! (the baseline these tests also record).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use fades_deck::growing::{self, GrowingStems, GrowingTrack, StemBlock};
use fades_deck::handover::HANDED_OVER;
use fades_deck::prepare::{Preparer, Request};
use fades_deck::{Command, Deck, Keylock, KeylockEngine, Material, STEMS, Stems, Track};
use fades_stretch::work;

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

#[allow(unsafe_code)] // A global allocator is unsafe by its trait: it only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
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

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn tone(k: usize) -> Track {
    let freq = [110.0, 330.0, 880.0, 2500.0][k];
    let samples = (0..RATE as usize * 12)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let v = (t * freq * std::f32::consts::TAU).sin() * 0.4;
            [v, 0.8 * v]
        })
        .collect();
    Track::from_stereo(RATE, samples)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Serve {
    /// No preparer: every start in place (today's deck).
    None,
    /// An inline preparer answers between blocks.
    Inline,
    /// The requests are taken but never answered: every start falls back
    /// to in place, at the block and place a prepared one would land.
    Withheld,
    /// The next request is not answered (its set comes too late), those
    /// after it in line.
    LateOnce,
}

/// A deck and what serves it, counting the start work and the allocations
/// of the deck's own calls (the preparer's are not the audio thread's).
struct Rig {
    deck: Deck,
    preparer: Preparer,
    serve: Serve,
    lead: usize,
    starts: u64,
    allocations: usize,
}

impl Rig {
    fn new(stems: bool, fine: bool, serve: Serve, lead: usize) -> Self {
        let mut deck = if stems {
            Deck::with_stems(RATE)
        } else {
            Deck::new(RATE)
        };
        if fine {
            deck.set_keylock_engine(Keylock::Fine(deck.fine_keylock()));
        }
        deck.prepare_starts(serve != Serve::None);
        if stems {
            deck.handle(Command::LoadStems(Arc::new(Stems([
                tone(0),
                tone(1),
                tone(2),
                tone(3),
            ]))));
        } else {
            deck.handle(Command::Load(Arc::new(tone(0))));
        }
        deck.handle(Command::SetTempo(1.04));
        work::take();
        Self {
            deck,
            preparer: Preparer::new(RATE),
            serve,
            lead,
            starts: 0,
            allocations: 0,
        }
    }

    /// Runs `f` on the deck, counting its start work and allocations.
    fn on_deck<T>(&mut self, f: impl FnOnce(&mut Deck) -> T) -> T {
        work::take();
        let before = allocations();
        let out = f(&mut self.deck);
        self.allocations += allocations() - before;
        self.starts += work::take().starts();
        out
    }

    fn handle(&mut self, command: Command) {
        self.on_deck(|deck| {
            deck.handle(command);
        });
    }

    /// One block (all layers mixed), then what the engine does between
    /// blocks.
    fn block(&mut self, out: &mut [f32; 2 * BLOCK]) {
        self.on_deck(|deck| deck.process(out));
        self.between_blocks();
    }

    fn give_back(&mut self) {
        while let Some(set) = self.on_deck(Deck::take_given_back) {
            self.preparer.give_back(set);
        }
    }

    fn between_blocks(&mut self) {
        self.give_back();
        let lead = self.lead;
        let request: Option<Request> = self.on_deck(|deck| deck.take_request(|_, _| lead));
        if let Some(request) = request {
            let set = self.preparer.prepare(request).expect("a spare set");
            match self.serve {
                Serve::Inline => self.on_deck(|deck| deck.offer(set)),
                Serve::LateOnce => {
                    self.serve = Serve::Inline;
                    self.preparer.give_back(set);
                }
                Serve::None | Serve::Withheld => self.preparer.give_back(set),
            }
        }
        self.give_back();
        work::take();
    }

    /// `blocks` blocks, their output in one.
    fn run(&mut self, blocks: usize) -> Vec<f32> {
        let mut all = Vec::new();
        let mut out = [0.0; 2 * BLOCK];
        for _ in 0..blocks {
            self.block(&mut out);
            all.extend_from_slice(&out);
        }
        all
    }

    fn position(&self) -> f64 {
        self.deck.state().position_s
    }
}

const CASES: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

/// A stopped deck cued at 1 s, settled for a few blocks.
fn cued(stems: bool, fine: bool, serve: Serve, lead: usize) -> Rig {
    let mut rig = Rig::new(stems, fine, serve, lead);
    rig.handle(Command::SetKeylock(true));
    rig.handle(Command::Seek { seconds: 1.0 });
    rig.run(4);
    rig
}

#[test]
fn a_stopped_deck_plays_on_a_prepared_start() {
    for (stems, fine) in CASES {
        let mut rig = cued(stems, fine, Serve::Inline, 1);
        rig.handle(Command::Play);
        let out = rig.run(40);
        let what = format!("stems {stems}, fine {fine}");
        assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
        assert_eq!(
            rig.allocations, 0,
            "{what}: allocations on the audio thread"
        );
        let first = &out[..2 * BLOCK];
        assert!(
            first.iter().any(|x| x.abs() > 1e-3),
            "{what}: plays at once"
        );
        assert_eq!(rig.preparer.spare_sets(), 1, "{what}: the set came back");
    }
}

#[test]
fn without_a_preparer_the_deck_starts_in_place() {
    for (stems, fine) in CASES {
        let mut rig = cued(stems, fine, Serve::None, 1);
        rig.handle(Command::Play);
        rig.run(40);
        assert!(rig.starts > 0, "stems {stems}, fine {fine}: the baseline");
    }
}

#[test]
fn a_prepared_play_sounds_as_one_started_in_place() {
    for (stems, fine) in CASES {
        let mut prepared = cued(stems, fine, Serve::Inline, 1);
        let mut in_place = cued(stems, fine, Serve::None, 1);
        prepared.handle(Command::Play);
        in_place.handle(Command::Play);
        let a = prepared.run(200);
        let b = in_place.run(200);
        assert!(
            a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()),
            "stems {stems}, fine {fine}: differs"
        );
    }
}

/// A playing deck seeks to 6 s before block 0 of what this returns.
fn seek_while_playing(stems: bool, fine: bool, serve: Serve, lead: usize) -> (Rig, Vec<f32>) {
    let mut rig = cued(stems, fine, serve, lead);
    rig.handle(Command::Play);
    rig.run(50);
    rig.starts = 0;
    rig.handle(Command::Seek { seconds: 6.0 });
    let out = rig.run(100);
    (rig, out)
}

#[test]
fn a_jump_lands_lead_blocks_later_on_a_prepared_start() {
    for lead in [1, 3] {
        for (stems, fine) in CASES {
            let what = format!("stems {stems}, fine {fine}, lead {lead}");
            let mut rig = cued(stems, fine, Serve::Inline, lead);
            rig.handle(Command::Play);
            rig.run(50);
            rig.starts = 0;
            let jumps = rig.deck.state().jumps;
            rig.handle(Command::Seek { seconds: 6.0 });
            let shown = rig.position();
            // The block of the press, and `lead` more: it lands in the last.
            for _ in 0..lead {
                rig.run(1);
                assert_eq!(rig.deck.state().jumps, jumps, "{what}: landed early");
            }
            rig.run(1);
            assert_eq!(rig.deck.state().jumps, jumps + 1, "{what}: landed");
            let block_s = BLOCK as f64 * 1.04 / f64::from(RATE);
            let landed = rig.position() - block_s;
            let meanwhile = lead as f64 * block_s;
            assert!(
                (landed - (6.0 + meanwhile)).abs() < 1e-9,
                "{what}: at 6 s plus what it played meanwhile ({landed})"
            );
            assert!(
                (shown - 6.0).abs() < 1e-9,
                "{what}: shows where it lands ({shown})"
            );
            rig.run(50);
            assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
            assert_eq!(rig.allocations, 0, "{what}: allocations");
        }
    }
}

#[test]
fn a_prepared_jump_sounds_as_one_started_in_place_at_its_landing() {
    const LEAD: usize = 2;
    for (stems, fine) in CASES {
        let what = format!("stems {stems}, fine {fine}");
        let (_, a) = seek_while_playing(stems, fine, Serve::Inline, LEAD);
        // A deck without a preparer jumps as that one lands, to the place
        // it lands at.
        let mut rig = cued(stems, fine, Serve::None, LEAD);
        rig.handle(Command::Play);
        rig.run(50);
        let mut b = rig.run(LEAD);
        rig.starts = 0;
        let played = (LEAD * BLOCK) as f64 * 1.04 / f64::from(RATE);
        rig.handle(Command::Seek {
            seconds: 6.0 + played,
        });
        b.extend(rig.run(100 - LEAD));
        assert!(rig.starts > 0, "{what}: that one starts in place");
        let worst = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max);
        // Rubber Band keeps a little of what it played across a reset (its
        // classifier's filters), so a Fine start on another stretcher is a
        // hair off one in place (here 6e-5 on 0.4, -76 dB).
        let within = if fine { 1e-3 } else { 1e-5 };
        assert!(worst < within, "{what}: differs by {worst}");
    }
}

#[test]
fn a_jump_into_play_of_a_silent_deck_keeps_its_time() {
    // Sync lines a deck up as it starts with a jump: the deck moves on
    // silently until its set is there, so it lands in time.
    for (stems, fine) in CASES {
        let what = format!("stems {stems}, fine {fine}");
        let mut rig = cued(stems, fine, Serve::Inline, 3);
        rig.handle(Command::Play);
        rig.handle(Command::Seek { seconds: 5.0 });
        let out = rig.run(3);
        assert!(out.iter().all(|&x| x == 0.0), "{what}: silent meanwhile");
        rig.run(1);
        let played = (4 * BLOCK) as f64 * 1.04 / f64::from(RATE);
        assert!(
            (rig.position() - (5.0 + played)).abs() < 1e-9,
            "{what}: in time"
        );
        assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
    }
}

#[test]
fn the_one_spare_set_goes_round() {
    let mut rig = cued(true, true, Serve::Inline, 1);
    rig.handle(Command::Play);
    for i in 0..300 {
        rig.handle(Command::Seek {
            seconds: 2.0 + f64::from(i % 7),
        });
        rig.run(3);
    }
    assert_eq!(rig.starts, 0);
    assert_eq!(rig.preparer.spare_sets(), 1);
    assert_eq!(rig.allocations, 0);
}

#[test]
fn let_go_reverse_off_and_keylock_on_start_on_prepared_sets() {
    let events: [(&str, Vec<Command>, Vec<Command>); 3] = [
        (
            "let-go",
            vec![
                Command::ScratchStart,
                Command::ScratchMove(1.5 * f64::from(RATE)),
            ],
            vec![Command::ScratchEnd],
        ),
        (
            "reverse off",
            vec![Command::Reverse(true)],
            vec![Command::Reverse(false)],
        ),
        (
            "keylock on",
            vec![Command::SetKeylock(false)],
            vec![Command::SetKeylock(true)],
        ),
    ];
    for (name, before, after) in events {
        for (stems, fine) in CASES {
            let what = format!("{name}, stems {stems}, fine {fine}");
            let mut rig = cued(stems, fine, Serve::Inline, 2);
            rig.handle(Command::Play);
            rig.run(30);
            for command in before.clone() {
                rig.handle(command);
            }
            rig.run(30);
            rig.starts = 0;
            for command in after.clone() {
                rig.handle(command);
            }
            let out = rig.run(60);
            assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
            assert_eq!(rig.allocations, 0, "{what}: allocations");
            let gap = out
                .chunks(2 * 64)
                .position(|c| c.iter().all(|x| x.abs() < 1e-4));
            assert_eq!(gap, None, "{what}: a silent stretch");
        }
    }
}

/// `blocks` blocks; the block (counted from 0) each prepared set was taken
/// in.
fn run_taking(rig: &mut Rig, blocks: usize) -> (Vec<f32>, Vec<usize>) {
    let mut all = Vec::new();
    let mut taken = Vec::new();
    let mut out = [0.0; 2 * BLOCK];
    for b in 0..blocks {
        rig.block(&mut out);
        all.extend_from_slice(&out);
        if rig.deck.prepare_state() & HANDED_OVER != 0 {
            taken.push(b);
        }
    }
    (all, taken)
}

/// The longest run of 64 frames under -80 dB in `out`.
fn silent_stretch(out: &[f32]) -> Option<usize> {
    out.chunks(2 * 64)
        .position(|c| c.iter().all(|x| x.abs() < 1e-4))
}

#[test]
fn an_engine_switch_while_playing_lands_on_a_prepared_set() {
    for stems in [false, true] {
        for from in [KeylockEngine::Light, KeylockEngine::Fine] {
            let lead = 2;
            let mut rig = cued(stems, from == KeylockEngine::Fine, Serve::Inline, lead);
            rig.handle(Command::Play);
            rig.run(30);
            // Switch there and back: the deck's holder of Fine engines and
            // the preparer's change places each time.
            for to in [from, other(from)].into_iter().rev() {
                let what = format!("stems {stems}, {from:?} to {to:?}");
                let keylock = match to {
                    KeylockEngine::Fine => Keylock::Fine(rig.deck.fine_keylock()),
                    KeylockEngine::Light => Keylock::Light,
                };
                rig.starts = 0;
                rig.allocations = 0;
                rig.handle_keylock(keylock);
                let (out, taken) = run_taking(&mut rig, 60);
                assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
                assert_eq!(rig.allocations, 0, "{what}: allocations");
                assert_eq!(taken, [lead], "{what}: lands `lead` blocks on");
                assert_eq!(silent_stretch(&out), None, "{what}: a silent stretch");
                assert_eq!(rig.deck.state().keylock_engine, to, "{what}");
                assert!(rig.deck.take_retired_keylock().is_none(), "{what}");
            }
        }
    }
}

fn other(engine: KeylockEngine) -> KeylockEngine {
    match engine {
        KeylockEngine::Light => KeylockEngine::Fine,
        KeylockEngine::Fine => KeylockEngine::Light,
    }
}

#[test]
fn an_engine_switch_whose_set_comes_late_asks_again_and_plays_on_meanwhile() {
    for stems in [false, true] {
        let mut rig = cued(stems, false, Serve::Inline, 2);
        rig.handle(Command::Play);
        rig.run(30);
        rig.serve = Serve::LateOnce;
        rig.starts = 0;
        let fine = Keylock::Fine(rig.deck.fine_keylock());
        rig.handle_keylock(fine);
        let (out, taken) = run_taking(&mut rig, 60);
        assert_eq!(
            rig.starts, 0,
            "stems {stems}: start work on the audio thread"
        );
        assert_eq!(taken.len(), 1, "stems {stems}: taken {taken:?}");
        assert!(
            taken[0] > 2,
            "stems {stems}: the second set lands, {taken:?}"
        );
        assert_eq!(silent_stretch(&out), None, "stems {stems}");
        assert_eq!(rig.deck.state().keylock_engine, KeylockEngine::Fine);
    }
}

#[test]
fn an_engine_switch_falls_back_in_place_and_switches_back() {
    for stems in [false, true] {
        let mut rig = cued(stems, false, Serve::Withheld, 2);
        rig.handle(Command::Play);
        rig.run(30);
        let fine = Keylock::Fine(rig.deck.fine_keylock());
        rig.handle_keylock(fine);
        rig.run(30);
        assert!(rig.starts > 0, "stems {stems}: switched in place");
        assert_eq!(rig.deck.state().keylock_engine, KeylockEngine::Fine);
        rig.handle_keylock(Keylock::Light);
        let out = rig.run(30);
        assert_eq!(silent_stretch(&out), None, "stems {stems}");
        assert!(
            rig.deck.take_retired_keylock().is_some(),
            "stems {stems}: the engines go back to be freed"
        );
    }
}

impl Rig {
    fn handle_keylock(&mut self, keylock: Keylock) {
        self.on_deck(|deck| deck.set_keylock_engine(keylock));
    }
}

/// A stem deck playing, stem 1 silenced for a while, then raised: what
/// plays from the block it is raised in.
fn stem_back(fine: bool, serve: Serve, lead: usize) -> (Rig, Vec<f32>, Vec<usize>) {
    let mut rig = cued(true, fine, serve, lead);
    rig.handle(Command::Play);
    rig.run(30);
    rig.on_deck(|deck| deck.set_silent_stems([false, true, false, false]));
    rig.run(20);
    rig.starts = 0;
    rig.on_deck(|deck| deck.set_silent_stems([false; STEMS]));
    let (out, taken) = run_taking(&mut rig, 60);
    (rig, out, taken)
}

#[test]
fn a_stem_back_from_silence_starts_on_a_prepared_set() {
    for fine in [false, true] {
        for lead in [1, 3] {
            let what = format!("fine {fine}, lead {lead}");
            let (rig, out, taken) = stem_back(fine, Serve::Inline, lead);
            assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
            assert_eq!(rig.allocations, 0, "{what}: allocations");
            assert_eq!(taken, [lead], "{what}: lands `lead` blocks on");
            let (_, fallback, _) = stem_back(fine, Serve::Withheld, lead);
            // The fallback starts it in place in the same block, at the same
            // place: the same sound, bit for bit on Light (Fine a hair off,
            // as for a jump: Rubber Band's history across a reset).
            let worst = out
                .iter()
                .zip(&fallback)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0, f32::max);
            let allowed = if fine { 1e-3 } else { 0.0 };
            assert!(worst <= allowed, "{what}: differs by {worst} from in place");
        }
    }
}

/// A growing deck: a tone track of `blocks` blocks whose four stems, a
/// quarter of it each, are there for the first `ready` blocks.
fn growing_tone(blocks: usize, ready: usize) -> Arc<GrowingStems> {
    let frames = blocks * growing::BLOCK;
    let samples = |level: f32, from: usize, to: usize| -> Vec<f32> {
        (from..to)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * level;
                [v, v]
            })
            .collect()
    };
    let mix = Arc::new(Track::from_stereo(RATE, samples(0.4, 0, frames)));
    let g = Arc::new(GrowingStems::new(mix));
    for b in 0..ready {
        let range = g.block_frames(b);
        let stem = || samples(0.1, range.start, range.end).into_boxed_slice();
        assert!(g.publish(b, Arc::new(StemBlock::new(std::array::from_fn(|_| stem())))));
    }
    g
}

#[test]
fn a_growing_deck_brings_its_layers_back_on_prepared_sets() {
    for fine in [false, true] {
        let what = format!("fine {fine}");
        let g = growing_tone(3, 2);
        let mut rig = Rig::new(true, fine, Serve::Inline, 2);
        rig.handle(Command::Load(Arc::clone(g.mix_arc())));
        rig.handle(Command::SetTempo(1.04));
        rig.handle(Command::SetKeylock(true));
        // Close to where the stems run out: they take over, then the mix
        // comes back before the edge.
        let edge = (2 * growing::BLOCK) as f64 / f64::from(RATE);
        rig.handle(Command::Seek {
            seconds: edge - 0.8,
        });
        rig.run(4);
        rig.handle(Command::Play);
        rig.run(20);
        rig.starts = 0;
        rig.allocations = 0;
        // Grow: the stems arrive on the playing track.
        rig.handle(Command::Grow(Arc::clone(&g)));
        let out = rig.run(300);
        assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
        assert_eq!(rig.allocations, 0, "{what}: allocations");
        assert_eq!(silent_stretch(&out), None, "{what}: a silent stretch");
        assert_eq!(
            rig.deck.activity() & fades_deck::activity::GROWING,
            fades_deck::activity::GROWING
        );
        let parked = rig.deck.activity() >> fades_deck::activity::PARKED_SHIFT & 0x1f;
        assert_eq!(parked, 0b11110, "{what}: the mix plays alone at the edge");
    }
}

#[test]
fn a_set_asked_for_by_another_deck_is_never_taken() {
    // A sample deck replaced while its player's set was on its way: the new
    // player loads the same cell and asks the same start; the old player's
    // set, late, must not reach it.
    let track = Arc::new(tone(0));
    let mut decks = [Deck::new(RATE), Deck::new(RATE)];
    let mut out = [0.0; 2 * BLOCK];
    for deck in &mut decks {
        deck.prepare_starts(true);
        deck.handle(Command::Load(Arc::clone(&track)));
        deck.handle(Command::SetTempo(1.04));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::Seek { seconds: 1.0 });
        deck.process(&mut out);
    }
    let [old, new] = &mut decks;
    let mut preparer = Preparer::new(RATE);
    let stale = old.take_request(|_, _| 1).expect("the old deck asks");
    let own = new.take_request(|_, _| 1).expect("the new deck asks");
    let stale = preparer.prepare(stale).expect("the spare set");
    new.offer(stale);
    assert_eq!(new.prepare_counts(), (0, 0), "the other deck's set taken");
    let back = new.take_given_back().expect("given back");
    preparer.give_back(back);
    let own = preparer.prepare(own).expect("the spare set");
    new.offer(own);
    assert_eq!(new.prepare_counts(), (1, 0), "its own set taken");
}

/// A scratch of `blocks` blocks, then let go.
fn scratch(rig: &mut Rig, blocks: usize) -> Vec<f32> {
    let mut out = Vec::new();
    rig.handle(Command::ScratchStart);
    for _ in 0..blocks {
        rig.handle(Command::ScratchMove(0.008));
        out.extend(rig.run(1));
    }
    rig.handle(Command::ScratchEnd);
    out
}

/// The tempo goes from `from` by `times` a block, over `blocks` blocks.
fn ramp(rig: &mut Rig, from: f64, times: f64, blocks: i32) -> Vec<f32> {
    let mut out = Vec::new();
    for i in 0..blocks {
        rig.handle(Command::SetTempo(from * times.powi(i)));
        out.extend(rig.run(1));
    }
    out
}

/// What is done to a deck, and what it plays meanwhile.
type Gesture = fn(&mut Rig) -> Vec<f32>;

#[test]
fn a_deck_being_heard_never_starts_its_keylock_in_its_render() {
    let gestures: [(&str, bool, Gesture); 6] = [
        ("a stopped deck scratched", false, |r| scratch(r, 20)),
        ("a scratch let go", true, |r| scratch(r, 20)),
        ("a scratch let go, the tempo rising", true, |r| {
            scratch(r, 20);
            ramp(r, 0.6, 1.03, 18)
        }),
        ("the tempo out of keylock's range and back", true, |r| {
            let mut out = ramp(r, 1.0, 0.9, 14);
            out.extend(ramp(r, 0.25, 1.1, 15));
            out
        }),
        ("a jump, the tempo rising", true, |r| {
            r.handle(Command::Seek { seconds: 5.0 });
            ramp(r, 0.8, 1.03, 8)
        }),
        ("jump after jump, the tempo rising", true, |r| {
            let mut out = Vec::new();
            for k in 0..6 {
                r.handle(Command::Seek {
                    seconds: 3.0 + f64::from(k),
                });
                out.extend(ramp(r, 0.8 + 0.05 * f64::from(k), 1.015, 3));
            }
            out
        }),
    ];
    for (name, playing, gesture) in gestures {
        for (stems, fine) in CASES {
            for lead in [1, 2, 4] {
                let what = format!("{name}, stems {stems}, fine {fine}, lead {lead}");
                let mut rig = cued(stems, fine, Serve::Inline, lead);
                if playing {
                    rig.handle(Command::Play);
                }
                let steady = rig.run(60);
                (rig.starts, rig.allocations) = (0, 0);
                let (taken, in_place) = rig.deck.prepare_counts();
                let mut out = gesture(&mut rig);
                out.extend(rig.run(60));
                let counts = rig.deck.prepare_counts();
                assert_eq!(rig.starts, 0, "{what}: start work on the audio thread");
                assert_eq!(counts.1, in_place, "{what}: a start in place");
                assert_eq!(rig.allocations, 0, "{what}: allocations");
                assert!(counts.0 > taken, "{what}: keylock is back");
                if !playing {
                    continue;
                }
                assert_eq!(silent_stretch(&out), None, "{what}: a silent stretch");
                if !stems {
                    // One tone, played at up to 1.1 times its speed. Fine
                    // takes a small step of its own where the tempo goes
                    // below 0.7 and the key starts to follow it.
                    let left = |x: &[f32]| x.iter().step_by(2).copied().collect::<Vec<_>>();
                    let step = |x: &[f32]| fades_dsp::click::max_step(&left(x));
                    let (most, usual) = (step(&out), step(&steady));
                    let times = if fine && name.contains("range") {
                        8.0
                    } else {
                        1.6
                    };
                    assert!(most < times * usual, "{what}: a click, {most} over {usual}");
                }
            }
        }
    }
}

#[test]
fn a_deck_whose_preparer_is_gone_gets_its_keylock_back_in_place() {
    for (stems, fine) in CASES {
        let what = format!("stems {stems}, fine {fine}");
        let mut rig = cued(stems, fine, Serve::Withheld, 2);
        rig.handle(Command::Play);
        rig.run(40);
        rig.starts = 0;
        let mut out = scratch(&mut rig, 20);
        out.extend(rig.run(6));
        assert_eq!(rig.starts, 0, "{what}: it waits for its set first");
        out.extend(rig.run(200));
        assert!(rig.starts > 0, "{what}: it starts in place in the end");
        assert_eq!(silent_stretch(&out), None, "{what}: a silent stretch");
    }
}

#[test]
fn a_tempo_that_drifts_on_does_not_keep_keylock_away() {
    for (stems, fine) in CASES {
        let what = format!("stems {stems}, fine {fine}");
        let mut rig = cued(stems, fine, Serve::Inline, 4);
        rig.handle(Command::Play);
        rig.run(40);
        let before = rig.deck.prepare_counts();
        rig.handle(Command::SetTempo(0.6));
        scratch(&mut rig, 20);
        // Every set comes about 3 % off the tempo it was started at. (The
        // last one is made in place: that is the way out.)
        let mut blocks = 0;
        while rig.deck.prepare_counts() == before && blocks < 250 {
            ramp(&mut rig, 0.6 * 1.007f64.powi(blocks), 1.0, 1);
            blocks += 1;
        }
        assert!(blocks < 250, "{what}: no keylock after {blocks} blocks");
    }
}

#[test]
fn a_jump_out_of_keylocks_range_lands_at_once_and_starts_nothing() {
    for (stems, fine) in CASES {
        let what = format!("stems {stems}, fine {fine}");
        let mut rig = cued(stems, fine, Serve::Inline, 4);
        rig.handle(Command::SetTempo(0.2));
        rig.handle(Command::Play);
        rig.run(40);
        rig.starts = 0;
        let jumps = rig.deck.state().jumps;
        rig.handle(Command::Seek { seconds: 5.0 });
        rig.run(2);
        assert_ne!(
            rig.deck.state().jumps,
            jumps,
            "{what}: it waits for nothing"
        );
        rig.run(150);
        assert_eq!(rig.starts, 0, "{what}: start work");
        let (taken, _) = rig.deck.prepare_counts();
        rig.handle(Command::SetTempo(1.0));
        rig.run(40);
        assert_eq!(rig.starts, 0, "{what}: start work, back in range");
        assert!(
            rig.deck.prepare_counts().0 > taken,
            "{what}: keylock is back"
        );
    }
}

/// The tone, still a decoding track although every block is there.
fn decoding(track: &Track) -> Arc<GrowingTrack> {
    let p = GrowingTrack::new(track.sample_rate(), track.frames(), 1);
    for b in 0..p.blocks() {
        let frames = p.block_frames(b);
        let block = track.samples()[2 * frames.start..2 * frames.end].into();
        assert!(p.publish(b, vec![block].into()));
    }
    Arc::new(p)
}

/// The last block of the decoding comes in between the asking and the
/// landing: it is the same audio, so what was prepared still serves.
#[test]
fn a_track_decoded_meanwhile_keeps_the_start_prepared_for_it() {
    for fine in [false, true] {
        let run = |completes: bool| {
            let track = Arc::new(tone(0));
            let partial = decoding(&track);
            let mut rig = cued(false, fine, Serve::Inline, 2);
            rig.handle(Command::LoadPartial(Arc::clone(&partial)));
            rig.handle(Command::Play);
            rig.run(40);
            rig.handle(Command::Seek { seconds: 5.0 });
            let mut out = rig.run(1);
            rig.starts = 0;
            if completes {
                let old = rig.deck.handle(Command::Complete {
                    id: partial.id(),
                    material: Material::Track(track),
                });
                assert!(matches!(old, Some(Material::Partial(_))));
            }
            out.extend(rig.run(60));
            assert_eq!(rig.starts, 0, "fine {fine}, completes {completes}");
            out
        };
        assert!(run(true) == run(false), "fine {fine}: it sounds the same");
    }
}
