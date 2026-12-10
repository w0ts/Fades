//! Phase C: the memory the test leaves. Not a step of its own: the runner
//! asks the system every 100 ms through phases A and B and keeps the least
//! it was told (what the app could still take with 4 decks and stems loaded
//! and a separation running) and the app's footprint at its highest.

use std::time::{Duration, Instant};

use fades_capability::MemoryResult;

const MIB: u64 = 1 << 20;

/// How often the system is asked.
pub const EVERY: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, Default)]
pub struct Sampler {
    least_available: Option<u64>,
    peak_footprint: Option<u64>,
    last: Option<Instant>,
}

impl Sampler {
    /// Whether it is time to ask again.
    pub fn due(&self, now: Instant) -> bool {
        self.last.is_none_or(|l| now.duration_since(l) >= EVERY)
    }

    /// Takes what the system said at `now`.
    pub fn observe(&mut self, now: Instant, available: Option<u64>, footprint: Option<u64>) {
        self.last = Some(now);
        if let Some(a) = available {
            self.least_available = Some(self.least_available.map_or(a, |l| l.min(a)));
        }
        if let Some(f) = footprint {
            self.peak_footprint = Some(self.peak_footprint.map_or(f, |p| p.max(f)));
        }
    }

    pub fn result(&self) -> MemoryResult {
        let mib = |bytes: u64| u32::try_from(bytes / MIB).unwrap_or(u32::MAX);
        MemoryResult {
            free_mib: self.least_available.map(mib),
            footprint_peak_mib: self.peak_footprint.map(mib),
        }
    }
}

/// Asks the system now: the memory the app may still use (iOS only) and its
/// footprint (Apple systems).
pub fn read() -> (Option<u64>, Option<u64>) {
    (
        crate::memory::available(),
        fades_separate::probe::footprint().map(|f| f.current),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_the_least_free_and_the_highest_footprint() {
        let t = Instant::now();
        let mut s = Sampler::default();
        assert!(s.due(t));
        s.observe(t, Some(2000 * MIB), Some(900 * MIB));
        s.observe(t, Some(1500 * MIB), Some(1400 * MIB));
        s.observe(t, Some(1800 * MIB), Some(1000 * MIB));
        let r = s.result();
        assert_eq!(r.free_mib, Some(1500));
        assert_eq!(r.footprint_peak_mib, Some(1400));
        assert!(!s.due(t + Duration::from_millis(99)));
        assert!(s.due(t + EVERY));
    }

    #[test]
    fn a_system_that_does_not_tell_leaves_nothing() {
        let mut s = Sampler::default();
        s.observe(Instant::now(), None, None);
        assert_eq!(s.result(), MemoryResult::default());
    }
}
