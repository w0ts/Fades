//! A set's playback lane: commands, each with the frame it takes effect
//! on, from a feeder thread to the audio thread. At each callback's start,
//! after the queue, the audio thread carries out every entry whose frame is
//! at or before the callback's first frame, counted from the callback the
//! lane went in at (`peek`, no allocation, no lock). A load that held for
//! its deck's fade when recorded holds the same way here, and the entries
//! behind it wait with it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fades_deck::Deck;
use fades_fx::Rack;
use fades_mixer::Mixer;
use fades_sync::Sync;

use crate::journal::{Checkpoint, DeckMark};
use crate::metronome::Metronome;
use crate::takeover::{Key, Mask, key_of, loads_deck};
use crate::{Command, DECKS, Renderer};

/// The player decks, the mixer, the FX, the sync and the clicks as they
/// are when the engine starts, built off the audio thread: a set plays
/// from them, as a recording that started with the engine did, with no
/// tail, fade or smoothing left from what played before. The parts they
/// replace go to be freed.
#[derive(Debug)]
pub struct FreshSound {
    stagger: std::sync::Arc<fades_deck::StaggerGroup>,
    decks: [Deck; DECKS],
    mixer: Mixer,
    fx: Rack,
    sync: Sync,
    deck_clicks: [Metronome; DECKS],
    master_click: Metronome,
}

impl FreshSound {
    pub fn new(sample_rate: u32) -> Box<Self> {
        let stagger = fades_deck::StaggerGroup::new();
        Box::new(Self {
            stagger: std::sync::Arc::clone(&stagger),
            decks: std::array::from_fn(|_| {
                let mut deck = Deck::with_stems(sample_rate);
                deck.stagger_keylock(Some(&stagger));
                deck
            }),
            mixer: Mixer::new(sample_rate),
            fx: Rack::new(sample_rate),
            sync: Sync::default(),
            deck_clicks: std::array::from_fn(|_| Metronome::new(sample_rate)),
            master_click: Metronome::new(sample_rate),
        })
    }

    /// Starts the decks' stagger clock where the set's recording had it.
    pub fn stagger_from(&self, clock: u64) {
        self.stagger.set_clock(clock);
    }
}

/// Room in a lane: a few seconds of the busiest set.
pub const LANE_CAPACITY: usize = 1 << 14;
/// Room for the playback's checkpoints, read every frame of the interface.
const MARKS: usize = 256;

/// One move to carry out at `frame`.
#[derive(Debug)]
pub struct LaneEntry {
    pub frame: u64,
    pub command: Command,
    /// It waits for its deck to fall silent, as the recorded one did.
    pub hold: bool,
}

/// What the feeder and the app read of a lane's progress.
#[derive(Debug, Default)]
struct Progress {
    /// Frames from the lane's start to the last callback's first frame.
    played: AtomicU64,
    /// Entries carried out.
    applied: AtomicU64,
    /// Whether the lane went in (its first callback ran).
    started: AtomicU64,
    /// The renderer's frame the lane went in at.
    start: AtomicU64,
}

/// The audio thread's end of a lane: installed with `Command::Lane`,
/// handed back through the garbage queue.
#[derive(Debug)]
pub struct Lane {
    entries: rtrb::Consumer<LaneEntry>,
    marks: rtrb::Producer<Checkpoint>,
    progress: Arc<Progress>,
    start: Option<u64>,
    held: Option<Command>,
    pub(crate) held_frames: usize,
    next_mark: u64,
    /// What the set starts from, swapped in as the lane goes in; then what
    /// it replaced, on the way to be freed.
    fresh: Option<Box<FreshSound>>,
    /// The controls the User took over.
    pub(crate) mask: Arc<Mask>,
    /// The set's moves left aside for a control taken over, to be freed
    /// by the app.
    skipped: rtrb::Producer<Command>,
}

impl Lane {
    pub(crate) fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub(crate) fn taken(&self, key: Key) -> bool {
        self.mask.taken(key)
    }
}

/// The lane had no room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneFull;

/// The feeder's end of a lane.
#[derive(Debug)]
pub struct LaneWriter {
    entries: rtrb::Producer<LaneEntry>,
    progress: Arc<Progress>,
}

