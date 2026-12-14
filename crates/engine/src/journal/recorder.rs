//! The set recorder's thread: empties a capture's rings every few
//! milliseconds, so they never fill, and gathers the stamped moves.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use super::{Capture, CaptureError, Stamped};
use crate::CommandSender;

/// How often the thread empties the rings: the tap holds many seconds of
/// the busiest controls at this pace.
const PACE: Duration = Duration::from_millis(10);
/// How long a stop waits for the audio thread to take the journal off
/// (a stream gone stops the callbacks: the moves sent before are kept
/// anyway, stamped when the stream renders again or dropped at the wait's
/// end).
const STOP_WAIT: Duration = Duration::from_secs(2);

/// What a recording gathered.
#[derive(Debug, Default)]
pub struct Recorded {
    pub moves: Vec<Stamped>,
    pub rate: Option<u32>,
    /// Moves or counts lost to a full ring: the recording misses some.
    pub dropped: u64,
    /// The stop was not seen by the audio thread in time (no stream):
    /// the last moves may be missing.
    pub cut_short: bool,
}

/// A running recording.
#[derive(Debug)]
pub struct Recorder {
    sender: CommandSender,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Recorded>>,
}

impl Recorder {
    /// Starts capturing what goes through `sender`, on a thread of its own.
    ///
    /// # Errors
    /// The queue is full, a capture already runs, or the thread cannot
    /// start.
    pub fn start(sender: &CommandSender) -> Result<Self, CaptureError> {
        let capture = Capture::start(sender)?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("set recorder".into())
            .spawn(move || gather(capture, &flag));
        match spawned {
            Ok(thread) => Ok(Self {
                sender: sender.clone(),
                stop,
                thread: Some(thread),
            }),
            Err(e) => {
                log::warn!("set recorder: the thread cannot start: {e}");
                Err(CaptureError::NoThread)
            }
        }
    }

    /// Stops the recording and returns what it gathered.
    ///
    /// # Errors
    /// The queue is full: the recording goes on, try again.
    pub fn stop(mut self) -> Result<Recorded, (Self, CaptureError)> {
        if let Err(e) = Capture::close(&self.sender) {
            return Err((self, e));
        }
        self.stop.store(true, Ordering::Relaxed);
        let Some(thread) = self.thread.take() else {
            return Ok(Recorded::default());
        };
        Ok(thread.join().unwrap_or_else(|_| {
            log::warn!("set recorder: the thread panicked");
            Recorded::default()
        }))
    }
}

impl Drop for Recorder {
    /// A recording dropped without a stop closes its tap (best effort) and
    /// lets its thread end.
    fn drop(&mut self) {
        if self.thread.is_some() {
            if let Err(e) = Capture::close(&self.sender) {
                log::warn!("set recorder: not closed on drop: {e}");
            }
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn gather(mut capture: Capture, stop: &AtomicBool) -> Recorded {
    let mut moves = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        capture.drain(&mut moves);
        std::thread::sleep(PACE);
    }
    let waited = std::time::Instant::now();
    loop {
        capture.drain(&mut moves);
        if capture.finished() {
            break;
        }
        if waited.elapsed() > STOP_WAIT {
            log::warn!("set recorder: the audio thread did not take the stop in time");
            return Recorded {
                moves,
                rate: capture.rate(),
                dropped: capture.dropped(),
                cut_short: true,
            };
        }
        std::thread::sleep(PACE);
    }
    Recorded {
        moves,
        rate: capture.rate(),
        dropped: capture.dropped(),
        cut_short: false,
    }
}
