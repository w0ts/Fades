//! The deck and dn2d's follower together, frame by frame, against dn2d's
//! fake DN2 (`dn2d::fake_sync`, whose sequencer clicks on every quarter
//! note): Fades' `Dn2Deck` reads the ring the fake fills and tells dn2d's
//! `Follow` where the master clock is, through dn2d's own sync memory. One
//! sample clock for all (48 kHz), no threads, no USB.
//!
//! What a steady box must never do: stop (state 2) or start its pattern
//! again because Fades' ring ran dry for a moment or its clock moved a
//! little or by whole bars.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dn2d::fake_sync::{CLICK, FakeSync};
use dn2d::follow::{Allow, Follow};
use dn2d::hostsync::{Segment as DnSegment, SyncShm as DnSync};
use fades_dn2::follow::{Report, Segment, SyncSink};
use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_engine::FilterModel;
use fades_engine::dn2_deck::Dn2Deck;
use fades_mixer::stem_strip::StemStrip;

/// Ring frames per USB transfer (24 blocks of 7).
const TRANSFER: usize = 168;
const BLOCKS: usize = 24;
const BLOCK: usize = 256;
const RATE: f64 = 48_000.0;
const BPM: f64 = 120.0;
/// The DN2's state when it was told to stop.
const STOPPED: u8 = 2;

static N: AtomicUsize = AtomicUsize::new(0);

/// The ring as the deck reads it: frames delivered so far.
#[derive(Default)]
struct Ring {
    frames: VecDeque<f32>,
    /// Index of the first frame still kept.
    base: u64,
    written: u64,
}

struct Reader(Arc<Mutex<Ring>>, u64);

impl FrameSource for Reader {
    fn available(&self) -> u64 {
        self.0.lock().unwrap().written - self.1
    }
    fn position(&self) -> u64 {
        self.1
    }
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let mut ring = self.0.lock().unwrap();
        let n = ((ring.written - self.1) as usize)
            .min(max)
            .min(out.len() / CHANNELS);
        let from = (self.1 - ring.base) as usize * CHANNELS;
        for (o, x) in out[..n * CHANNELS]
            .iter_mut()
            .zip(ring.frames.range(from..))
        {
            *o = *x;
        }
        self.1 += n as u64;
        let drop_to = (self.1 - ring.base) as usize * CHANNELS;
        ring.frames.drain(..drop_to);
        ring.base = self.1;
        n
    }
    fn skip(&mut self, frames: u64) -> u64 {
        let n = frames.min(self.available());
        let mut ring = self.0.lock().unwrap();
        self.1 += n;
        let drop_to = (self.1 - ring.base) as usize * CHANNELS;
        ring.frames.drain(..drop_to);
        ring.base = self.1;
        n
    }
}

/// The deck's sink: dn2d's sync memory, and a copy for the checks.
struct Tee(Arc<DnSync>, Arc<Mutex<Vec<Segment>>>);

impl SyncSink for Tee {
    fn push(&self, s: &Segment) {
        self.0.push(&DnSegment {
            frame: s.frame,
            beats: s.beats,
            beats_per_frame: s.beats_per_frame,
            tempo120: s.tempo120,
            run: s.run,
            start_beat: s.start_beat,
            bar_beats: s.bar_beats,
        });
        self.1.lock().unwrap().push(*s);
    }
    fn report(&self) -> Report {
        Report::default()
    }
}

/// What happens to the box's frames on their way to the ring.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Through,
    /// Lost on USB: never in the ring; dn2d hears of it.
    Lost,
    /// dn2d stalls (IN and OUT): delivered all at once afterwards.
    Held,
}

struct Bench {
    shm: Arc<DnSync>,
    follow: Follow,
    dn2: FakeSync,
    made: Vec<f32>,
    ring: Arc<Mutex<Ring>>,
    newest: u64,
    deck: Dn2Deck,
    strip: StemStrip,
    out: Vec<f32>,
    segments: Arc<Mutex<Vec<Segment>>>,
    /// Real time (the DN2's frames made) and the output's frames.
    now: u64,
    played: u64,
    /// The master clock's beat at the next block.
    beat: f64,
    clicks: Vec<u64>,
    /// Periods the DN2 spent stopped by the host.
    stopped: u64,
    lost: u64,
    held: Vec<f32>,
    /// A step of the master clock at the next block.
    jump: f64,
    /// The master clock's beat at each click heard in the deck's output.
    heard: Vec<f64>,
}