/// The app's end: the playback's own checkpoints, to compare with the
/// recorded ones.
#[derive(Debug)]
pub struct LaneMarks {
    marks: rtrb::Consumer<Checkpoint>,
    progress: Arc<Progress>,
    mask: Arc<Mask>,
    skipped: rtrb::Consumer<Command>,
}

/// A new lane: the feeder's end, the app's, and the one that goes to the
/// audio thread (`Command::Lane(Some(..))`).
pub fn lane(fresh: Option<Box<FreshSound>>) -> (LaneWriter, LaneMarks, Box<Lane>) {
    let (entries_tx, entries_rx) = rtrb::RingBuffer::new(LANE_CAPACITY);
    let (skipped_tx, skipped_rx) = rtrb::RingBuffer::new(LANE_CAPACITY);
    let (marks_tx, marks_rx) = rtrb::RingBuffer::new(MARKS);
    let progress = Arc::new(Progress::default());
    let mask = Arc::new(Mask::default());
    let lane = Box::new(Lane {
        entries: entries_rx,
        marks: marks_tx,
        progress: Arc::clone(&progress),
        start: None,
        held: None,
        held_frames: 0,
        next_mark: 0,
        fresh,
        mask: Arc::clone(&mask),
        skipped: skipped_tx,
    });
    (
        LaneWriter {
            entries: entries_tx,
            progress: Arc::clone(&progress),
        },
        LaneMarks {
            marks: marks_rx,
            progress,
            mask,
            skipped: skipped_rx,
        },
        lane,
    )
}

impl LaneWriter {
    /// Queues `entry`; when the lane is full it is dropped here (off the
    /// audio thread) and made again later.
    ///
    /// # Errors
    /// The lane is full: try again later.
    pub fn push(&mut self, entry: LaneEntry) -> Result<(), LaneFull> {
        self.entries.push(entry).map_err(|_| LaneFull)
    }

    /// Frames played since the lane's start (at the last callback's start).
    pub fn played(&self) -> u64 {
        self.progress.played.load(Ordering::Acquire)
    }

    pub fn started(&self) -> bool {
        self.progress.started.load(Ordering::Acquire) != 0
    }
}

impl LaneMarks {
    pub fn played(&self) -> u64 {
        self.progress.played.load(Ordering::Acquire)
    }

    /// The renderer's frame the lane went in at (once started).
    pub fn start_frame(&self) -> u64 {
        self.progress.start.load(Ordering::Acquire)
    }

    /// Frees the set's moves the lane left aside for controls taken over.
    pub fn free_skipped(&mut self) {
        while self.skipped.pop().is_ok() {}
    }

    /// The controls taken over, shared with the audio thread.
    pub fn mask(&self) -> Arc<Mask> {
        Arc::clone(&self.mask)
    }

    /// Entries carried out so far.
    pub fn applied(&self) -> u64 {
        self.progress.applied.load(Ordering::Acquire)
    }

    pub fn started(&self) -> bool {
        self.progress.started.load(Ordering::Acquire) != 0
    }

    /// The checkpoints taken since, their frames counted from the lane's
    /// start.
    pub fn drain(&mut self, out: &mut Vec<Checkpoint>) {
        while let Ok(mark) = self.marks.pop() {
            out.push(mark);
        }
    }
}

/// The decks and the clock as a checkpoint at `frame`.
pub(crate) fn checkpoint(renderer: &Renderer, frame: u64) -> Checkpoint {
    let sync = renderer.sync.state();
    Checkpoint {
        frame,
        decks: std::array::from_fn(|i| {
            let d = renderer.decks[i].state();
            DeckMark {
                generation: d.generation,
                loaded: d.loaded,
                position_s: d.position_s,
                tempo: d.tempo,
                playing: d.playing,
            }
        }),
        clock_bpm: sync.clock_bpm,
        clock_beat: sync.clock_beat,
        stagger_clock: renderer.decks[0].keylock_clock().unwrap_or(0),
    }
}

const _: () = assert!(DECKS <= crate::SLOTS);

