//! How an output stream ends: closed without waiting on the device for good,
//! retired so that one that will not close never plays the engine again, and
//! noticed when it stops without a word.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long a close is waited for before the next stream is opened anyway.
/// Closing takes a few milliseconds; with the device gone it can block for
/// good (seen at quit, 2026-12-09).
pub(crate) const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// Without a callback for this long the stream has stopped.
const SILENT: Duration = Duration::from_secs(3);
/// The most one look adds to that: after the computer slept, or a screen
/// that stood still, the stream gets time to call again.
const LOOK: Duration = Duration::from_millis(500);

/// Whether a stream may still play the engine: shared by its callbacks.
#[derive(Debug, Clone)]
pub(crate) struct Live(Arc<AtomicBool>);

impl Live {
    pub(crate) fn new() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }

    pub(crate) fn on(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    fn retire(&self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// An open output stream. Dropped, it stops, which can wait on the device:
/// `close` does that on a thread of its own.
pub(crate) struct Output {
    pub(crate) _stream: cpal::Stream,
    pub(crate) live: Live,
}

/// The streams of an engine, its output and its input.
pub(crate) type Streams = (Option<Output>, Option<cpal::Stream>);

/// Closes the streams, waiting at most `wait`. From here on the output plays
/// silence and reports nothing, whether it closes or not: a stream that
/// comes back late must not play beside the next one.
pub(crate) fn close(streams: Streams, wait: Duration) {
    if let Some(output) = &streams.0 {
        output.live.retire();
    }
    if streams.0.is_none() && streams.1.is_none() {
        return;
    }
    if !end_aside(streams, wait) && !wait.is_zero() {
        log::warn!(
            "audio: the old stream did not close within {} s; going on without it",
            wait.as_secs()
        );
    }
}

/// Drops `what` on a thread of its own and waits at most `wait` for it.
/// Whether it was done by then. A thread that never returns does not hold
/// the process.
fn end_aside<T: Send + 'static>(what: T, wait: Duration) -> bool {
    let (done, ended) = mpsc::channel::<()>();
    let closing = std::thread::Builder::new()
        .name("audio-close".to_owned())
        .spawn(move || {
            drop(what);
            drop(done);
        });
    if let Err(e) = closing {
        log::warn!("audio: could not close the streams on their own thread: {e}");
        return true;
    }
    ended.recv_timeout(wait) == Err(RecvTimeoutError::Disconnected)
}

/// Notices a stream whose callbacks stopped though no error came.
#[derive(Debug, Default)]
pub(crate) struct CallbackWatch {
    last: Option<(u64, Instant)>,
    silent: Duration,
}

impl CallbackWatch {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// `callbacks` counted at `now`: whether none came for `SILENT`.
    pub(crate) fn stopped(&mut self, callbacks: u64, now: Instant) -> bool {
        let silent = match self.last {
            Some((seen, at)) if seen == callbacks => {
                self.silent + now.saturating_duration_since(at).min(LOOK)
            }
            _ => Duration::ZERO,
        };
        self.last = Some((callbacks, now));
        self.silent = silent;
        silent >= SILENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    /// Blocks when dropped, until told to go on.
    struct Stuck(Receiver<()>);

    impl Drop for Stuck {
        fn drop(&mut self) {
            let _ = self.0.recv();
        }
    }

    #[test]
    fn a_close_that_blocks_is_left_behind() {
        let (go_on, blocked) = channel();
        let began = Instant::now();
        assert!(!end_aside(Stuck(blocked), Duration::from_millis(50)));
        assert!(began.elapsed() < Duration::from_secs(5), "it did not wait");
        drop(go_on);
        assert!(end_aside((), Duration::from_secs(5)), "a quick one is done");
    }

    #[test]
    fn a_retired_stream_is_no_longer_live() {
        let live = Live::new();
        let in_the_callback = live.clone();
        assert!(in_the_callback.on());
        live.retire();
        assert!(!in_the_callback.on());
    }

    #[test]
    fn a_stream_without_callbacks_is_noticed_after_a_while() {
        let mut watch = CallbackWatch::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        for k in 0..20 {
            assert!(!watch.stopped(k, at(k * 250)), "it calls");
        }
        let stopped = (20..60).find(|&k| watch.stopped(19, at(k * 250)));
        assert_eq!(stopped, Some(31), "3 s after the last callback");
        assert!(!watch.stopped(20, at(20_000)), "it calls again");
    }

    #[test]
    fn a_long_gap_between_two_looks_is_not_a_stopped_stream() {
        let mut watch = CallbackWatch::default();
        let start = Instant::now();
        assert!(!watch.stopped(5, start));
        let after_sleep = start + Duration::from_secs(3600);
        assert!(!watch.stopped(5, after_sleep), "the computer slept");
        assert!(!watch.stopped(6, after_sleep + Duration::from_millis(100)));
    }
}
