//! Where each Light stretcher's once-per-interval work falls: a grid of
//! points over the interval shared by the stretchers of one engine (a
//! `Group`), claimed one per stretcher (farthest from the claimed ones), and
//! the group's block clock, from which a priming stretcher works out how far
//! to shift its grid so its work lands on its point. All atomics, no
//! allocation after the group is built: safe on the audio thread. A group
//! belongs to one engine, so two engines in one process do not influence each
//! other.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

const POINTS: u32 = 32;

/// The claims and the block clock of the stretchers of one engine.
#[derive(Debug, Default)]
pub struct Group {
    claimed: AtomicU32,
    clock: AtomicU64,
    block: AtomicU64,
}

impl Group {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// Adds the frames of the block about to be rendered to the clock (once
    /// per block, whatever the number of decks). Without it the phases are
    /// still spread, but stretchers primed at different moments are not.
    pub fn advance(&self, frames: u64) {
        self.block.store(frames, Ordering::Relaxed);
        self.clock.fetch_add(frames, Ordering::Relaxed);
    }

    /// The clock at the start of the block being rendered: where a
    /// stretcher's first processed frame sits.
    fn block_start(&self) -> u64 {
        self.clock
            .load(Ordering::Relaxed)
            .saturating_sub(self.block.load(Ordering::Relaxed))
    }
}

/// One point of the grid, held until dropped.
#[derive(Debug)]
pub(crate) struct Claim {
    point: u32,
    group: Arc<Group>,
}

/// The free point farthest (round the grid) from the claimed ones.
fn farthest(claimed: u32) -> Option<u32> {
    (0..POINTS)
        .filter(|p| claimed & (1 << p) == 0)
        .max_by_key(|&p| {
            let nearest = (0..POINTS)
                .filter(|q| claimed & (1 << q) != 0)
                .map(|q| {
                    let d = p.abs_diff(q);
                    d.min(POINTS - d)
                })
                .min()
                .unwrap_or(POINTS);
            // Ties go to the lowest point.
            (nearest, POINTS - p)
        })
}

impl Claim {
    pub(crate) fn new(group: Arc<Group>) -> Self {
        loop {
            let claimed = group.claimed.load(Ordering::Relaxed);
            // All taken: share the point of the stretcher count modulo the grid.
            let point = farthest(claimed).unwrap_or(claimed.count_ones() % POINTS);
            if group
                .claimed
                .compare_exchange(
                    claimed,
                    claimed | (1 << point),
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                )
                .is_ok()
            {
                return Self { point, group };
            }
        }
    }

    /// Frames to shift the grid by when the stretcher is first fed `offset`
    /// frames into the block being rendered, `ahead` frames of output
    /// having been worked out before that: the work then falls at clock
    /// times congruent to this point.
    pub(crate) fn phase(&self, interval: usize, ahead: usize, offset: usize) -> usize {
        let interval = interval as u64;
        let target = u64::from(self.point) * interval / u64::from(POINTS);
        let start = (self.group.block_start() + offset as u64) % interval;
        ((start + 2 * interval - ahead as u64 % interval - target) % interval) as usize
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.group
            .claimed
            .fetch_and(!(1 << self.point), Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_spread_round_the_grid() {
        let mut claimed = 0u32;
        let mut points = Vec::new();
        for _ in 0..4 {
            let p = farthest(claimed).unwrap();
            claimed |= 1 << p;
            points.push(p);
        }
        points.sort_unstable();
        assert_eq!(points, [0, 8, 16, 24]);
    }
}
