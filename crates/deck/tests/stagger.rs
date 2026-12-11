//! Light keylock's stagger across the decks of one engine
//! (`fades_stretch::StaggerGroup`): every stretcher does its heavy step
//! (a spectrum) once per interval, at the point of the interval it holds.
//! Four stem decks served by one preparer (one set goes round, as in the
//! engine) are measured here: which points their stretchers hold, after
//! starts, jumps and the returns of live stems at the separation's edge.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

use fades_deck::activity::PARKED_SHIFT;
use fades_deck::growing::{self, GrowingStems, StemBlock};
use fades_deck::prepare::Preparer;
use fades_deck::{Command, Deck, StaggerGroup, Stems, Track};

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
const TEMPO: f64 = 1.04;
const POINTS: u32 = 32;
const FREQS: [f32; 4] = [110.0, 330.0, 880.0, 2500.0];

fn sine(freq: f32, level: f32, from: usize, to: usize) -> Vec<f32> {
    (from..to)
        .flat_map(|i| {
            let v = (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin() * level;
            [v, 0.8 * v]
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum Source {
    /// Stems separated beforehand.
    Stems,
    /// Live stems: the separation publishes a block once the playhead is
    /// `behind` frames into it, so the stems run out at every block's edge
    /// (the mix comes back) and return a little later.
    Live { behind: usize },
}

/// Decks of one engine: one stagger group, one preparer answering between
/// blocks (one set goes round, the decks asked in turn).
struct Rig {
    decks: Vec<Deck>,
    group: Arc<StaggerGroup>,
    growing: Vec<Option<Arc<GrowingStems>>>,
    preparer: Preparer,
    out: bool,
    next: usize,
    source: Source,
    /// Allocations in the decks' own calls (the audio thread's).
    allocations: usize,
}

impl Rig {
    fn new(source: Source, decks: usize, seconds: usize) -> Self {
        let group = StaggerGroup::new();
        let frames = RATE as usize * seconds;
        let mut growing = Vec::new();
        let decks = (0..decks)
            .map(|d| {
                let mut deck = Deck::with_stems(RATE);
                deck.stagger_keylock(Some(&group));
                deck.prepare_starts(true);
                match source {
                    Source::Stems => {
                        let stem =
                            |k: usize| Track::from_stereo(RATE, sine(FREQS[k], 0.2, 0, frames));
                        deck.handle(Command::LoadStems(Arc::new(Stems(std::array::from_fn(
                            stem,
                        )))));
                        growing.push(None);
                    }
                    Source::Live { .. } => {
                        let blocks = frames.div_ceil(growing::BLOCK);
                        let mix = sine(220.0, 0.4, 0, blocks * growing::BLOCK);
                        let mix = Arc::new(Track::from_stereo(RATE, mix));
                        deck.handle(Command::Load(Arc::clone(&mix)));
                        growing.push(Some(Arc::new(GrowingStems::new(mix))));
                    }
                }
                deck.handle(Command::SetTempo(TEMPO));
                deck.handle(Command::SetKeylock(true));
                // Each deck elsewhere in its track, so their edges differ.
                deck.handle(Command::Seek {
                    seconds: 0.2 + 0.37 * d as f64,
                });
                deck
            })
            .collect();
        Self {
            decks,
            group,
            growing,
            preparer: Preparer::new(RATE),
            out: false,
            next: 0,
            source,
            allocations: 0,
        }
    }

    /// One block: the clock, every deck (each timed, in ns), the
    /// separation, then what the engine does between blocks.
    fn block(&mut self, times: &mut [f64]) {
        let mut out = [0.0f32; 2 * BLOCK];
        self.decks[0].advance_keylock_clock(BLOCK);
        for (deck, time) in self.decks.iter_mut().zip(times.iter_mut()) {
            let before = allocations();
            let t = Instant::now();
            deck.process(&mut out);
            *time = t.elapsed().as_nanos() as f64;
            self.allocations += allocations() - before;
        }
        self.separate();
        self.shuttle();
    }

    fn run(&mut self, blocks: usize) {
        let mut times = vec![0.0; self.decks.len()];
        for _ in 0..blocks {
            self.block(&mut times);
        }
    }

    fn separate(&self) {
        let Source::Live { behind } = self.source else {
            return;
        };
        for (deck, g) in self.decks.iter().zip(&self.growing) {
            let Some(g) = g else { continue };
            let at = (deck.state().position_s * f64::from(RATE)) as usize;
            for b in 0..g.blocks() {
                let range = g.block_frames(b);
                if !g.is_ready(b) && at >= range.start + behind {
                    let stems = std::array::from_fn(|k| {
                        sine(FREQS[k], 0.1, range.start, range.end).into_boxed_slice()
                    });
                    assert!(g.publish(b, Arc::new(StemBlock::new(stems))));
                }
            }
        }
    }

    /// The engine's `shuttle` in line: sets given back, then the next
    /// deck's request if the set is spare, answered and offered at once.
    fn shuttle(&mut self) {
        loop {
            for deck in &mut self.decks {
                loop {
                    let before = allocations();
                    let set = deck.take_given_back();
                    self.allocations += allocations() - before;
                    let Some(set) = set else { break };
                    self.preparer.give_back(set);
                    self.out = false;
                }
            }
            if self.out {
                return;
            }
            let n = self.decks.len();
            let Some((slot, request)) = (0..n).find_map(|i| {
                let slot = (self.next + i) % n;
                self.decks[slot].take_request(|_, _| 1).map(|r| (slot, r))
            }) else {
                return;
            };
            self.next = (slot + 1) % n;
            self.out = true;
            match self.preparer.prepare(request) {
                Some(set) => {
                    let before = allocations();
                    self.decks[slot].offer(set);
                    self.allocations += allocations() - before;
                }
                None => self.out = false,
            }
        }
    }

    fn play(&mut self, d: usize) {
        self.decks[d].handle(Command::Play);
    }

    fn grow(&mut self, d: usize) {
        if let Some(g) = &self.growing[d] {
            self.decks[d].handle(Command::Grow(Arc::clone(g)));
        }
    }

    /// The points held by deck `d`'s stretchers.
    fn points(&self, d: usize) -> Vec<u32> {
        self.decks[d]
            .stagger_points()
            .into_iter()
            .flatten()
            .collect()
    }
}

/// Distance round the grid between two points.
fn apart(a: u32, b: u32) -> u32 {
    let d = a.abs_diff(b);
    d.min(POINTS - d)
}

/// The closest two of `points`.
fn closest(points: &[u32]) -> u32 {
    let mut min = POINTS;
    for (i, &a) in points.iter().enumerate() {
        for &b in &points[i + 1..] {
            min = min.min(apart(a, b));
        }
    }
    min
}

/// The cost of a Light stretcher's block of `BLOCK` frames: without its
/// heavy step, and of the heavy step alone (ns, medians).
fn step_costs() -> (f64, f64) {
    let mut s = fades_stretch::Stretcher::new(RATE);
    let input = sine(440.0, 0.3, 0, 200_000);
    s.prime(&input[..2 * s.input_latency()], 1.0);
    let mut read = s.input_latency();
    let mut out = vec![0.0f32; 2 * BLOCK];
    let mut times = Vec::new();
    for _ in 0..600 {
        let t = Instant::now();
        s.process(&input[2 * read..2 * (read + BLOCK)], &mut out);
        times.push(t.elapsed().as_nanos() as f64);
        read += BLOCK;
    }
    times.sort_by(f64::total_cmp);
    // About one block in 5.6 does the step.
    let light = times[times.len() / 3];
    let heavy = times[times.len() - times.len() / 12];
    (light, heavy - light)
}

/// What a scripted session of four decks did, block by block from `from`:
/// each deck's time (ns), the closest two points its heard stretchers
/// hold, and the points held in the group.
struct Session {
    times: Vec<Vec<f64>>,
    closest: Vec<Vec<u32>>,
    claims: Vec<u32>,
}

/// Four stem decks on Light started one after the other on prepared sets
/// (live stems grow in a little later), with a jump of one deck every 97
/// blocks if `jumps`. `check` sees the rig after every block.
fn session(
    source: Source,
    jumps: bool,
    blocks: usize,
    from: usize,
    mut check: impl FnMut(&Rig, usize),
) -> Session {
    const DECKS: usize = 4;
    let mut rig = Rig::new(source, DECKS, blocks * BLOCK / RATE as usize + 3);
    rig.run(4);
    let mut s = Session {
        times: vec![Vec::new(); DECKS],
        closest: vec![Vec::new(); DECKS],
        claims: Vec::new(),
    };
    let mut times = [0.0; DECKS];
    for b in 0..blocks {
        for d in 0..DECKS {
            if b == 4 + 53 * d {
                rig.play(d);
            }
            if b == 30 + 53 * d {
                rig.grow(d);
            }
            if jumps && b > 400 && b % 97 == 0 && b / 97 % DECKS == d {
                let at = rig.decks[d].state().position_s;
                rig.decks[d].handle(Command::Seek {
                    seconds: (at - 0.5).max(0.1),
                });
            }
        }
        rig.block(&mut times);
        check(&rig, b);
        if b >= from {
            for (d, &t) in times.iter().enumerate() {
                s.times[d].push(t);
                s.closest[d].push(closest(&rig.points(d)));
            }
            s.claims.push(rig.group.claims());
        }
    }
    s
}

/// Deck `d`'s layers heard (playing, not parked), as bits.
fn heard(rig: &Rig, d: usize) -> u8 {
    let deck = &rig.decks[d];
    let layers = if !deck.is_playing() {
        0
    } else if deck.activity() & fades_deck::activity::GROWING != 0 {
        5
    } else if rig.growing[d].is_some() {
        1
    } else {
        4
    };
    let parked = (deck.activity() >> PARKED_SHIFT) as u8;
    ((1u8 << layers) - 1) & !parked
}

/// The rule, after every block of every session: a heard stretcher holds a
/// point and nothing else does (but a set on its way to a deck), and the
/// points a deck's heard stretchers hold are at least a block apart.
fn check_rule(source: Source, jumps: bool) {
    let what = format!("{source:?}, jumps {jumps}");
    let mut allocations = 0;
    session(source, jumps, 1_500, 0, |rig, b| {
        allocations = rig.allocations;
        let mut held = 0;
        for d in 0..rig.decks.len() {
            let points = rig.decks[d].stagger_points();
            let heard = heard(rig, d);
            for (l, p) in points.iter().enumerate() {
                if heard & (1 << l) != 0 {
                    assert!(
                        p.is_some(),
                        "{what}, block {b}: deck {d} layer {l} heard, no point"
                    );
                }
            }
            held += points.iter().flatten().count() as u32;
            // Four points a block apart or more (270 frames); five (a
            // growing deck's mix and stems both heard, for a moment) 6 or 7
            // points apart, give or take where a work really falls.
            let mine: Vec<u32> = points.iter().flatten().copied().collect();
            let apart = if mine.len() > 4 { 5 } else { 6 };
            assert!(
                closest(&mine) >= apart,
                "{what}, block {b}: deck {d} holds {points:?}"
            );
        }
        if rig.out {
            assert!(rig.group.claims() <= held + 5, "{what}, block {b}");
        } else {
            assert_eq!(
                rig.group.claims(),
                held,
                "{what}, block {b}: points held by nobody heard"
            );
        }
    });
    assert_eq!(allocations, 0, "{what}: allocations on the audio thread");
}

#[test]
fn a_decks_stems_hold_points_apart_from_its_start() {
    check_rule(Source::Stems, false);
}

#[test]
fn live_stems_returning_at_the_edge_spread_again() {
    check_rule(Source::Live { behind: 2_048 }, false);
}

#[test]
fn jumps_spread_again() {
    check_rule(Source::Live { behind: 2_048 }, true);
}

/// A parked layer gives its point back; raised again, it takes one apart
/// from the others.
#[test]
fn a_parked_stem_gives_its_point_back() {
    let mut rig = Rig::new(Source::Stems, 1, 6);
    rig.run(4);
    rig.play(0);
    rig.run(40);
    assert_eq!(rig.group.claims(), 4);
    rig.decks[0].set_silent_stems([false, true, true, false]);
    rig.run(10);
    let points = rig.decks[0].stagger_points();
    assert_eq!((points[1], points[2]), (None, None), "{points:?}");
    assert_eq!(rig.group.claims(), 2);
    rig.decks[0].set_silent_stems([false; 4]);
    rig.run(10);
    assert_eq!(rig.group.claims(), 4);
    assert!(closest(&rig.points(0)) >= 6, "{:?}", rig.points(0));
}

/// Without a preparer every start is made in place, on the audio thread:
/// the points are picked there too, apart, without allocating.
#[test]
fn starts_in_place_spread_too() {
    let mut rig = Rig::new(Source::Stems, 1, 8);
    rig.decks[0].prepare_starts(false);
    rig.run(4);
    rig.play(0);
    rig.run(20);
    let mut times = [0.0];
    rig.allocations = 0;
    for round in 0..6 {
        let before = allocations();
        rig.decks[0].handle(Command::Seek {
            seconds: 1.0 + 0.3 * f64::from(round),
        });
        rig.allocations += allocations() - before;
        for _ in 0..12 {
            rig.block(&mut times);
        }
        assert_eq!(rig.group.claims(), 4);
        assert!(closest(&rig.points(0)) >= 6, "{:?}", rig.points(0));
        rig.decks[0].set_silent_stems([round % 2 == 0, false, true, false]);
        for _ in 0..12 {
            rig.block(&mut times);
        }
        rig.decks[0].set_silent_stems([false; 4]);
        for _ in 0..12 {
            rig.block(&mut times);
        }
        assert_eq!(rig.group.claims(), 4);
        assert!(closest(&rig.points(0)) >= 6, "{:?}", rig.points(0));
    }
    assert_eq!(rig.allocations, 0, "allocations on the audio thread");
}

/// Per deck and all decks together: the time of a block (fastest of
/// three runs of the same session: the decks render the same bits each
/// time, so the slower runs only add the machine's noise), the heavy
/// steps in it (in units of a measured step) and how close the points of
/// a deck's stretchers are.
fn report(name: &str, runs: &[Session], (light, heavy): (f64, f64)) {
    let decks = runs[0].times.len();
    let blocks = runs[0].times[0].len();
    let pct = |v: &[f64], q: f64| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        v[((v.len() as f64 * q) as usize).min(v.len() - 1)] / 1e3
    };
    let stats = |v: &[f64]| format!("{:.0}/{:.0}/{:.0}", pct(v, 0.5), pct(v, 0.99), pct(v, 1.0));
    println!("== {name} ({blocks} blocks; us median/p99/max)");
    let mut steps_all = vec![0usize; blocks];
    let mut sums = vec![0.0; blocks];
    for d in 0..decks {
        let times: Vec<f64> = (0..blocks)
            .map(|b| runs.iter().map(|r| r.times[d][b]).fold(f64::MAX, f64::min))
            .collect();
        let mut hist = [0usize; 6];
        for (b, &t) in times.iter().enumerate() {
            // The deck's own floor around this block (an interval and more
            // either side: its layers change seldom), without heavy steps.
            let around = &times[b.saturating_sub(12)..(b + 13).min(blocks)];
            let base = around.iter().copied().fold(f64::MAX, f64::min);
            let n = ((t - base) / heavy).round().clamp(0.0, 5.0) as usize;
            hist[n] += 1;
            steps_all[b] += n;
            sums[b] += t;
        }
        let mut close = [0usize; 4];
        for &c in &runs[0].closest[d] {
            close[match c {
                0 => 0,
                1..=2 => 1,
                3..=5 => 2,
                _ => 3,
            }] += 1;
        }
        println!(
            "deck {d}: {}; heavy steps per block 0..5 {hist:?}; closest points 0/1-2/3-5/6+ {close:?}",
            stats(&times)
        );
    }
    let mut hist_all = [0usize; 10];
    for &n in &steps_all {
        hist_all[n.min(9)] += 1;
    }
    println!(
        "4 decks: {}; heavy steps per block 0..9 {hist_all:?}; points held max {}; light block {:.1} us, heavy step {:.0} us",
        stats(&sums),
        runs[0].claims.iter().max().copied().unwrap_or(0),
        light / 1e3,
        heavy / 1e3
    );
}

/// Four stem decks on Light, stems separated beforehand or live (the mix
/// and the stems taking turns at every edge), with and without jumps. Run
/// alone, niced: `nice -n 19 cargo test --release -p fades-deck --test
/// stagger -- --ignored --nocapture bench_stagger`.
#[test]
#[ignore = "a measurement, not a check"]
fn bench_stagger() {
    let costs = step_costs();
    for (source, jumps) in [
        (Source::Stems, false),
        (Source::Live { behind: 2_048 }, false),
        (Source::Live { behind: 2_048 }, true),
    ] {
        let runs: Vec<Session> = (0..3)
            .map(|_| session(source, jumps, 4_000, 400, |_, _| {}))
            .collect();
        report(&format!("{source:?}, jumps {jumps}"), &runs, costs);
    }
}
