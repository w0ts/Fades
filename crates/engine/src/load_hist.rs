//! How the audio callback's load was spread: a count of callbacks per slice
//! of their budget. The audio thread adds to it with one relaxed atomic add
//! (`AtomicLoadHist::record`); a reader takes two snapshots and looks at what
//! lies between (`LoadHistogram::since`), which is how the device test
//! measures the real callback over one phase, p99 included, without any
//! list of timings in the callback.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Slices of the budget counted, the last one holding everything above.
pub const BUCKETS: usize = 64;
/// A slice's width in permille of the callback's budget (25 is 2.5 %).
pub const BUCKET_PERMILLE: u64 = 25;

fn bucket(load_permille: u64) -> usize {
    usize::try_from(load_permille / BUCKET_PERMILLE).map_or(BUCKETS - 1, |b| b.min(BUCKETS - 1))
}

/// The audio thread's side.
#[derive(Debug)]
pub struct AtomicLoadHist {
    counts: [AtomicU32; BUCKETS],
    /// Every load added up, in permille, for the mean.
    sum: AtomicU64,
}

impl Default for AtomicLoadHist {
    fn default() -> Self {
        Self {
            counts: std::array::from_fn(|_| AtomicU32::new(0)),
            sum: AtomicU64::new(0),
        }
    }
}

impl AtomicLoadHist {
    pub fn record(&self, load_permille: u64) {
        self.counts[bucket(load_permille)].fetch_add(1, Ordering::Relaxed);
        self.sum.fetch_add(load_permille, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> LoadHistogram {
        LoadHistogram {
            counts: std::array::from_fn(|i| self.counts[i].load(Ordering::Relaxed)),
            sum: self.sum.load(Ordering::Relaxed),
        }
    }
}

/// A count of callbacks per slice of their budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadHistogram {
    counts: [u32; BUCKETS],
    sum: u64,
}

impl Default for LoadHistogram {
    fn default() -> Self {
        Self {
            counts: [0; BUCKETS],
            sum: 0,
        }
    }
}

impl LoadHistogram {
    pub fn record(&mut self, load_permille: u64) {
        let b = bucket(load_permille);
        self.counts[b] = self.counts[b].saturating_add(1);
        self.sum = self.sum.saturating_add(load_permille);
    }

    /// What was counted after `earlier` (a snapshot of the same histogram).
    #[must_use]
    pub fn since(&self, earlier: &Self) -> Self {
        Self {
            counts: std::array::from_fn(|i| self.counts[i].saturating_sub(earlier.counts[i])),
            sum: self.sum.saturating_sub(earlier.sum),
        }
    }

    pub fn total(&self) -> u64 {
        self.counts.iter().map(|&c| u64::from(c)).sum()
    }

    /// The mean load in permille of the budget, exact (not by slices);
    /// `None` when nothing was counted.
    pub fn mean_permille(&self) -> Option<u64> {
        let total = self.total();
        (total > 0).then(|| (self.sum + total / 2) / total)
    }

    /// The load, in permille of the budget, that `fraction` (0 to 1) of the
    /// callbacks stayed under, as the top of the slice it falls in (so never
    /// lower than the real value); `None` when nothing was counted. The last
    /// slice has no top: it gives its bottom, a lower bound.
    pub fn percentile_permille(&self, fraction: f64) -> Option<u64> {
        let total = self.total();
        if total == 0 {
            return None;
        }
        let wanted = ((total as f64) * fraction.clamp(0.0, 1.0)).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (i, &c) in self.counts.iter().enumerate() {
            seen += u64::from(c);
            if seen >= wanted {
                let top = if i == BUCKETS - 1 { i } else { i + 1 };
                return Some(top as u64 * BUCKET_PERMILLE);
            }
        }
        None
    }

    /// The callbacks above `permille` of the budget, counted by whole slices
    /// (those whose bottom is at or above it).
    pub fn at_least(&self, permille: u64) -> u64 {
        self.counts
            .iter()
            .enumerate()
            .filter(|(i, _)| *i as u64 * BUCKET_PERMILLE >= permille)
            .map(|(_, &c)| u64::from(c))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_p99_is_the_top_of_the_slice_the_slowest_hundredth_is_in() {
        let mut h = LoadHistogram::default();
        for _ in 0..99 {
            h.record(300);
        }
        h.record(900);
        assert_eq!(h.total(), 100);
        assert_eq!(h.percentile_permille(0.99), Some(325), "99 of 100 at 30 %");
        assert_eq!(h.percentile_permille(1.0), Some(925));
        assert_eq!(LoadHistogram::default().percentile_permille(0.99), None);
    }

    #[test]
    fn a_phase_is_what_lies_between_two_snapshots() {
        let live = AtomicLoadHist::default();
        live.record(100);
        let before = live.snapshot();
        live.record(500);
        live.record(500);
        let phase = live.snapshot().since(&before);
        assert_eq!(phase.total(), 2);
        assert_eq!(phase.percentile_permille(0.5), Some(525));
        assert_eq!(phase.at_least(500), 2);
        assert_eq!(phase.at_least(525), 0);
    }

    #[test]
    fn the_mean_is_exact_and_covers_only_the_phase() {
        let live = AtomicLoadHist::default();
        live.record(900);
        let before = live.snapshot();
        assert_eq!(LoadHistogram::default().mean_permille(), None);
        for load in [100, 200, 300, 600] {
            live.record(load);
        }
        let phase = live.snapshot().since(&before);
        assert_eq!(phase.mean_permille(), Some(300), "1200 over 4, not 900");
        let mut h = LoadHistogram::default();
        h.record(333);
        h.record(334);
        assert_eq!(h.mean_permille(), Some(334), "rounded");
    }

    #[test]
    fn a_load_beyond_the_last_slice_is_counted_there() {
        let mut h = LoadHistogram::default();
        h.record(40_000);
        assert_eq!(h.total(), 1);
        assert_eq!(
            h.percentile_permille(0.99),
            Some((BUCKETS as u64 - 1) * BUCKET_PERMILLE)
        );
    }
}