impl Bench {
    fn new() -> Self {
        let name = format!(
            "/fb{}.{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        let shm = Arc::new(DnSync::create(&name).expect("the sync memory"));
        let follow = Follow::new(&shm, Allow::Song);
        let ring = Arc::new(Mutex::new(Ring::default()));
        let segments = Arc::new(Mutex::new(Vec::new()));
        let sink = Tee(Arc::clone(&shm), Arc::clone(&segments));
        let deck = Dn2Deck::new(
            Box::new(Reader(Arc::clone(&ring), 0)),
            Some(Box::new(sink)),
            RATE,
            BLOCK,
            4096,
            1,
        );
        let mut b = Self {
            shm,
            follow,
            dn2: FakeSync::new(16),
            made: Vec::new(),
            ring,
            newest: 0,
            deck,
            strip: StemStrip::new(RATE),
            out: vec![0.0; 2 * BLOCK],
            segments,
            now: 0,
            played: 0,
            beat: 0.0,
            clicks: Vec::new(),
            stopped: 0,
            lost: 0,
            held: Vec::new(),
            jump: 0.0,
            heard: Vec::new(),
        };
        (0..4).for_each(|_| b.send());
        b
    }

    /// One OUT transfer to the DN2.
    fn send(&mut self) {
        self.follow.take(&self.shm);
        for _ in 0..BLOCKS {
            let mut p = [0; 28];
            let mark = self.follow.block(self.newest, &mut p);
            self.dn2.feed(mark, p);
        }
    }

    fn deliver(&mut self, frames: &[f32]) {
        let mut ring = self.ring.lock().unwrap();
        for f in frames.as_chunks::<CHANNELS>().0 {
            if !self.follow.pulse(self.newest, f) && f[0] == CLICK {
                self.clicks.push(self.newest);
            }
            ring.frames.extend(f.iter().copied());
            ring.written += 1;
            self.newest += 1;
        }
    }

    /// One transfer's time: the DN2 makes its frames, they go `way`, the
    /// deck renders what real time asks (`jump`: the master clock's step
    /// at the next block).
    fn transfer(&mut self, way: Way) {
        while self.made.len() < TRANSFER * CHANNELS {
            self.dn2.period(&mut self.made);
            self.stopped += u64::from(self.dn2.state == STOPPED);
        }
        let frames: Vec<f32> = self.made.drain(..TRANSFER * CHANNELS).collect();
        match way {
            Way::Through => {
                if self.lost > 0 {
                    self.follow.lost(std::mem::take(&mut self.lost));
                }
                if !self.held.is_empty() {
                    let held = std::mem::take(&mut self.held);
                    let n = (held.len() / CHANNELS) as u64;
                    self.deliver(&held);
                    self.follow.starved(n.saturating_sub(4 * TRANSFER as u64));
                    (0..(n / TRANSFER as u64).min(4)).for_each(|_| self.send());
                }
                self.deliver(&frames);
                self.send();
            }
            Way::Lost => {
                // the IN blocks are lost; the OUT stream goes on
                self.lost += TRANSFER as u64;
                self.send();
            }
            Way::Held => self.held.extend_from_slice(&frames),
        }
        self.now += TRANSFER as u64;
        while self.played + BLOCK as u64 <= self.now {
            self.beat += std::mem::take(&mut self.jump);
            self.deck
                .render(&mut self.out, &mut self.strip, (FilterModel::Standard, 0.0));
            self.hear();
            self.deck.follow(BLOCK, (BPM, self.beat), false);
            self.played += BLOCK as u64;
            self.beat += BLOCK as f64 * BPM / 60.0 / RATE;
        }
    }

    /// The click in the block just rendered, if any: the master clock's
    /// beat at its loudest output frame (the clock's beat is the block's
    /// first frame's, as a track deck that leads it plays it).
    fn hear(&mut self) {
        let (k, peak) =
            self.out[..2 * BLOCK]
                .iter()
                .step_by(2)
                .enumerate()
                .fold(
                    (0, 0.0f32),
                    |m, (k, x)| if x.abs() > m.1 { (k, x.abs()) } else { m },
                );
        if peak > 0.05 {
            self.heard.push(self.beat + k as f64 * BPM / 60.0 / RATE);
        }
    }

    fn run(&mut self, transfers: usize, way: Way) {
        for _ in 0..transfers {
            self.transfer(way);
        }
    }

    /// The runs the deck told, in order, without repeats (0 = stopped).
    fn runs(&self) -> Vec<u64> {
        let mut runs: Vec<u64> = self
            .segments
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.run)
            .collect();
        runs.dedup();
        runs
    }

