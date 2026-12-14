//! Set recording's capture: every command the engine carries out, with the
//! frame it took effect on.
//!
//! Two halves meet off the audio thread:
//!
//! - the writers' side (`CommandSender`): under the queue's own lock, each
//!   command pushed gets the next number, and while a capture runs a [`Sent`]
//!   (its number, its [`Origin`] and what [`project`] keeps of it) goes to
//!   the tap, a wait-free ring;
//! - the audio thread counts the commands it carries out and, at each
//!   callback that carried some out, pushes a [`JournalEntry`] (the
//!   callback's first frame and the count so far) to the journal, another
//!   wait-free ring. Plain values only: no allocation, no lock.
//!
//! [`Joiner`] gives each `Sent` the frame of the first entry whose count
//! reaches its number; [`Capture`] owns both rings' reading ends.

pub mod codec;
mod event;
mod join;
mod recorder;
pub mod replay;
#[cfg(test)]
mod tests;
pub mod wire;
mod wire_types;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use event::{FxEvent, MaterialKind, PadEvent, SampleEvent, SetEvent, StemEvent, project};
pub use join::{Joiner, Stamped};
pub use recorder::{Recorded, Recorder, Sink};
pub use wire::Wire;

use crate::outside::{Outside, OutsideMove};
use crate::{Command, CommandSender, DECKS, EngineState};

/// Room in the tap: one slot per command sent (a fast fader sends a few
/// hundred a second); the capture's reader empties it every few ms.
pub const TAP_CAPACITY: usize = 1 << 15;
/// Room in the journal: one entry per callback at most (about 190 a
/// second at 48 kHz and 256 frames), so many seconds of slack.
pub const JOURNAL_CAPACITY: usize = 1 << 13;
/// Room for checkpoints: one a second, read every few ms.
pub const CHECKPOINT_CAPACITY: usize = 256;
/// Room for the records' drives and the outside clock: one per deck and
/// one for the clock per block at most, so seconds of slack.
pub const OUTSIDE_CAPACITY: usize = 1 << 14;

/// A player deck's state at a checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeckMark {
    /// Counts the tracks the deck took.
    pub generation: u64,
    pub loaded: bool,
    pub position_s: f64,
    pub tempo: f64,
    pub playing: bool,
}

/// The decks and the clock at the start of a callback: once at the
/// journal's start (before any of the recording's moves), then once a
/// second. They describe the set's state at its start, and let a playback
/// check it plays what was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Checkpoint {
    /// Counted from the recording's start once read (`Capture`).
    pub frame: u64,
    pub decks: [DeckMark; DECKS],
    pub clock_bpm: f64,
    pub clock_beat: f64,
    /// The Light keylock's stagger clock (`StaggerGroup::clock`): where the
    /// stretchers' work falls.
    pub stagger_clock: u64,
}

/// Who a command came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Origin {
    /// The User did it: a control on the screen, a controller.
    Gesture,
    /// The app's own logic, with no gesture behind it (load progress,
    /// automation, timers). Also what an unmarked command counts as.
    #[default]
    App,
    /// The state at a recording's start, sent to describe it.
    Snapshot,
}

/// A command pushed while a capture runs: its number in the queue, who sent
/// it, and what the recording keeps of it (`None`: nothing, but it still
/// counts, so the numbers stay whole).
#[derive(Debug, Clone)]
pub struct Sent {
    pub seq: u64,
    pub origin: Origin,
    pub event: Option<SetEvent>,
    /// What the sender noted beside it (`CommandSender::send_noted`).
    pub note: u64,
}

/// What the audio thread writes to the journal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JournalEntry {
    /// The journal went in at the callback starting at `frame`, by the
    /// command numbered `through`; `rate` is the stream's sample rate.
    Started { frame: u64, through: u64, rate: u32 },
    /// The commands up to `through` had been carried out at the start of
    /// the callback starting at `frame`.
    Applied { frame: u64, through: u64 },
    /// The journal was taken off at `frame`, by the command `through`.
    Ended { frame: u64, through: u64 },
    /// The command numbered `seq`, a cue press on player deck `deck`, did
    /// `landing` as it was carried out: what the set keeps of it instead
    /// of the press, so its playback lands at the same place whatever cues
    /// the deck holds then.
    Landed {
        seq: u64,
        deck: usize,
        landing: fades_deck::CueLanding,
    },
}

