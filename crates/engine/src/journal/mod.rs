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

mod event;
mod join;
mod recorder;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use event::{FxEvent, MaterialKind, PadEvent, SampleEvent, SetEvent, StemEvent, project};
pub use join::{Joiner, Stamped};
pub use recorder::{Recorded, Recorder};

use crate::{Command, CommandSender};

/// Room in the tap: one slot per command sent (a fast fader sends a few
/// hundred a second); the capture's reader empties it every few ms.
pub const TAP_CAPACITY: usize = 1 << 15;
/// Room in the journal: one entry per callback at most (about 190 a
/// second at 48 kHz and 256 frames), so many seconds of slack.
pub const JOURNAL_CAPACITY: usize = 1 << 13;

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
}

/// What the audio thread writes to the journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalEntry {
    /// The journal went in at the callback starting at `frame`, by the
    /// command numbered `through`; `rate` is the stream's sample rate.
    Started { frame: u64, through: u64, rate: u32 },
    /// The commands up to `through` had been carried out at the start of
    /// the callback starting at `frame`.
    Applied { frame: u64, through: u64 },
    /// The journal was taken off at `frame`, by the command `through`.
    Ended { frame: u64, through: u64 },
}

/// The audio thread's end of a journal: installed with
/// `Command::Journal`, handed back through the garbage queue.
#[derive(Debug)]
pub struct Journal {
    producer: rtrb::Producer<JournalEntry>,
    dropped: Arc<AtomicU64>,
}

impl Journal {
    /// Pushes `entry`, or counts it lost when the ring is full (the reader
    /// fell behind): never waits.
    pub(crate) fn push(&mut self, entry: JournalEntry) {
        if self.producer.push(entry).is_err() {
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
        let dropped = Arc::new(AtomicU64::new(0));
        let (journal_tx, journal_rx) = rtrb::RingBuffer::new(JOURNAL_CAPACITY);
        let (tap_tx, tap_rx) = rtrb::RingBuffer::new(TAP_CAPACITY);
        let journal = Journal {
            producer: journal_tx,
            dropped: Arc::clone(&dropped),
        };
        let tap = Tap {
            producer: tap_tx,
            dropped: Arc::clone(&dropped),
        };
        sender.open_tap(Command::Journal(Some(Box::new(journal))), tap)?;
        Ok(Self {
            sent: tap_rx,
            journal: journal_rx,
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

    /// The journal was taken off and everything before it is stamped.
    pub fn finished(&self) -> bool {
        self.ended && self.sent.is_empty() && self.joiner.waiting() == 0
    }

    /// Entries or commands lost because a ring was full: the recording
    /// misses something.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// The stream's sample rate when the journal went in.
    pub fn rate(&self) -> Option<u32> {
        self.joiner.rate()
    }
}