    /// Where each click from ring frame `from` on lies against the master
    /// clock, as the deck told it (the beat's fraction, -0.5..0.5).
    fn offsets(&self, from: u64) -> Vec<f64> {
        let segments = self.segments.lock().unwrap();
        self.clicks
            .iter()
            .filter(|c| **c >= from)
            .filter_map(|c| {
                let s = segments
                    .iter()
                    .rev()
                    .find(|s| s.run != 0 && s.frame <= *c as f64)?;
                let beat = s.beats + (*c as f64 - s.frame) * s.beats_per_frame;
                Some(beat - beat.round())
            })
            .collect()
    }

    /// Plays from the start until the box runs steadily; the clicks'
    /// offset against the clock then.
    fn steady() -> (Self, f64) {
        let mut b = Self::new();
        b.run(100, Way::Through);
        b.deck.set_playing(true);
        b.run(2_000, Way::Through);
        assert_eq!(b.dn2.starts, 1, "started once");
        assert_eq!(b.stopped, 0);
        let from = b.newest - 48_000;
        let offs = b.offsets(from);
        assert!(offs.len() >= 2, "{offs:?}");
        let first = offs[0];
        assert!(
            offs.iter().all(|o| (o - first).abs() < 2.0 / 24_000.0),
            "steady: {offs:?}"
        );
        (b, first)
    }

    /// The largest distance (ms) of the clicks from `from` on to `want`.
    fn off_grid_ms(&self, from: u64, want: f64) -> f64 {
        let offs = self.offsets(from);
        assert!(offs.len() >= 4, "{offs:?}");
        offs.iter()
            .map(|o| (o - want).abs() * 60.0 / BPM * 1000.0)
            .fold(0.0, f64::max)
    }
}

/// A moment's trouble of `transfers` transfers: the box plays on in its
/// run, never stopped; how far off the grid it is a second later (ms).
fn plays_through(way: Way, transfers: usize) -> f64 {
    let (mut b, grid) = Bench::steady();
    let runs = b.runs().len();
    b.run(transfers, way);
    let back = b.newest + 48_000;
    b.run(1_000, Way::Through);
    assert_eq!(b.runs().len(), runs, "no new run: {:?}", b.runs());
    assert_eq!(b.stopped, 0, "never stopped");
    assert_eq!(b.dn2.starts, 1, "never started again");
    b.off_grid_ms(back, grid)
}

#[test]
fn a_dry_ring_of_30_or_100_ms_neither_stops_nor_restarts_the_box() {
    // measured: 0.28 and 0.04 ms (dn2d hears of the lost blocks)
    for transfers in [9, 29] {
        let off = plays_through(Way::Lost, transfers);
        assert!(
            off < 0.5,
            "lost {transfers} transfers: {off} ms off the grid"
        );
    }
}

#[test]
fn dn2d_held_30_or_100_ms_the_box_plays_on_without_a_stop() {
    // 100 ms: dn2d's follower lets the box run on its own clock
    // (`Follow::starved`; measured 0.52 ms off).
    let off = plays_through(Way::Held, 29);
    assert!(off < 1.0, "held 100 ms: {off} ms off the grid");
    // 30 ms: no stop either, but the follower keeps the round trip it had
    // before the OUT queue ran dry, so the box stays off by about the gap
    // (measured 19 ms): dn2d's own rule, reported to Wishes.
    let off = plays_through(Way::Held, 9);
    assert!(off < 25.0, "held 30 ms: {off} ms off the grid");
}

