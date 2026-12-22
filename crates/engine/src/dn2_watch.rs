//! What an Overbridge deck counts on the audio thread, for the log: where
//! its sound fell silent (the ring ran dry, a backlog was dropped, the
//! reader was overtaken or came back after the output stood still), where
//! the box was told to stop or to start its pattern again while the deck
//! played on (and why), and where it stands against the master clock at
//! the last block. Stores only (atomics): the app reads them off the audio
//! thread (`Dn2Watch::counts`).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use fades_dn2::follow::Step;
use fades_sync::ClockCause;

/// No master deck, in `Phase::master`.
const NO_MASTER: u64 = u64::MAX;

/// One deck's counters, shared between its deck and the app.
#[derive(Debug, Default)]
pub struct Dn2Watch {
    underruns: AtomicU64,
    backlogs: AtomicU64,
    trimmed_frames: AtomicU64,
    overruns: AtomicU64,
    aways: AtomicU64,
    away_frames: AtomicU64,
    grown: AtomicU64,
    sized_block: AtomicU64,
    target_frames: AtomicU64,
    silent_frames: AtomicU64,
    unfollowed: AtomicU64,
    new_runs: AtomicU64,
    last_gap: AtomicU64,
    last_move: AtomicU64,
    last_step: AtomicU64,
    run_beat: AtomicU64,
    run_start: AtomicU64,
    run_bpm: AtomicU64,
    run_master: AtomicU64,
    run_coasted: AtomicU64,
    stops: AtomicU64,
    stop_master: AtomicU64,
    resyncs: AtomicU64,
    nudges: AtomicU64,
    last_nudge: AtomicU64,
    bar_steps: AtomicU64,
    // the last block, as the box was told it
    clock_beat: AtomicU64,
    told_beat: AtomicU64,
    carried: AtomicU64,
    bpm: AtomicU64,
    run: AtomicU64,
    fill_frames: AtomicU64,
    master: AtomicU64,
    blocks: AtomicU64,
    playing: AtomicU64,
}

/// Where the box stood against the master clock at the last block told.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Phase {
    /// The master clock's beat at the block's first frame.
    pub clock_beat: f64,
    /// The beat the box was told for that frame (its own beats: the clock's
    /// minus the whole bars carried within the run).
    pub told_beat: f64,
    /// Whole bars carried within the run (quarter notes).
    pub carried: f64,
    pub bpm: f64,
    /// 0 = stopped.
    pub run: u64,
    /// The ring's fill after the block (48 kHz frames).
    pub fill_frames: u64,
    pub master: Option<usize>,
    /// Blocks told so far.
    pub blocks: u64,
    /// The deck plays (the box may still be stopped with the master).
    pub playing: bool,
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
    /// The reader came back after the ring went round (the output stood
    /// still): emptied in silence, the deck primes again.
    pub aways: u64,
    /// Ring frames those returns skipped.
    pub away_frames: u64,
    /// Times the ring's target grew: the output asked for more at once
    /// than it was sized for (a larger block, or blocks in bursts).
    pub grown: u64,
    /// The block (output frames) and the target (48 kHz frames) the ring
    /// is sized for now.
    pub sized_block: u64,
    pub target_frames: u64,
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
    /// What began that run (`Step`).
    pub last_step: Step,
    /// The clock's beat at that run's block, where its pattern begins (a
    /// bar line, the box's beats), the tempo and the master then.
    pub run_beat: f64,
    pub run_start: f64,
    pub run_bpm: f64,
    pub run_master: Option<usize>,
    /// That run began while the deck primed (the box was told with the
    /// first block it heard again).
    pub run_coasted: bool,
    /// Stopped segments sent while the deck plays: the box stops.
    pub stops: u64,
    /// The master deck that had stopped then.
    pub stop_master: Option<usize>,
    /// Resyncs asked (SYNC pressed on the box's playing deck).
    pub resyncs: u64,
    /// Steps of the clock taken as a nudge of the same run, and the last
    /// one's size (quarter notes).
    pub nudges: u64,
    pub last_nudge: f64,
    /// Steps of whole bars taken within the run.
    pub bar_steps: u64,
    /// The last block told.
    pub phase: Phase,
}

fn master_code(m: Option<usize>) -> u64 {
    m.map_or(NO_MASTER, |m| m as u64)
}

fn master_of(code: u64) -> Option<usize> {
    (code != NO_MASTER)
        .then(|| usize::try_from(code).ok())
        .flatten()
}

fn f(a: &AtomicU64) -> f64 {
    f64::from_bits(a.load(Relaxed))
}

fn set(a: &AtomicU64, x: f64) {
    a.store(x.to_bits(), Relaxed);
}

