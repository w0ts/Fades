//! What the output stream does when its device or its render goes wrong:
//! which stream errors mean the stream has stopped (so the app reopens it),
//! and a guard that keeps a panic in the render from taking the app down.
//!
//! A panic must not leave the audio callback: it would unwind into the
//! system's audio thread, which ends the process.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cpal::ErrorKind;

/// Callbacks in a row whose render may panic before the stream gives up and
/// plays silence until the engine is restarted.
pub(crate) const PANICS_BEFORE_SILENCE: u32 = 8;

thread_local! {
    static RENDERING: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is inside the audio callback's render: a panic hook
/// keeps its work short there (no backtrace), as the audio waits for it.
pub fn in_audio_render() -> bool {
    RENDERING.with(Cell::get)
}

/// Marks this thread as one that only renders audio (a channel worker):
/// `in_audio_render` holds for the rest of its life.
pub(crate) fn mark_audio_render() {
    RENDERING.set(true);
}

/// Whether a stream error means the stream no longer plays: its device went
/// away, or the device's sample rate changed under it (the stream is paused
/// then and has to be opened again).
pub(crate) fn stops_stream(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
    )
}

/// Runs the render of each callback and catches its panics: the callback
/// that panicked plays silence, and after `PANICS_BEFORE_SILENCE` in a row
/// the render is given up and `failed` is raised for the app to restart the
/// engine.
pub(crate) struct RenderGuard {
    panics: u32,
    failed: Arc<AtomicBool>,
}

impl RenderGuard {
    pub(crate) fn new(failed: Arc<AtomicBool>) -> Self {
        Self { panics: 0, failed }
    }

    pub(crate) fn render(&mut self, out: &mut [f32], render: impl FnOnce(&mut [f32])) {
        if self.failed.load(Ordering::Relaxed) {
            out.fill(0.0);
            return;
        }
        RENDERING.set(true);
        let rendered = catch_unwind(AssertUnwindSafe(|| render(out))).is_ok();
        RENDERING.set(false);
        if rendered {
            self.panics = 0;
            return;
        }
        out.fill(0.0);
        self.panics += 1;
        if self.panics >= PANICS_BEFORE_SILENCE {
            self.give_up("the audio render keeps failing");
        }
    }

    /// Gives the render up, for `why` (logged once): silence from the next
    /// callback on, and `failed` raised for the app to restart the engine.
    pub(crate) fn give_up(&self, why: &str) {
        if !self.failed.swap(true, Ordering::Relaxed) {
            log::error!("{why}: silence until the audio restarts");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_render_plays_silence_and_the_next_one_plays_again() {
        let failed = Arc::new(AtomicBool::new(false));
        let mut guard = RenderGuard::new(Arc::clone(&failed));
        let mut out = [0.5f32; 4];
        let mut inside = false;
        guard.render(&mut out, |o| {
            inside = in_audio_render();
            o[0] = 1.0;
            panic!("render bug");
        });
        assert!(inside && !in_audio_render(), "known only inside the render");
        assert_eq!(out, [0.0; 4], "a failed callback is silent");
        guard.render(&mut out, |o| o.fill(0.25));
        assert_eq!(out, [0.25; 4], "the next callback renders again");
        assert!(!failed.load(Ordering::Relaxed));
    }

    #[test]
    fn a_render_that_keeps_panicking_is_given_up() {
        let failed = Arc::new(AtomicBool::new(false));
        let mut guard = RenderGuard::new(Arc::clone(&failed));
        let mut out = [0.5f32; 2];
        for _ in 0..PANICS_BEFORE_SILENCE {
            guard.render(&mut out, |_| panic!("render bug"));
        }
        assert!(failed.load(Ordering::Relaxed));
        guard.render(&mut out, |o| o.fill(1.0));
        assert_eq!(out, [0.0; 2], "given up: silence, the render is not called");
    }

    #[test]
    fn a_render_given_up_is_not_called_again() {
        let failed = Arc::new(AtomicBool::new(false));
        let mut guard = RenderGuard::new(Arc::clone(&failed));
        guard.give_up("a channel is out for good");
        assert!(
            failed.load(Ordering::Relaxed),
            "the app restarts the engine"
        );
        let mut out = [0.5f32; 2];
        guard.render(&mut out, |o| o.fill(1.0));
        assert_eq!(out, [0.0; 2]);
    }

    #[test]
    fn a_lost_device_or_a_rate_change_stops_the_stream() {
        assert!(stops_stream(ErrorKind::DeviceNotAvailable));
        assert!(stops_stream(ErrorKind::StreamInvalidated));
        assert!(!stops_stream(ErrorKind::Xrun));
        assert!(!stops_stream(ErrorKind::DeviceChanged));
    }
}