#[test]
fn a_dry_ring_longer_than_the_stream_waits_starts_the_box_again_as_before() {
    let (mut b, grid) = Bench::steady();
    let runs = b.runs().len();
    b.run(172, Way::Lost);
    let back = b.newest + 4 * 48_000;
    b.run(2_000, Way::Through);
    assert_eq!(b.runs().len(), runs + 1, "{:?}", b.runs());
    assert!(b.stopped > 0, "dn2d stopped it when the deck went quiet");
    assert_eq!(b.dn2.starts, 2);
    assert!(b.off_grid_ms(back, grid) < 0.1);
}

#[test]
fn an_outside_clock_s_small_nudges_are_corrections_of_the_same_run() {
    let (mut b, grid) = Bench::steady();
    let runs = b.runs().len();
    for (k, nudge) in [0.002, -0.002, 0.01, -0.01, 0.05, -0.05, 0.03, -0.03]
        .into_iter()
        .enumerate()
    {
        b.jump = nudge;
        b.run(100 + k, Way::Through);
    }
    let back = b.newest + 48_000;
    b.run(1_000, Way::Through);
    assert_eq!(b.runs().len(), runs, "{:?}", b.runs());
    assert_eq!((b.stopped, b.dn2.starts), (0, 1));
    let off = b.off_grid_ms(back, grid);
    assert!(off < 0.1, "{off} ms off the grid");
}

#[test]
fn a_master_loop_of_four_bars_wraps_without_a_stop() {
    let (mut b, grid) = Bench::steady();
    let runs = b.runs().len();
    for _ in 0..3 {
        // back four bars, as a loop's wrap
        b.jump = -16.0;
        b.run(300, Way::Through);
    }
    let back = b.newest;
    b.run(600, Way::Through);
    assert_eq!(b.runs().len(), runs, "{:?}", b.runs());
    assert_eq!((b.stopped, b.dn2.starts), (0, 1));
    let off = b.off_grid_ms(back, grid);
    assert!(off < 0.1, "{off} ms off the grid");
}

#[test]
fn a_jump_of_half_a_bar_starts_the_box_again_on_a_bar_as_before() {
    let (mut b, grid) = Bench::steady();
    let runs = b.runs().len();
    b.jump = 2.0;
    let back = b.newest + 3 * 48_000;
    b.run(2_000, Way::Through);
    assert_eq!(b.runs().len(), runs + 1, "a new run: {:?}", b.runs());
    assert!(b.stopped > 0, "stopped until its bar line");
    assert_eq!(b.dn2.starts, 2, "started again");
    let off = b.off_grid_ms(back, grid);
    assert!(off < 0.1, "back on the grid: {off} ms");
}

/// What is heard: the box answers its clicks on the clock's quarter notes
/// through dn2d's follower, and the deck's output carries them against
/// the beats a track deck leading the clock plays. Fades' own share (from
/// the ring frame the box was told to the output frame it is heard at) is
/// exact: measured 0.02 ms. The whole offset is where dn2d puts the box's
/// clicks in the ring: without the box's pulse dn2d estimates its round
/// trip, and here that puts them 3.1 ms early (measured -3.08..-3.10 ms;
/// dn2d's own tests allow an estimate 5 ms).
#[test]
fn the_box_s_clicks_are_heard_where_the_ring_has_them_and_off_only_by_dn2d_s_estimate() {
    let (b, grid) = Bench::steady();
    let ring_ms = grid * 60.0 / BPM * 1000.0;
    let last: Vec<f64> = b.heard.iter().rev().take(8).copied().collect();
    assert!(last.len() == 8, "{:?}", b.heard);
    let off_ms: Vec<f64> = last
        .iter()
        .map(|beat| (beat - beat.round()) * 60.0 / BPM * 1000.0)
        .collect();
    println!("in the ring {ring_ms:+.3} ms, heard {off_ms:?} ms off the beat");
    assert!(
        off_ms.iter().all(|o| (o - ring_ms).abs() < 0.1),
        "Fades' share: {ring_ms} vs {off_ms:?}"
    );
    assert!(
        off_ms.iter().all(|o| o.abs() < 5.0),
        "within an estimate's 5 ms: {off_ms:?}"
    );
}
