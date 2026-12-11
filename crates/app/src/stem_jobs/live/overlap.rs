//! Realtime windows on Core ML: the model of one window runs on the
//! graphics processor while a helper thread does the processor's steps of
//! the window before it (the way back, the add and the publish) and makes
//! the input of the window after it. The steps are the separate crate's
//! (`prepare`, `finish`, `Progressive::add`) and this module's `publish`
//! either way; `OVERLAP` off runs them one after the other on the worker.
//! The stems are the same bit for bit: each window's output is the same, and
//! the sum of the windows does not depend on their order (at most two
//! windows overlap a frame, and two additions to zero give the same value
//! in either order).
//!
//! Bounds: one helper thread per window, joined before the next; two model
//! outputs (the one being finished, the one being made), each kept and
//! filled again window after window; one window's input made ahead.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fades_engine::GrowingStems;
use fades_separate::{Device, Failure, Quality, Raw, Separator, Spectral, Window};

use super::{Chosen, LiveShared, LiveWorker, MEMORY_WAIT, Running, current_sinks, publish, waits};

/// Whether the processor's steps of a window run beside the model's run of
/// the next (on a helper thread at utility priority), or after it on the
/// worker. Off: the serial order, for a device that shows dropouts with it.
pub(super) const OVERLAP: bool = true;

/// The helper's class is said once: a helper starts every window.
static HELPER_QOS_SAID: std::sync::Once = std::sync::Once::new();

/// What the worker needs of the model.
pub(super) trait Model {
    fn quality(&self) -> Quality;
    fn device(&self) -> Device;
    /// The spectra on the worker's threads.
    fn spectral(&self) -> &Spectral;
    fn predict(&mut self, window: &Window, raw: &mut Raw) -> Result<(), Failure>;
    fn give_up(&mut self, why: &str);
}

impl Model for Separator {
    fn quality(&self) -> Quality {
        Separator::quality(self)
    }

    fn device(&self) -> Device {
        Separator::device(self)
    }

    fn spectral(&self) -> &Spectral {
        Separator::spectral(self)
    }

    fn predict(&mut self, window: &Window, raw: &mut Raw) -> Result<(), Failure> {
        Separator::predict(self, window, raw)
    }

    fn give_up(&mut self, why: &str) {
        self.give_up_core_ml(why);
    }
}

/// How long each step of a window took.
#[derive(Debug, Clone, Copy, Default)]
struct Times {
    input: Duration,
    spectrum: Duration,
    model: Duration,
    inverse: Duration,
    add: Duration,
    publish: Duration,
}

/// A window the model has run: its output waits for the way back, the add
/// and the publish.
#[derive(Debug)]
struct Pending {
    id: u64,
    k: usize,
    raw: Raw,
    sinks: Vec<Arc<GrowingStems>>,
    times: Times,
}

/// The next window, made ready while the model ran.
#[derive(Debug)]
struct Ahead {
    id: u64,
    window: Window,
}

/// The pipeline's state between the worker's steps.
#[derive(Debug, Default)]
pub(super) struct Pipe {
    pending: Option<Pending>,
    ahead: Option<Ahead>,
    /// The output the next window is written to (the last one finished).
    spare: Option<Raw>,
    /// The helper's spectra, on its one thread.
    spectral: Option<Spectral>,
}

impl Pipe {
    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn helper_spectral(&mut self, quality: Quality) -> &Spectral {
        self.spectral
            .get_or_insert_with(|| Spectral::for_quality(1, quality))
    }
}

/// What a turn of the worker came to.
#[derive(Debug)]
pub(super) enum Turn {
    Idle,
    Worked,
    Paused,
    /// Every window of the job is in.
    Complete(u64),
    Failed(u64, String),
}

/// What became of a pending window.
#[derive(Debug)]
enum Outcome {
    /// No deck plays its track any more.
    Gone,
    Failed(String),
    Added,
}

/// A pending window after its steps: the output's memory comes back.
#[derive(Debug)]
struct Finished {
    id: u64,
    k: usize,
    outcome: Outcome,
    times: Times,
    raw: Raw,
}

/// What the helper did beside the model.
#[derive(Debug, Default)]
struct Helped {
    finished: Option<Finished>,
    ahead: Option<Ahead>,
    busy: Duration,
}

/// The way back, the add and the publish of a pending window.
fn finish(
    running: &mut HashMap<u64, Running>,
    shared: &Mutex<LiveShared>,
    spectral: &Spectral,
    mut p: Pending,
) -> Finished {
    let outcome = running.get_mut(&p.id).map_or(Outcome::Gone, |run| {
        steps_after(run, shared, spectral, &mut p)
    });
    Finished {
        id: p.id,
        k: p.k,
        outcome,
        times: p.times,
        raw: p.raw,
    }
}

