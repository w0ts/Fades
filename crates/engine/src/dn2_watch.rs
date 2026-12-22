//! What an Overbridge deck counts on the audio thread, for the log: where
//! its sound fell silent (the ring ran dry, a backlog was dropped, the
//! reader was overtaken) and where the box was told to stop or to start
//! its pattern again while the deck played on. Stores only (atomics): the
//! app reads the counts off the audio thread (`Dn2Watch::counts`).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use fades_sync::ClockCause;

/// One deck's counters, shared between its deck and the app.
#[derive(Debug, Default)]
pub struct Dn2Watch {
    underruns: AtomicU64,
    backlogs: AtomicU64,
    trimmed_frames: AtomicU64,
    overruns: AtomicU64,
    silent_frames: AtomicU64,
    unfollowed: AtomicU64,
    new_runs: AtomicU64,
    last_gap: AtomicU64,
    last_move: AtomicU64,
    stops: AtomicU64,
}

/// The counts at one moment: totals since the deck was built.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Dn2Counts {
    /// The ring ran dry in the middle of a block: the deck primes again.
    pub underruns: u64,
    /// The ring held too much: the backlog was dropped (a jump forward).
    pub backlogs: u64,
    /// Ring frames those drops skipped (48 kHz).
    pub trimmed_frames: u64,
    /// The writer overtook the reader (its frames were lost).
    pub overruns: u64,
    /// Output frames the deck played silent while it primed.
    pub silent_frames: u64,
    /// Blocks the deck played without telling the box where the music is
    /// (it was priming) while it plays.
    pub unfollowed: u64,
    /// Runs begun while the box already ran one: the box stops and starts
    /// its pattern again on a bar line.
    pub new_runs: u64,
    /// The last such run's gap: the master clock's beat at that block minus
    /// where the block before said it would be (quarter notes; about 0 for
    /// a resync).
    pub last_gap: f64,
    /// What moved the master clock's beat at that run's block.
    pub last_move: ClockCause,
    /// Stopped segments sent while the deck plays: the box stops.
    pub stops: u64,
}

impl Dn2Watch {
    pub fn counts(&self) -> Dn2Counts {
        Dn2Counts {
            underruns: self.underruns.load(Relaxed),
            backlogs: self.backlogs.load(Relaxed),
            trimmed_frames: self.trimmed_frames.load(Relaxed),
            overruns: self.overruns.load(Relaxed),
            silent_frames: self.silent_frames.load(Relaxed),
            unfollowed: self.unfollowed.load(Relaxed),
            new_runs: self.new_runs.load(Relaxed),
            last_gap: f64::from_bits(self.last_gap.load(Relaxed)),
            last_move: ClockCause::from_code(self.last_move.load(Relaxed)),
            stops: self.stops.load(Relaxed),
        }
    }

    /// The ring's totals as the deck's stream counts them.
    pub(crate) fn ring(&self, underruns: u64, backlogs: u64, trimmed: u64, overruns: u64) {
        self.underruns.store(underruns, Relaxed);
        self.backlogs.store(backlogs, Relaxed);
        self.trimmed_frames.store(trimmed, Relaxed);
        self.overruns.store(overruns, Relaxed);
    }

    pub(crate) fn silent(&self, frames: u64) {
        self.silent_frames.fetch_add(frames, Relaxed);
    }

    pub(crate) fn unfollowed(&self) {
        self.unfollowed.fetch_add(1, Relaxed);
    }

    pub(crate) fn new_run(&self, gap: f64, moved: ClockCause) {
        self.last_gap.store(gap.to_bits(), Relaxed);
        self.last_move.store(moved.code(), Relaxed);
        self.new_runs.fetch_add(1, Relaxed);
    }

    pub(crate) fn stop(&self) {
        self.stops.fetch_add(1, Relaxed);
    }
}
