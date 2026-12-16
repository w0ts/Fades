//! One piece of work off the UI thread; its answer is polled.

use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Debug)]
pub struct Task<T> {
    answer: Receiver<T>,
}

impl<T: Send + 'static> Task<T> {
    pub fn spawn(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, answer) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // Nobody waits any more when the page is gone.
                let _ = tx.send(work());
            });
        if let Err(e) = spawned {
            log::warn!("cannot start {name}: {e}");
        }
        Self { answer }
    }

    /// The answer once it is there; `Err(())` when the work died without one.
    pub fn poll(&self) -> Result<Option<T>, ()> {
        match self.answer.try_recv() {
            Ok(answer) => Ok(Some(answer)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(()),
        }
    }
}
