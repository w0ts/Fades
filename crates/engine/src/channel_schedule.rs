//! The order in which the channels are handed to the threads that render
//! them (`channel_workers`).
//!
//! The channels wait in one queue that the audio thread and the workers
//! empty together, so whoever is free takes the next one: a greedy list
//! schedule. Its length (the critical path of the block) is shortest when
//! the longest jobs go first, so the queue is filled in order of the cost
//! each channel had in the blocks before. The costs are measured, kept in
//! the channels' boxes (no atomics needed: the audio thread owns every box
//! between blocks), and decide only the order: whichever thread renders a
//! channel, the samples are the same.

use crate::SLOTS;

/// A channel with no measurement yet goes first: the order learns its cost
/// from its first block.
const UNMEASURED: u64 = u64::MAX;

/// A channel's cost after a block that took `took_ns`: the last cost counts
/// for three quarters, so one slow block does not reorder everything and a
/// real change (a Fine deck started, a stem muted) shows within a few blocks.
pub(crate) fn blend(cost_ns: u64, took_ns: u64) -> u64 {
    if cost_ns == 0 {
        took_ns.max(1)
    } else {
        (cost_ns - cost_ns / 4 + took_ns / 4).max(1)
    }
}

/// The busy channels, most expensive first (an unmeasured one, cost 0,
/// before all; equal costs by channel number), and how many there are.
pub(crate) fn dispatch_order(costs: &[u64; SLOTS], busy: [bool; SLOTS]) -> ([usize; SLOTS], usize) {
    let mut order = [0usize; SLOTS];
    let mut count = 0;
    for i in 0..SLOTS {
        if !busy[i] {
            continue;
        }
        let key = |c: usize| if costs[c] == 0 { UNMEASURED } else { costs[c] };
        // Insertion sort: at most `SLOTS` entries, no allocation.
        let mut at = count;
        while at > 0 && key(order[at - 1]) < key(i) {
            order[at] = order[at - 1];
            at -= 1;
        }
        order[at] = i;
        count += 1;
    }
    (order, count)
}

/// Whether channel `channel` has the warm-up turn in block `block`: one
/// channel a block, round the slots, so stems coming back on several decks
/// (a growing deck's, `Deck::set_warm_turn`) warm up in different blocks.
/// It depends on the block only, never on which thread renders, so the
/// samples stay the same for every worker count.
pub(crate) fn warm_turn(block: u64, channel: usize) -> bool {
    block % SLOTS as u64 == channel as u64
}

/// How long `threads` threads take to render `jobs` taken in this order by
/// whichever is free first, when thread `n` (0 is the caller's) can start at
/// `starts[n]`. For the tests.
#[cfg(test)]
pub(crate) fn makespan(jobs: &[u64], starts: &[u64]) -> u64 {
    let mut free = starts.to_vec();
    for &job in jobs {
        let first = (0..free.len()).min_by_key(|&n| free[n]).unwrap_or(0);
        free[first] += job;
    }
    free.into_iter().max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{blend, dispatch_order, makespan, warm_turn};
    use crate::SLOTS;

    fn pad<T: Copy + Default>(values: &[T]) -> [T; SLOTS] {
        let mut all = [T::default(); SLOTS];
        all[..values.len()].copy_from_slice(values);
        all
    }

    #[test]
    fn each_block_one_channel_has_the_warm_up_turn_and_every_channel_gets_it() {
        for block in 0..3 * SLOTS as u64 {
            let turns = (0..SLOTS).filter(|&c| warm_turn(block, c)).count();
            assert_eq!(turns, 1, "block {block}");
        }
        for channel in 0..SLOTS {
            let blocks: Vec<u64> = (0..2 * SLOTS as u64)
                .filter(|&b| warm_turn(b, channel))
                .collect();
            assert_eq!(blocks, [channel as u64, (channel + SLOTS) as u64]);
        }
    }

    #[test]
    fn the_most_expensive_channel_goes_first() {
        let costs = pad(&[100, 800, 300, 800, 50]);
        let (order, n) = dispatch_order(&costs, [true; SLOTS]);
        assert_eq!(&order[..n], &[1, 3, 2, 0, 4], "equal costs by number");
    }

    #[test]
    fn idle_channels_are_left_out() {
        let costs = pad(&[100, 800, 300, 800, 50]);
        let busy = pad(&[true, false, true, false, true]);
        let (order, n) = dispatch_order(&costs, busy);
        assert_eq!(&order[..n], &[2, 0, 4]);
        let (_, none) = dispatch_order(&costs, [false; SLOTS]);
        assert_eq!(none, 0);
    }

    #[test]
    fn a_channel_never_measured_goes_before_the_rest() {
        let costs = pad(&[100, 0, 300]);
        let (order, n) = dispatch_order(&costs, pad(&[true, true, true]));
        assert_eq!(&order[..n], &[1, 2, 0]);
    }

    #[test]
    fn the_cost_follows_the_blocks_slowly() {
        assert_eq!(blend(0, 400), 400, "the first block sets it");
        assert_eq!(blend(400, 400), 400);
        assert_eq!(blend(400, 800), 500);
        assert_eq!(blend(400, 0), 300);
        assert_eq!(blend(1, 0), 1, "never back to unmeasured");
    }

    #[test]
    fn longest_first_is_never_longer_than_the_slots_order() {
        // Slot order: three small channels, then the big one, on 2 threads.
        let jobs = [100u64, 100, 100, 300];
        let starts = [0u64, 0];
        let costs = pad(&jobs);
        let (order, n) = dispatch_order(&costs, [true, true, true, true, false]);
        let sorted: Vec<u64> = order[..n].iter().map(|&i| jobs[i]).collect();
        let first = makespan(&jobs, &starts);
        let best = makespan(&sorted, &starts);
        assert!(best <= first, "{best} against {first}");
        // The big one last ends at 400; first, both threads end at 300.
        assert_eq!((first, best), (400, 300));
    }

    #[test]
    fn four_equal_decks_on_three_workers_take_one_job_each() {
        let jobs = [800u64; 4];
        // The caller starts at once, the workers a wake-up later.
        assert_eq!(makespan(&jobs, &[0, 60, 60, 60]), 860);
        // One worker: the caller and the worker share the four decks.
        assert_eq!(makespan(&jobs, &[0, 60]), 1660);
    }
}
