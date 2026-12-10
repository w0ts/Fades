//! Windows in order with the host work behind the model: while the model
//! predicts window `i` (a blocking call on the calling thread), one helper
//! thread makes the spectrum of window `i + 1` and turns the output of
//! window `i - 1` back into sound and adds it to the job.
//!
//! Every stage is the one the serial path runs (`Progressive::input`,
//! `Spectral::spectrum`, `Spectral::add_inverse`, `Progressive::add`) on the
//! same data, and the helper takes its commands in the order they were sent,
//! so the windows are added in order and the stems equal the serial path's
//! bit for bit.
//!
//! Bounds: one helper thread; at most one window's spectrum waiting, and at
//! most one output being finished while the next one is produced (about
//! 28 MB each for the short model), so the memory is one window more than
//! the serial path's, never growing with the track. Both channels carry a
//! number of messages the protocol limits, so nothing can block for good: the
//! caller waits only for a spectrum the helper owes it or for a finish that
//! is under way, and the helper never waits for the caller.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::device::is_finite;
use crate::spectral::Spectral;
use crate::{Error, Progressive};

/// What the model gave for one window, before the sound is made of it.
#[derive(Debug)]
pub struct Raw {
    /// `[stem][channel re/im][bin][frame]`.
    pub spec_stems: Vec<f32>,
    /// `[stem][channel][segment]`.
    pub wave_stems: Vec<f32>,
}

/// Why the windows stopped.
#[derive(Debug)]
pub enum Failure {
    /// Not the backend's fault (cancelled, waiting for memory): the error
    /// goes to the caller as it is.
    Fatal(Error),
    /// The backend failed or gave unusable numbers: the caller may go on
    /// with another one from the window that did not get through.
    Backend(String),
}

/// A stop: `done` windows of the order are in the job, the one after it is
/// not (and none after that).
#[derive(Debug)]
pub struct Stopped {
    pub done: usize,
    pub why: Failure,
}

/// The model's call: state, planar window and its spectrum in, raw output out.
pub type Predict<'p, S> = dyn FnMut(&mut S, &[f32], &[f32]) -> Result<Raw, Failure> + 'p;

/// What the caller supplies; `S` is whatever it needs in all three.
pub struct Hooks<'a, S> {
    /// Runs before each window (nothing of the job).
    pub before: &'a mut dyn FnMut(&mut S),
    /// The model: planar window and its spectrum in, the raw output out.
    pub predict: &'a mut Predict<'a, S>,
    /// Windows added to the job so far in this run.
    pub progress: &'a mut dyn FnMut(usize),
    pub cancel: &'a AtomicBool,
}

enum Command {
    Prepare(usize),
    Finish(usize, Raw),
}

enum Message {
    Ready(usize, Vec<f32>, Vec<f32>),
    Done,
    Failed(usize),
}

/// The helper: takes its commands in order until the caller drops its end.
fn helper(
    job: &mut Progressive,
    order: &[usize],
    spectral: &Spectral,
    commands: Receiver<Command>,
    messages: Sender<Message>,
) {
    crate::threads::lower_current_priority();
    let mut failed = false;
    for command in commands {
        if failed {
            continue;
        }
        // A send fails only when the caller is gone: nothing to tell it.
        match command {
            Command::Prepare(i) => {
                let planar = job.input(order[i]);
                let spec = spectral.spectrum(&planar);
                drop(messages.send(Message::Ready(i, planar, spec)));
            }
            Command::Finish(i, raw) => {
                let mut stems = raw.wave_stems;
                spectral.add_inverse(&raw.spec_stems, &mut stems);
                if is_finite(&stems) {
                    job.add(order[i], &stems);
                    drop(messages.send(Message::Done));
                } else {
                    failed = true;
                    drop(messages.send(Message::Failed(i)));
                }
            }
        }
    }
    // The caller's drain ends when this end is gone.
    drop(messages);
}

/// What the caller learns from the helper while it waits.
#[derive(Default)]
struct Tally {
    /// Finishes sent and not yet reported.
    pending: usize,
    done: usize,
    failed_at: Option<usize>,
}

impl Tally {
    fn note(
        &mut self,
        message: Message,
        progress: &mut dyn FnMut(usize),
    ) -> Option<(usize, Vec<f32>, Vec<f32>)> {
        match message {
            Message::Ready(i, planar, spec) => return Some((i, planar, spec)),
            Message::Done => {
                self.pending -= 1;
                self.done += 1;
                progress(self.done);
            }
            Message::Failed(i) => {
                self.pending -= 1;
                self.failed_at = Some(i);
            }
        }
        None
    }
}

/// Runs the windows `order` of `job` through `hooks`. `Ok` when all are in
/// the job; `Err` says how many are and why it stopped.
pub fn run<S>(
    state: &mut S,
    job: &mut Progressive,
    order: &[usize],
    spectral: &Spectral,
    hooks: &mut Hooks<'_, S>,
) -> Result<(), Stopped> {
    let (command_tx, command_rx) = channel();
    let (message_tx, message_rx) = channel();
    let mut tally = Tally::default();
    let result = std::thread::scope(|scope| {
        scope.spawn(move || helper(job, order, spectral, command_rx, message_tx));
        // Our end of the commands is dropped when the loop returns, so the
        // helper ends after what it was given, and the scope joins it.
        let outcome = drive(
            state,
            order.len(),
            hooks,
            &command_tx,
            &message_rx,
            &mut tally,
        );
        drop(command_tx);
        // What the helper still finishes: wait for it, counting it.
        for message in &message_rx {
            tally.note(message, hooks.progress);
        }
        outcome
    });
    match (result, tally.failed_at) {
        (_, Some(i)) => Err(Stopped {
            done: i,
            why: Failure::Backend("it returned values that are not numbers".into()),
        }),
        (Err(why), None) => Err(Stopped {
            done: tally.done,
            why,
        }),
        (Ok(()), None) => Ok(()),
    }
}

/// The calling thread's side: asks for spectra a window ahead, predicts, and
/// hands the outputs over.
fn drive<S>(
    state: &mut S,
    windows: usize,
    hooks: &mut Hooks<'_, S>,
    commands: &Sender<Command>,
    messages: &Receiver<Message>,
    tally: &mut Tally,
) -> Result<(), Failure> {
    if windows > 0 {
        drop(commands.send(Command::Prepare(0)));
    }
    for i in 0..windows {
        (hooks.before)(state);
        if hooks.cancel.load(Ordering::Relaxed) {
            return Err(Failure::Fatal(Error::Cancelled));
        }
        let (planar, spec) = loop {
            let Ok(message) = messages.recv() else {
                return Err(Failure::Backend("the helper thread stopped".into()));
            };
            if let Some((_, planar, spec)) = tally.note(message, hooks.progress) {
                break (planar, spec);
            }
            if tally.failed_at.is_some() {
                return Ok(());
            }
        };
        if i + 1 < windows {
            drop(commands.send(Command::Prepare(i + 1)));
        }
        let raw = (hooks.predict)(state, &planar, &spec)?;
        // One finish at a time, so the outputs in memory stay two.
        while tally.pending >= 1 && tally.failed_at.is_none() {
            let Ok(message) = messages.recv() else {
                return Err(Failure::Backend("the helper thread stopped".into()));
            };
            tally.note(message, hooks.progress);
        }
        if tally.failed_at.is_some() {
            return Ok(());
        }
        tally.pending += 1;
        drop(commands.send(Command::Finish(i, raw)));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