/// The audio thread's end of a journal: installed with
/// `Command::Journal`, handed back through the garbage queue.
#[derive(Debug)]
pub struct Journal {
    producer: rtrb::Producer<JournalEntry>,
    checkpoints: rtrb::Producer<Checkpoint>,
    outside: rtrb::Producer<Outside>,
    /// The engine's state as the journal went in: what the set starts
    /// from, read once.
    start: rtrb::Producer<EngineState>,
    dropped: Arc<AtomicU64>,
}

impl Journal {
    /// Hands over the engine's state as the journal went in: after every
    /// command before the journal's, before any after it. Never waits.
    pub(crate) fn start_state(&mut self, state: &EngineState) {
        if self.start.push(*state).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Pushes a move from outside, or counts it lost: never waits.
    pub(crate) fn outside(&mut self, outside: Outside) {
        if self.outside.push(outside).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Pushes `entry`, or counts it lost when the ring is full (the reader
    /// fell behind): never waits.
    pub(crate) fn push(&mut self, entry: JournalEntry) {
        if self.producer.push(entry).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Pushes a checkpoint, or counts it lost: never waits.
    pub(crate) fn checkpoint(&mut self, checkpoint: Checkpoint) {
        if self.checkpoints.push(checkpoint).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The writers' end of a tap: lives under the command queue's lock.
#[derive(Debug)]
pub(crate) struct Tap {
    producer: rtrb::Producer<Sent>,
    dropped: Arc<AtomicU64>,
}

impl Tap {
    pub(crate) fn push(&mut self, sent: Sent) {
        if self.producer.push(sent).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Why a capture could not start or end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    #[error("the audio engine's command queue is full")]
    QueueFull,
    #[error("a set recording is already running")]
    Running,
    #[error("the set recorder's thread cannot start")]
    NoThread,
}

/// The reading ends of a capture, and what joins them.
#[derive(Debug)]
pub struct Capture {
    sent: rtrb::Consumer<Sent>,
    journal: rtrb::Consumer<JournalEntry>,
    checkpoints: rtrb::Consumer<Checkpoint>,
    start: rtrb::Consumer<EngineState>,
    /// Checkpoints read before the journal's start was.
    early: Vec<Checkpoint>,
    outside: rtrb::Consumer<Outside>,
    /// Moves from outside read before the journal's start was.
    early_outside: Vec<Outside>,
    joiner: Joiner,
    dropped: Arc<AtomicU64>,
    ended: bool,
}

impl Capture {
    /// Starts capturing what goes through `sender`: the journal goes to
    /// the audio thread and the tap opens in one step, so every command
    /// after the journal's is numbered and nothing before it is.
    ///
    /// # Errors
    /// The queue is full, or a capture already runs on it.
    pub fn start(sender: &CommandSender) -> Result<Self, CaptureError> {
        Self::start_with(sender, None)
    }

    /// [`Capture::start`], `first` its first move (a `Command::Reseed`, so
    /// the noise starts alike in the recording and its playback).
    ///
    /// # Errors
    /// The queue is full, or a capture already runs on it.
    pub fn start_with(
        sender: &CommandSender,
        first: Option<Command>,
    ) -> Result<Self, CaptureError> {
        let dropped = Arc::new(AtomicU64::new(0));
        let (journal_tx, journal_rx) = rtrb::RingBuffer::new(JOURNAL_CAPACITY);
        let (tap_tx, tap_rx) = rtrb::RingBuffer::new(TAP_CAPACITY);
        let (marks_tx, marks_rx) = rtrb::RingBuffer::new(CHECKPOINT_CAPACITY);
        let (outside_tx, outside_rx) = rtrb::RingBuffer::new(OUTSIDE_CAPACITY);
        let (start_tx, start_rx) = rtrb::RingBuffer::new(1);
        let journal = Journal {
            producer: journal_tx,
            checkpoints: marks_tx,
            outside: outside_tx,
            start: start_tx,
            dropped: Arc::clone(&dropped),
        };
        let tap = Tap {
            producer: tap_tx,
            dropped: Arc::clone(&dropped),
        };
        sender.open_tap(Command::Journal(Some(Box::new(journal))), tap, first)?;
        Ok(Self {
            sent: tap_rx,
            journal: journal_rx,
            checkpoints: marks_rx,
            start: start_rx,
            early: Vec::new(),
            outside: outside_rx,
            early_outside: Vec::new(),
            joiner: Joiner::default(),
            dropped,
            ended: false,
        })
    }

    /// Stops numbering the commands of `sender` and takes the journal off;
    /// what was sent before still comes in (`drain` until `finished`).
    ///
    /// # Errors
    /// The queue is full: the capture goes on, try again.
    pub fn close(sender: &CommandSender) -> Result<(), CaptureError> {
        sender.close_tap(Command::Journal(None))
    }

    /// The engine's state as the journal went in, once the audio thread
    /// took it (`None` before, and after it was read): every command before
    /// the journal's is in it, none after. What a set's state at its start
    /// is read from, so no command can fall between that state and the
    /// moves.
    pub fn start_state(&mut self) -> Option<EngineState> {
        self.start.pop().ok()
    }

    /// Moves what both rings hold into the joiner and appends the moves
    /// stamped since to `out`.
    pub fn drain(&mut self, out: &mut Vec<Stamped>) {
        while let Ok(sent) = self.sent.pop() {
            self.joiner.sent(sent);
        }
        while let Ok(entry) = self.journal.pop() {
            if matches!(entry, JournalEntry::Ended { .. }) {
                self.ended = true;
            }
            self.joiner.entry(entry);
        }
        self.joiner.stamp(out);
    }

    /// Appends the checkpoints read since, their frames counted from the
    /// recording's start.
    pub fn drain_checkpoints(&mut self, out: &mut Vec<Checkpoint>) {
        while let Ok(checkpoint) = self.checkpoints.pop() {
            self.early.push(checkpoint);
        }
        let Some(start) = self.joiner.start() else {
            return;
        };
        out.extend(self.early.drain(..).map(|c| Checkpoint {
            frame: c.frame.saturating_sub(start),
            ..c
        }));
    }

    /// Appends the records' drives and the outside clock read since, as
    /// moves (a drive is the User's hand, the clock is not), their frames
    /// counted from the recording's start.
    pub fn drain_outside(&mut self, out: &mut Vec<Stamped>) {
        while let Ok(o) = self.outside.pop() {
            self.early_outside.push(o);
        }
        let Some(start) = self.joiner.start() else {
            return;
        };
        out.extend(self.early_outside.drain(..).map(|o| {
            let (origin, event) = match o.what {
                OutsideMove::Drive(d, m) => (Origin::Gesture, SetEvent::Drive(d, m)),
                OutsideMove::Clock(m) => (Origin::App, SetEvent::Clock(m)),
            };
            Stamped {
                frame: o.frame.saturating_sub(start),
                seq: 0,
                origin,
                event,
                note: 0,
            }
        }));
    }

    /// The journal was taken off and everything before it is stamped.
    pub fn finished(&self) -> bool {
        self.ended && self.sent.is_empty() && self.outside.is_empty() && self.joiner.waiting() == 0
    }

    /// Entries or commands lost because a ring was full: the recording
    /// misses something.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Frames from the recording's start to the last count seen.
    pub fn length(&self) -> u64 {
        self.joiner.length()
    }

    /// The renderer's frame the journal went in at, once known.
    pub fn start_frame(&self) -> Option<u64> {
        self.joiner.start()
    }

    /// The stream's sample rate when the journal went in.
    pub fn rate(&self) -> Option<u32> {
        self.joiner.rate()
    }
}
