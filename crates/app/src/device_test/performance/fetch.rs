//! The setup's one download: the models in a row on one thread, each
//! verified by its SHA-256 (`fades_separate::fetch`), each skippable while it
//! arrives. What is fetched and how is a [`Fetcher`], so a test uses a fake
//! and no file is ever downloaded by it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use super::flow::Model;

/// What fetches one model: `progress` is told 0 to 1; the transfer stops
/// when `cancel` is set. `Err` is what to show of a failure.
pub trait Fetcher: Send + Sync {
    fn fetch(
        &self,
        model: Model,
        progress: &mut dyn FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<(), String>;
}

/// What the download says.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Progress(Model, f32),
    Done(Model, Result<(), String>),
}

/// The download running on its thread.
#[derive(Debug)]
pub struct Downloads {
    rx: Receiver<Update>,
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
struct Shared {
    /// The model whose transfer runs now.
    current: Mutex<Option<Model>>,
    cancel: AtomicBool,
    /// Models the person skipped: not started, or stopped.
    skipped: Mutex<Vec<Model>>,
}

impl Shared {
    fn skipped(&self, model: Model) -> bool {
        self.skipped.lock().is_ok_and(|s| s.contains(&model))
    }
}

impl Downloads {
    /// Starts fetching `models`, in order; `wake` asks the screen to draw.
    pub fn start(
        models: Vec<Model>,
        fetcher: Arc<dyn Fetcher>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let thread = Arc::clone(&shared);
        let failed = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("onboarding-download".to_owned())
            .spawn(move || {
                for model in models {
                    if thread.skipped(model) {
                        continue;
                    }
                    if let Ok(mut c) = thread.current.lock() {
                        *c = Some(model);
                    }
                    thread.cancel.store(false, Ordering::Relaxed);
                    let mut progress = |f: f32| {
                        drop(tx.send(Update::Progress(model, f)));
                        wake();
                    };
                    let result = fetcher.fetch(model, &mut progress, &thread.cancel);
                    if let Ok(mut c) = thread.current.lock() {
                        *c = None;
                    }
                    // A skipped model's stop is not a failure to report.
                    if !thread.skipped(model) {
                        drop(tx.send(Update::Done(model, result)));
                    }
                    wake();
                }
            });
        if let Err(e) = spawned {
            log::error!("onboarding: the download thread did not start: {e}");
            drop(failed.send(Update::Done(Model::StemFast, Err(e.to_string()))));
        }
        Self { rx, shared }
    }

    /// Leaves `model` out: stops it if it arrives now.
    pub fn skip(&self, model: Model) {
        if let Ok(mut s) = self.shared.skipped.lock() {
            s.push(model);
        }
        if self.shared.current.lock().is_ok_and(|c| *c == Some(model)) {
            self.shared.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// What arrived since the last time; the end is when the thread has
    /// nothing more to say.
    pub fn poll(&self) -> Vec<Update> {
        let mut updates = Vec::new();
        while let Ok(u) = self.rx.try_recv() {
            updates.push(u);
        }
        updates
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Instant models: the ones named fail.
    pub(crate) struct Fake {
        pub fail: Vec<Model>,
    }

    impl Fetcher for Fake {
        fn fetch(
            &self,
            model: Model,
            progress: &mut dyn FnMut(f32),
            _cancel: &AtomicBool,
        ) -> Result<(), String> {
            progress(0.5);
            if self.fail.contains(&model) {
                Err("no network".into())
            } else {
                Ok(())
            }
        }
    }

    fn drain(d: &Downloads, until: usize) -> Vec<Update> {
        let start = Instant::now();
        let mut all = Vec::new();
        while all.iter().filter(|u| matches!(u, Update::Done(..))).count() < until
            && start.elapsed() < Duration::from_secs(5)
        {
            all.extend(d.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn models_come_in_order_and_a_failure_does_not_stop_the_rest() {
        let fetcher = Arc::new(Fake {
            fail: vec![Model::StemFast],
        });
        let d = Downloads::start(
            vec![Model::StemFast, Model::StemBest, Model::CoreMl],
            fetcher,
            || {},
        );
        let all = drain(&d, 3);
        let done: Vec<_> = all
            .iter()
            .filter_map(|u| match u {
                Update::Done(m, r) => Some((*m, r.is_ok())),
                Update::Progress(..) => None,
            })
            .collect();
        assert_eq!(
            done,
            [
                (Model::StemFast, false),
                (Model::StemBest, true),
                (Model::CoreMl, true)
            ]
        );
        assert!(all.contains(&Update::Progress(Model::StemBest, 0.5)));
    }

    /// Waits for the cancel flag, as a real transfer would.
    struct Slow;

    impl Fetcher for Slow {
        fn fetch(
            &self,
            _model: Model,
            progress: &mut dyn FnMut(f32),
            cancel: &AtomicBool,
        ) -> Result<(), String> {
            progress(0.1);
            let start = Instant::now();
            while !cancel.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err("cancelled".into())
        }
    }

    #[test]
    fn a_skipped_model_stops_and_is_not_reported_as_a_failure() {
        let d = Downloads::start(
            vec![Model::StemFast, Model::StemBest],
            Arc::new(Slow),
            || {},
        );
        let start = Instant::now();
        let mut seen = Vec::new();
        while !seen.contains(&Update::Progress(Model::StemFast, 0.1))
            && start.elapsed() < Duration::from_secs(5)
        {
            seen.extend(d.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        d.skip(Model::StemFast);
        d.skip(Model::StemBest);
        std::thread::sleep(Duration::from_millis(200));
        seen.extend(d.poll());
        assert!(
            !seen.iter().any(|u| matches!(u, Update::Done(..))),
            "{seen:?}"
        );
    }
}
