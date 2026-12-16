//! Lookups in the background: a run on its own thread, and single requests (a
//! release for the review) that must not hold up the window.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use fades_library::retag::release::Query;
use fades_library::retag::run::{self, Event, Setup};

/// A running lookup.
#[derive(Debug)]
pub struct Job {
    events: Receiver<Event>,
    stop: Arc<AtomicBool>,
    /// Done, total, and the track asked last.
    pub progress: (usize, usize, String),
    /// The track asked about from its menu alone: its answer is reported.
    pub single: Option<i64>,
    pub started: std::time::Instant,
}

impl Job {
    pub fn start(
        todo: Vec<(i64, Query)>,
        setup: Setup,
        ctx: Option<eframe::egui::Context>,
    ) -> Self {
        let (tx, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let total = todo.len();
        let single = (total == 1).then(|| todo[0].0);
        let flag = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("retag".into())
            .spawn(move || {
                run::run(todo, setup, flag, tx);
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot start the lookup: {e}");
        }
        Self {
            events,
            stop,
            progress: (0, total, String::new()),
            single,
            started: std::time::Instant::now(),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// The events so far, and whether the run is still going (its thread may
    /// also end without a [`Event::Finished`] if it died).
    pub fn poll(&mut self) -> (Vec<Event>, bool) {
        let mut out = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    if let Event::Progress { done, total, what } = &event {
                        self.progress = (*done, *total, what.clone());
                    }
                    out.push(event);
                }
                Err(TryRecvError::Empty) => return (out, true),
                Err(TryRecvError::Disconnected) => return (out, false),
            }
        }
    }
}

/// One request on a thread of its own; its answer is read once.
#[derive(Debug)]
pub struct Fetch<T> {
    answer: Receiver<T>,
}

impl<T: Send + 'static> Fetch<T> {
    pub fn start(
        ctx: Option<eframe::egui::Context>,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Self {
        let (tx, answer) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("retag-fetch".into())
            .spawn(move || {
                // The window may be gone by now: nobody to tell.
                tx.send(work()).ok();
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot start the request: {e}");
        }
        Self { answer }
    }

    /// The answer when it has come; `Err` when the request died.
    pub fn poll(&self) -> Result<Option<T>, ()> {
        match self.answer.try_recv() {
            Ok(answer) => Ok(Some(answer)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetch_answers_once() {
        let fetch = Fetch::start(None, || 7);
        let start = std::time::Instant::now();
        let got = loop {
            if let Some(v) = fetch.poll().unwrap() {
                break v;
            }
            assert!(start.elapsed().as_secs() < 5);
            std::thread::yield_now();
        };
        assert_eq!(got, 7);
    }
}