impl Dn2Watch {
    pub fn counts(&self) -> Dn2Counts {
        Dn2Counts {
            underruns: self.underruns.load(Relaxed),
            backlogs: self.backlogs.load(Relaxed),
            trimmed_frames: self.trimmed_frames.load(Relaxed),
            overruns: self.overruns.load(Relaxed),
            aways: self.aways.load(Relaxed),
            away_frames: self.away_frames.load(Relaxed),
            grown: self.grown.load(Relaxed),
            sized_block: self.sized_block.load(Relaxed),
            target_frames: self.target_frames.load(Relaxed),
            silent_frames: self.silent_frames.load(Relaxed),
            unfollowed: self.unfollowed.load(Relaxed),
            new_runs: self.new_runs.load(Relaxed),
            last_gap: f(&self.last_gap),
            last_move: ClockCause::from_code(self.last_move.load(Relaxed)),
            last_step: Step::from_code(self.last_step.load(Relaxed)),
            run_beat: f(&self.run_beat),
            run_start: f(&self.run_start),
            run_bpm: f(&self.run_bpm),
            run_master: master_of(self.run_master.load(Relaxed)),
            run_coasted: self.run_coasted.load(Relaxed) != 0,
            stops: self.stops.load(Relaxed),
            stop_master: master_of(self.stop_master.load(Relaxed)),
            resyncs: self.resyncs.load(Relaxed),
            nudges: self.nudges.load(Relaxed),
            last_nudge: f(&self.last_nudge),
            bar_steps: self.bar_steps.load(Relaxed),
            phase: Phase {
                clock_beat: f(&self.clock_beat),
                told_beat: f(&self.told_beat),
                carried: f(&self.carried),
                bpm: f(&self.bpm),
                run: self.run.load(Relaxed),
                fill_frames: self.fill_frames.load(Relaxed),
                master: master_of(self.master.load(Relaxed)),
                blocks: self.blocks.load(Relaxed),
                playing: self.playing.load(Relaxed) != 0,
            },
        }
    }

    /// The ring's totals as the deck's stream counts them.
    pub(crate) fn ring(&self, stats: fades_dn2::audio::Stats, overruns: u64) {
        self.underruns.store(stats.underruns, Relaxed);
        self.backlogs.store(stats.backlogs, Relaxed);
        self.trimmed_frames.store(stats.trimmed, Relaxed);
        self.aways.store(stats.aways, Relaxed);
        self.away_frames.store(stats.away_frames, Relaxed);
        self.grown.store(stats.grown, Relaxed);
        self.overruns.store(overruns, Relaxed);
    }

    /// The block (output frames) and target (ring frames) the deck's ring
    /// is sized for.
    pub(crate) fn sized(&self, block: usize, target: f64) {
        self.sized_block.store(block as u64, Relaxed);
        self.target_frames.store(target.round() as u64, Relaxed);
    }

    pub(crate) fn silent(&self, frames: u64) {
        self.silent_frames.fetch_add(frames, Relaxed);
    }

    pub(crate) fn unfollowed(&self) {
        self.unfollowed.fetch_add(1, Relaxed);
    }

    /// A new run while the box ran one: `step` began it, `gap` from where
    /// the block should have been, at `beat` (the clock's), its pattern
    /// from `start` (the box's beats).
    pub(crate) fn new_run(&self, run: RunNews) {
        set(&self.last_gap, run.gap);
        self.last_move.store(run.moved.code(), Relaxed);
        self.last_step.store(run.step.code(), Relaxed);
        set(&self.run_beat, run.beat);
        set(&self.run_start, run.start);
        set(&self.run_bpm, run.bpm);
        self.run_master.store(master_code(run.master), Relaxed);
        self.run_coasted.store(u64::from(run.coasted), Relaxed);
        self.new_runs.fetch_add(1, Relaxed);
    }

    pub(crate) fn stop(&self, master: Option<usize>) {
        self.stop_master.store(master_code(master), Relaxed);
        self.stops.fetch_add(1, Relaxed);
    }

    pub(crate) fn resync_asked(&self) {
        self.resyncs.fetch_add(1, Relaxed);
    }

    /// A block's step of the clock that kept the run.
    pub(crate) fn kept(&self, step: Step, gap: f64) {
        match step {
            Step::Nudge => {
                set(&self.last_nudge, gap);
                self.nudges.fetch_add(1, Relaxed);
            }
            Step::Bars => {
                self.bar_steps.fetch_add(1, Relaxed);
            }
            _ => {}
        }
    }

    /// The block just told.
    pub(crate) fn phase(&self, p: &Phase) {
        set(&self.clock_beat, p.clock_beat);
        set(&self.told_beat, p.told_beat);
        set(&self.carried, p.carried);
        set(&self.bpm, p.bpm);
        self.run.store(p.run, Relaxed);
        self.fill_frames.store(p.fill_frames, Relaxed);
        self.master.store(master_code(p.master), Relaxed);
        self.blocks.fetch_add(1, Relaxed);
        self.playing.store(u64::from(p.playing), Relaxed);
    }
}

/// What the log keeps of a new run.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RunNews {
    pub gap: f64,
    pub moved: ClockCause,
    pub step: Step,
    pub coasted: bool,
    pub beat: f64,
    pub start: f64,
    pub bpm: f64,
    pub master: Option<usize>,
}
