//! The library's slimming after an update (`fades_syncdata::compact`): on a
//! thread of its own, only while nothing happens, and stopped by the first
//! thing that does. A stopped run takes up what is left at the next quiet
//! moment; the screen never waits for it.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use fades_engine::EngineState;
use fades_syncdata::compact::{self, Outcome, Stop};

use crate::App;

/// How long nobody has touched the app before a run starts.
const QUIET: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
pub(crate) enum Compaction {
    #[default]
    Waiting,
    Running {
        stop: Arc<Stop>,
        done: Receiver<Outcome>,
    },
    /// Nothing more to do in this run of the app.
    Over,
}

/// Whether the library may be worked on: nothing plays, records, syncs or
/// runs in the background, and nobody has touched the app for a while.
fn may_run(untouched: Duration, busy: &[bool]) -> bool {
    untouched >= QUIET && !busy.contains(&true)
}

impl App {
    #[cfg(test)]
    pub(crate) fn compaction_over(&self) -> bool {
        matches!(self.housekeeping.compaction, Compaction::Over)
    }

    pub(crate) fn compaction_runs(&self) -> bool {
        matches!(self.housekeeping.compaction, Compaction::Running { .. })
    }

    pub(crate) fn update_compaction(&mut self, state: &EngineState) {
        if matches!(self.housekeeping.compaction, Compaction::Over) {
            return;
        }
        let may = may_run(
            self.idle.untouched(),
            &[
                state.decks.iter().any(|d| d.playing),
                self.decks.iter().any(crate::deck_view::DeckView::is_busy),
                self.recorder.recording(),
                !self.browser.running_tasks().is_empty(),
                self.sync.borrow().busy(),
                self.wifi.borrow().pulling(),
                !self.moving.is_idle(),
            ],
        );
        match &self.housekeeping.compaction {
            Compaction::Waiting if may => self.start_compaction(),
            Compaction::Running { stop, done } => {
                if !may {
                    stop.stop();
                }
                match done.try_recv() {
                    Ok(outcome) => self.end_compaction(&outcome),
                    Err(TryRecvError::Disconnected) => {
                        self.end_compaction(&Outcome::Failed("its thread stopped".into()));
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            Compaction::Waiting | Compaction::Over => {}
        }
    }

    fn start_compaction(&mut self) {
        // A library in memory has no file to slim.
        let Some(path) = self.browser.library().and_then(|lib| lib.file_path()) else {
            self.housekeeping.compaction = Compaction::Over;
            return;
        };
        if let Some(lib) = self.browser.library()
            && let Err(e) = compact::ask_to_yield(lib)
        {
            log::warn!("library: not slimmed: {e}");
            self.housekeeping.compaction = Compaction::Over;
            return;
        }
        self.browser.hold_background(true);
        let stop = Arc::new(Stop::default());
        let (tx, done) = mpsc::channel();
        let theirs = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("library compaction".into())
            .spawn(move || {
                let outcome = compact::run(&path, &theirs, crate::wifi_sync::space::free_bytes);
                drop(tx.send(outcome));
            });
        if let Err(e) = spawned {
            log::warn!("library: cannot start the slimming: {e}");
        }
        self.housekeeping.compaction = Compaction::Running { stop, done };
    }

    fn end_compaction(&mut self, outcome: &Outcome) {
        if let Some(lib) = self.browser.library()
            && let Err(e) = compact::stop_asking(lib)
        {
            log::warn!("library: {e}");
        }
        self.browser.hold_background(false);
        self.housekeeping.compaction = match outcome {
            Outcome::Stopped => {
                // Another quiet while first.
                self.idle.touch();
                Compaction::Waiting
            }
            Outcome::Done(report) => {
                log::info!("library: slimmed: {report:?}");
                Compaction::Over
            }
            Outcome::NoRoom { needed } => {
                log::warn!(
                    "library: not slimmed, it needs {} MB of free disk",
                    needed >> 20
                );
                Compaction::Over
            }
            Outcome::Failed(e) => {
                log::warn!("library: not slimmed: {e}");
                Compaction::Over
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_needs_quiet_and_nothing_at_work() {
        assert!(may_run(QUIET, &[false, false]));
        assert!(!may_run(QUIET / 2, &[false]));
        assert!(!may_run(QUIET, &[false, true]));
    }
}
