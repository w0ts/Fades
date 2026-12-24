//! How long the separator spends inside the model, for a "stems busy"
//! meter. This is the time the model's run call is in progress (Core ML,
//! `DirectML` or the processor), added up over every separator of the
//! process. It is not a measure of the graphics processor: Apple offers no
//! public per-process GPU utilisation, so a share of wall time spent in the
//! run call is the honest figure to show.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

static BUSY_NS: AtomicU64 = AtomicU64::new(0);
/// Whether the last model run was on a graphics processor.
static ON_GPU: AtomicBool = AtomicBool::new(false);

/// How long a reported window still counts as the separator's pace.
const SPEED_FRESH_MS: u64 = 15_000;

/// How many times faster than real time the last finished window ran
/// (`f32` bits; hop over window time).
static SPEED_BITS: AtomicU32 = AtomicU32::new(0);
/// When it was reported, in ms after the first report plus one (0: never).
static SPEED_AT_MS: AtomicU64 = AtomicU64::new(0);
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Adds `ns` nanoseconds of model time.
fn add(ns: u64) {
    BUSY_NS.fetch_add(ns, Ordering::Relaxed);
}

/// The total nanoseconds spent in the model's run call since the process
/// started. Two readings a second apart give the busy share of that second.
pub fn busy_ns() -> u64 {
    BUSY_NS.load(Ordering::Relaxed)
}

/// Whether the last model run was on a graphics processor (Core ML or a
/// provider of that name), not the processor: what the meter calls itself.
pub fn on_gpu() -> bool {
    ON_GPU.load(Ordering::Relaxed)
}

/// Hop time over window time: how many times faster than real time a
/// window that took `window_ns` and advances the audio by `hop_ns` runs
/// (`None` when either is zero).
fn speed_of(window_ns: u64, hop_ns: u64) -> Option<f32> {
    (window_ns > 0 && hop_ns > 0).then_some((hop_ns as f64 / window_ns as f64) as f32)
}

/// Whether a report made at `at_ms` still counts at `now_ms` (0: never).
fn is_fresh(at_ms: u64, now_ms: u64) -> bool {
    at_ms != 0 && now_ms.saturating_sub(at_ms) <= SPEED_FRESH_MS
}

fn now_ms() -> u64 {
    let epoch = EPOCH.get_or_init(Instant::now);
    u64::try_from(epoch.elapsed().as_millis())
        .unwrap_or(u64::MAX - 1)
        .saturating_add(1)
}

/// Reports a finished window: the whole of it (spectra, model, overlap-add),
/// `window` of wall time for `hop` of audio.
pub fn note_window(window: Duration, hop: Duration) {
    let ns = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
    if let Some(speed) = speed_of(ns(window), ns(hop)) {
        SPEED_BITS.store(speed.to_bits(), Ordering::Relaxed);
        SPEED_AT_MS.store(now_ms(), Ordering::Relaxed);
    }
}

/// How many times faster than real time the separator made the stems of the
/// latest finished window (`None`: no window in the last 15 s).
pub fn stem_speed() -> Option<f32> {
    is_fresh(SPEED_AT_MS.load(Ordering::Relaxed), now_ms())
        .then(|| f32::from_bits(SPEED_BITS.load(Ordering::Relaxed)))
}

/// Counts the time from its creation to its drop as model time.
pub(crate) struct Span(Instant);

impl Span {
    /// `gpu`: the run is on a graphics processor.
    pub(crate) fn start(gpu: bool) -> Self {
        ON_GPU.store(gpu, Ordering::Relaxed);
        Self(Instant::now())
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        add(u64::try_from(self.0.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_adds_its_duration_to_the_total() {
        let before = busy_ns();
        {
            let _span = Span::start(true);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(busy_ns() >= before + 4_000_000);
        assert!(on_gpu());
    }

    #[test]
    fn speed_is_hop_over_window() {
        assert_eq!(speed_of(1_000, 4_500), Some(4.5));
        assert_eq!(speed_of(0, 4_500), None);
        assert_eq!(speed_of(1_000, 0), None);
    }

    #[test]
    fn a_report_goes_stale_after_fifteen_seconds() {
        assert!(!is_fresh(0, 1_000));
        assert!(is_fresh(1_000, 16_000));
        assert!(!is_fresh(1_000, 16_001));
    }

    #[test]
    fn a_noted_window_is_the_speed_until_it_goes_stale() {
        note_window(Duration::from_millis(500), Duration::from_millis(2_000));
        assert_eq!(stem_speed(), Some(4.0));
    }
}