impl Renderer {
    /// Carries out the lane's entries due by the frame `offset` frames
    /// into this callback (a block's first frame).
    pub(crate) fn take_lane(&mut self, offset: u64) {
        let Some(mut lane) = self.lane.take() else {
            return;
        };
        let start = *lane.start.get_or_insert(self.frames);
        let now = (self.frames + offset).saturating_sub(start);
        if lane.progress.started.load(Ordering::Relaxed) == 0 {
            lane.progress.start.store(start, Ordering::Release);
            lane.progress.started.store(1, Ordering::Release);
        }
        self.lane_entries(&mut lane, now);
        lane.progress.played.store(now, Ordering::Release);
        // A checkpoint a second, on the recording's cadence: after the
        // callback's moves.
        if now >= lane.next_mark {
            lane.next_mark = now + u64::from(self.sample_rate);
            let mark = checkpoint(self, now);
            // Full: the app fell behind; the check skips it.
            lane.marks.push(mark).ok();
        }
        self.lane = Some(lane);
    }

    fn lane_entries(&mut self, lane: &mut Lane, now: u64) {
        if let Some(held) = lane.held.take() {
            if self.still_fading_after(&held, lane.held_frames) {
                lane.held = Some(held);
                self.lane_outside(lane, now);
                return;
            }
            lane.held_frames = 0;
            self.apply(held);
            lane.progress.applied.fetch_add(1, Ordering::Release);
        }
        while lane.entries.peek().is_ok_and(|e| e.frame <= now) {
            let Ok(entry) = lane.entries.pop() else {
                return;
            };
            if let Some(d) = loads_deck(&entry.command) {
                // A deck's take ends at the set's next load on it.
                lane.mask.give_back(Key::Deck(d));
            } else if key_of(&entry.command).is_some_and(|k| lane.mask.taken(k)) {
                lane.progress.applied.fetch_add(1, Ordering::Release);
                // Freed by the app (it may hold a track or built effects).
                drop(lane.skipped.push(entry.command));
                continue;
            }
            if entry.hold && self.fade_out_first(&entry.command) {
                lane.held = Some(entry.command);
                self.lane_outside(lane, now);
                return;
            }
            self.apply(entry.command);
            lane.progress.applied.fetch_add(1, Ordering::Release);
        }
    }

    /// While a load waits for its deck's fade, the records' drives and the
    /// outside clock due go on, as they did when recorded: they come
    /// before what waited behind the load.
    fn lane_outside(&mut self, lane: &mut Lane, now: u64) {
        while lane
            .entries
            .peek()
            .is_ok_and(|e| e.frame <= now && matches!(e.command, Command::Replay(_)))
        {
            let Ok(entry) = lane.entries.pop() else {
                return;
            };
            lane.progress.applied.fetch_add(1, Ordering::Release);
            if key_of(&entry.command).is_some_and(|k| lane.mask.taken(k)) {
                continue;
            }
            self.apply(entry.command);
        }
    }

    /// Swaps the parts `fresh` holds with this engine's: `fresh` then
    /// holds the old ones, freed with the lane.
    fn swap_sound(&mut self, fresh: &mut FreshSound) {
        // The fresh decks start their keylock as the old ones did: prepared,
        // when the engine has a preparer.
        let prepared = self.prepare.is_some();
        for (deck, new) in self.decks.iter_mut().zip(&mut fresh.decks) {
            new.prepare_starts(prepared);
            std::mem::swap(deck, new);
        }
        std::mem::swap(&mut self.mixer, &mut fresh.mixer);
        std::mem::swap(&mut self.fx, &mut fresh.fx);
        std::mem::swap(&mut self.sync, &mut fresh.sync);
        for (click, new) in self.deck_clicks.iter_mut().zip(&mut fresh.deck_clicks) {
            std::mem::swap(click, new);
        }
        std::mem::swap(&mut self.master_click, &mut fresh.master_click);
    }

    /// Puts a playback lane in, or takes it off.
    pub(crate) fn set_lane(&mut self, mut lane: Option<Box<Lane>>) {
        if let Some(fresh) = lane.as_mut().and_then(|l| l.fresh.as_deref_mut()) {
            self.swap_sound(fresh);
        }
        self.outside.start_replay();
        if let Some(old) = std::mem::replace(&mut self.lane, lane) {
            drop(self.garbage.push(crate::Garbage::Lane(old)));
        }
    }
}