/// The way back, the add and the publish of `p`, timed.
fn steps_after(
    run: &mut Running,
    shared: &Mutex<LiveShared>,
    spectral: &Spectral,
    p: &mut Pending,
) -> Outcome {
    let began = Instant::now();
    let back = fades_separate::finish(spectral, &mut p.raw);
    p.times.inverse = began.elapsed();
    if let Err(why) = back {
        return Outcome::Failed(why);
    }
    let began = Instant::now();
    run.job.add(p.k, &p.raw.wave_stems);
    p.times.add = began.elapsed();
    let began = Instant::now();
    // The decks on the job now: one that joined while the window ran gets
    // the blocks it missed too.
    let sinks = current_sinks(shared, p.id).unwrap_or_else(|| std::mem::take(&mut p.sinks));
    publish(&mut run.job, &sinks);
    p.times.publish = began.elapsed();
    Outcome::Added
}

/// The helper's work: the pending window's steps, then the input of the
/// window ahead.
fn help(
    running: &mut HashMap<u64, Running>,
    shared: &Mutex<LiveShared>,
    spectral: &Spectral,
    pending: Option<Pending>,
    ahead: Option<(u64, usize)>,
) -> Helped {
    let qos = fades_separate::lower_for_helper();
    HELPER_QOS_SAID.call_once(|| {
        log::info!("realtime stems: the overlap helper runs at quality of service {qos}");
    });
    let began = Instant::now();
    let finished = pending.map(|p| finish(running, shared, spectral, p));
    let ahead = ahead.and_then(|(id, k)| {
        let run = running.get(&id)?;
        Some(Ahead {
            id,
            window: fades_separate::prepare(spectral, &run.job, k),
        })
    });
    Helped {
        finished,
        ahead,
        busy: began.elapsed(),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// The log line of a window's steps and the turn that finished it.
fn times_line(f: &Finished, cycle: Duration, helper: Option<Duration>) -> String {
    let t = f.times;
    let how = helper.map_or_else(
        || "serial".to_owned(),
        |busy| format!("overlapped, helper {:.0} ms", ms(busy)),
    );
    format!(
        "window {} of job {}: input {:.1} ms, spectrum {:.1} ms, model {:.0} ms, inverse {:.1} ms, add {:.1} ms, publish {:.1} ms; cycle {:.0} ms ({how})",
        f.k,
        f.id,
        ms(t.input),
        ms(t.spectrum),
        ms(t.model),
        ms(t.inverse),
        ms(t.add),
        ms(t.publish),
        ms(cycle),
    )
}

impl LiveWorker {
    /// Gives the window made ready ahead back to its job, so the choice
    /// that follows is made afresh (its input is used if it is chosen
    /// again); with `keep` false the input is dropped as well.
    pub(super) fn reopen_ahead(&mut self, keep: bool) {
        if let Some(ahead) = &self.pipe.ahead
            && let Some(run) = self.running.get_mut(&ahead.id)
        {
            run.job.give_back(ahead.window.k());
        }
        if !keep {
            self.pipe.ahead = None;
        }
    }

    /// Finishes the pending window on the worker, if there is one.
    pub(super) fn settle(&mut self, shared: &Mutex<LiveShared>, model: &mut impl Model) -> Turn {
        self.settle_since(shared, model, Instant::now())
    }

    /// [`Self::settle`] in a turn that began at `began` (for its cycle).
    fn settle_since(
        &mut self,
        shared: &Mutex<LiveShared>,
        model: &mut impl Model,
        began: Instant,
    ) -> Turn {
        let Some(pending) = self.pipe.pending.take() else {
            return Turn::Idle;
        };
        let finished = finish(&mut self.running, shared, model.spectral(), pending);
        let line = times_line(&finished, began.elapsed(), None);
        self.after(model, finished, &line)
    }

    /// The window `chosen` needs next, on Core ML: its model runs while the
    /// helper finishes the window before (with `overlap`), or then its
    /// steps follow on the worker.
    pub(super) fn turn(
        &mut self,
        shared: &Mutex<LiveShared>,
        model: &mut impl Model,
        chosen: Chosen,
        overlap: bool,
    ) -> Turn {
        let began = Instant::now();
        let id = chosen.id;
        let Some(run) = self.running.get_mut(&id) else {
            return Turn::Idle;
        };
        let Some(k) = run.job.next_window(Some(chosen.playhead_s)) else {
            // Every window is in or on its way.
            let complete = run.job.is_complete();
            return match self.settle(shared, model) {
                Turn::Idle if complete => Turn::Complete(id),
                turn => turn,
            };
        };
        let first = run.job.windows_done() == 0 && self.pipe.pending.is_none();
        if first {
            log::info!(
                "realtime stems: separating on the {} ({})",
                model.device(),
                if overlap { "overlapped" } else { "serial" }
            );
        }
        let window = match self.pipe.ahead.take() {
            Some(a)
                if a.id == id
                    && a.window.k() == k
                    && a.window.start() == run.job.window_start(k) =>
            {
                a.window
            }
            _ => fades_separate::prepare(model.spectral(), &run.job, k),
        };
        run.job.take(k);
        let ahead = if overlap {
            self.pick_ahead(shared, model.quality())
        } else {
            None
        };
        let mut raw = self.pipe.spare.take().unwrap_or_default();
        let phase = first.then(crate::memory::phase);
        let span = crate::spikes::span("stems window");
        let (predicted, model_took, helped) =
            self.beside(shared, model, &window, &mut raw, (overlap, ahead));
        drop(span);
        self.ran += 1;
        let (input, spectrum) = window.took();
        let pending = Pending {
            id,
            k,
            raw,
            sinks: chosen.sinks,
            times: Times {
                input,
                spectrum,
                model: model_took,
                ..Times::default()
            },
        };
        let mut turn = self.keep(shared, model, pending, predicted);
        let busy = helped.as_ref().map(|h| h.busy);
        let finished = helped.and_then(|helped| {
            self.pipe.ahead = helped.ahead;
            helped.finished
        });
        if let Some(finished) = finished {
            let line = times_line(&finished, began.elapsed(), busy);
            turn = match self.after(model, finished, &line) {
                Turn::Complete(done) => Turn::Complete(done),
                _ => turn,
            };
        }
        if !overlap && self.pipe.has_pending() {
            turn = self.settle_since(shared, model, began);
        }
        // At the end of all the turn's work (the steps after the model
        // too), so a dropout during any of it counts as the separator's.
        self.governor.ran(Instant::now());
        self.note(id, began.elapsed(), model.quality());
        if let Some(phase) = phase {
            phase.end("stems: first window");
        }
        turn
    }

    /// Runs the model on `window` into `raw`; with `overlap`, the helper
    /// meanwhile finishes the pending window and makes the input of the
    /// window `ahead`.
    fn beside(
        &mut self,
        shared: &Mutex<LiveShared>,
        model: &mut impl Model,
        window: &Window,
        raw: &mut Raw,
        (overlap, ahead): (bool, Option<(u64, usize)>),
    ) -> (Result<(), Failure>, Duration, Option<Helped>) {
        if !overlap {
            let started = Instant::now();
            return (model.predict(window, raw), started.elapsed(), None);
        }
        let pending = self.pipe.pending.take();
        let spectral = self.pipe.helper_spectral(model.quality());
        let running = &mut self.running;
        std::thread::scope(|s| {
            let helper = s.spawn(move || help(running, shared, spectral, pending, ahead));
            let started = Instant::now();
            let predicted = model.predict(window, raw);
            let took = started.elapsed();
            let helped = helper
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (predicted, took, Some(helped))
        })
    }

    /// Keeps a window the model ran as the pending one, or gives it back
    /// to its job when the model failed.
    fn keep(
        &mut self,
        shared: &Mutex<LiveShared>,
        model: &mut impl Model,
        mut pending: Pending,
        predicted: Result<(), Failure>,
    ) -> Turn {
        let failure = match predicted {
            Ok(()) => {
                if let Some(sinks) = current_sinks(shared, pending.id) {
                    pending.sinks = sinks;
                }
                self.pipe.pending = Some(pending);
                return Turn::Worked;
            }
            Err(failure) => failure,
        };
        let Pending { id, k, raw, .. } = pending;
        self.pipe.spare = Some(raw);
        if let Some(run) = self.running.get_mut(&id) {
            run.job.give_back(k);
        }
        match failure {
            Failure::Backend(why) => {
                model.give_up(&why);
                Turn::Worked
            }
            Failure::Fatal(e) if waits(&e) => {
                std::thread::sleep(MEMORY_WAIT);
                Turn::Paused
            }
            Failure::Fatal(e) => Turn::Failed(id, e.to_string()),
        }
    }

    /// Chooses the window after the one about to run and takes it, so the
    /// helper makes its input while the model runs.
    fn pick_ahead(&mut self, shared: &Mutex<LiveShared>, quality: Quality) -> Option<(u64, usize)> {
        let next = self.choose(shared, quality)?;
        let run = self.running.get_mut(&next.id)?;
        let k = run.job.next_window(Some(next.playhead_s))?;
        run.job.take(k);
        Some((next.id, k))
    }

    /// A finished window's outcome: logged, its output kept for the next
    /// window, a failure handed to the processor.
    fn after(&mut self, model: &mut impl Model, finished: Finished, line: &str) -> Turn {
        let Finished {
            id,
            k,
            outcome,
            raw,
            ..
        } = finished;
        self.pipe.spare = Some(raw);
        match outcome {
            Outcome::Gone => Turn::Worked,
            Outcome::Failed(why) => {
                if let Some(run) = self.running.get_mut(&id) {
                    run.job.give_back(k);
                }
                model.give_up(&why);
                Turn::Worked
            }
            Outcome::Added => {
                log::info!("realtime stems: {line}");
                let complete = self
                    .running
                    .get(&id)
                    .is_some_and(|run| run.job.is_complete());
                if complete {
                    Turn::Complete(id)
                } else {
                    Turn::Worked
                }
            }
        }
    }

    /// The turn's time, for the Performance test and the pace of the job.
    fn note(&mut self, id: u64, cycle: Duration, quality: Quality) {
        self.timed(cycle, quality);
        if let Some(run) = self.running.get_mut(&id) {
            run.working += cycle;
            if let Some(line) =
                super::pace_line(run.job.windows_done(), run.job.windows(), run.working)
            {
                log::info!("realtime stems: {line}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
