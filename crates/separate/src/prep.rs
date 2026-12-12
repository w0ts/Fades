//! How long the work around the model takes: the spectrum before a window
//! and the way back after it. The latest figures of each are kept, so the
//! window's log line (`coreml`) can say how much of a window is not the model.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static SPECTRUM_US: AtomicU64 = AtomicU64::new(0);
static INVERSE_US: AtomicU64 = AtomicU64::new(0);

/// Who hears where the separator's phases begin and end (the app's
/// Diagnose recorder): the phase's name, true at its start, false at its end.
static PHASE_HOOK: OnceLock<fn(&'static str, bool)> = OnceLock::new();

/// Sets the phase hook, once for the process (a second call is ignored).
pub fn set_phase_hook(hook: fn(&'static str, bool)) {
    let _ = PHASE_HOOK.set(hook);
}

/// A phase of a window: told to the hook at its creation and at its drop.
pub(crate) struct Phase(&'static str);

impl Phase {
    pub(crate) fn begin(name: &'static str) -> Self {
        if let Some(hook) = PHASE_HOOK.get() {
            hook(name, true);
        }
        Self(name)
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        if let Some(hook) = PHASE_HOOK.get() {
            hook(self.0, false);
        }
    }
}

fn micros(took: Duration) -> u64 {
    u64::try_from(took.as_micros()).unwrap_or(u64::MAX)
}

/// The spectrum of a window took `took`.
pub fn record_spectrum(took: Duration) {
    SPECTRUM_US.store(micros(took), Ordering::Relaxed);
}

/// The way back of a window took `took`.
pub fn record_inverse(took: Duration) {
    INVERSE_US.store(micros(took), Ordering::Relaxed);
}

/// The latest spectrum and way back, in seconds.
#[cfg(any(test, target_os = "macos", target_os = "ios"))]
pub fn latest() -> (f64, f64) {
    let seconds = |us: &AtomicU64| us.load(Ordering::Relaxed) as f64 / 1e6;
    (seconds(&SPECTRUM_US), seconds(&INVERSE_US))
}

/// "spectrum 0.012 s, inverse 0.009 s" for a log line.
#[cfg(any(test, target_os = "macos", target_os = "ios"))]
pub fn describe(spectrum: f64, inverse: f64) -> String {
    format!("spectrum {spectrum:.3} s, inverse {inverse:.3} s")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_figures_are_read_back_in_seconds() {
        record_spectrum(Duration::from_millis(12));
        record_inverse(Duration::from_micros(9_500));
        let (spectrum, inverse) = latest();
        assert!((spectrum - 0.012).abs() < 1e-9);
        assert!((inverse - 0.0095).abs() < 1e-9);
    }

    #[test]
    fn a_phase_is_told_to_the_hook_at_its_start_and_its_end() {
        use std::sync::atomic::AtomicU32;
        static BEGUN: AtomicU32 = AtomicU32::new(0);
        static ENDED: AtomicU32 = AtomicU32::new(0);
        fn hook(name: &'static str, begin: bool) {
            if name == "test phase" {
                let count = if begin { &BEGUN } else { &ENDED };
                count.fetch_add(1, Ordering::Relaxed);
            }
        }
        set_phase_hook(hook);
        let phase = Phase::begin("test phase");
        assert_eq!(BEGUN.load(Ordering::Relaxed), 1);
        assert_eq!(ENDED.load(Ordering::Relaxed), 0);
        drop(phase);
        assert_eq!(ENDED.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_line_reads_to_the_millisecond() {
        assert_eq!(
            describe(0.0123, 0.0091),
            "spectrum 0.012 s, inverse 0.009 s"
        );
    }
}
