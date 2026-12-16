//! When a block is heard, for the clocks shared with other gear: a block's
//! first frame leaves the output the device's latency after its callback
//! began, and the clock's beat after the block's sync step is the beat of
//! that frame.

use std::time::{Duration, Instant};

/// When the block begun at `start_us` is heard.
pub fn heard_us(start_us: i64, latency_us: i64) -> i64 {
    start_us.saturating_add(latency_us)
}

/// The time an outside clock is read at ahead of the block's sync step: the
/// step then moves the clock on by the block, onto [`heard_us`].
pub fn follow_us(start_us: i64, latency_us: i64, block_us: i64) -> i64 {
    heard_us(start_us, latency_us).saturating_sub(block_us)
}

/// How long the times of [`HeardClock`] take to close in on what the
/// callbacks say: long enough that when one of them wakes does not show.
const SMOOTH: Duration = Duration::from_millis(500);
/// Further off than any wake: the latency changed.
const APART: Duration = Duration::from_millis(1);

/// When each block is heard, for the MIDI clock: evenly spaced as the
/// device plays them, where the callbacks begin a little early or late.
#[derive(Debug, Default)]
pub struct HeardClock {
    /// When the next block is heard, by the blocks so far.
    next: Option<Instant>,
}

impl HeardClock {
    /// When the block begun at `start` is heard. While the MIDI clock is
    /// `running`, a change of latency is slid onto by no more than a tenth
    /// of a block each block, so it neither bunches the ticks nor puts one
    /// before the one already queued. After a gap in the callbacks longer
    /// than the latency the times go on from the block at hand.
    pub fn block(
        &mut self,
        start: Instant,
        latency: Duration,
        block: Duration,
        running: bool,
    ) -> Instant {
        let heard = start + latency;
        let at = self.next.map_or(heard, |next| {
            let late = heard.saturating_duration_since(next);
            let early = next.saturating_duration_since(heard);
            let gap = late >= latency.max(block);
            if gap || (!running && late.max(early) > APART) {
                return heard;
            }
            let share = (block.as_secs_f64() / SMOOTH.as_secs_f64()).min(1.0);
            let step = |off: Duration| off.mul_f64(share).min(block / 10);
            if late > early {
                next + step(late)
            } else {
                next.checked_sub(step(early)).unwrap_or(next)
            }
        });
        self.next = Some(at + block);
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_block_is_heard_the_latency_after_it_begins() {
        assert_eq!(heard_us(1_000_000, 12_000), 1_012_000);
        assert_eq!(follow_us(1_000_000, 12_000, 5_000), 1_007_000);
    }

    #[test]
    fn a_stopped_clock_takes_the_latency_at_once() {
        let (mut heard, start) = (HeardClock::default(), Instant::now());
        for (k, latency) in [(1, ms(300)), (2, ms(10)), (3, ms(300))] {
            let start = start + ms(10) * k;
            assert_eq!(heard.block(start, latency, ms(10), false), start + latency);
        }
    }

    #[test]
    fn a_running_clock_slides_to_a_new_latency_and_its_times_keep_rising() {
        for target in [ms(10), ms(600)] {
            let (mut heard, begin) = (HeardClock::default(), Instant::now());
            let mut last = heard.block(begin, ms(300), ms(10), false);
            for k in 1..8_000u32 {
                let at = heard.block(begin + ms(10) * k, target, ms(10), true);
                let gap = at - last;
                assert!(gap >= ms(9) && gap <= ms(11), "{gap:?}");
                last = at;
            }
            let off = (last - begin).abs_diff(ms(10) * 7_999 + target);
            assert!(off < Duration::from_micros(1), "{off:?}");
        }
    }

    #[test]
    fn callbacks_that_wake_late_do_not_show() {
        let us = Duration::from_micros;
        let (mut heard, begin) = (HeardClock::default(), Instant::now());
        let mut last = heard.block(begin, ms(12), ms(5), false);
        for k in 1..2_000u32 {
            // Up to 30 us late, and now and then 250 us.
            let wake = if k % 97 == 0 {
                250
            } else {
                u64::from(k * 7 % 31)
            };
            let at = heard.block(begin + ms(5) * k + us(wake), ms(12), ms(5), true);
            let off = (at - last).abs_diff(ms(5));
            assert!(off < us(3), "{off:?} off an even step");
            last = at;
        }
    }

    #[test]
    fn after_a_gap_the_times_go_on_from_the_block_at_hand() {
        let (mut heard, begin) = (HeardClock::default(), Instant::now());
        heard.block(begin, ms(12), ms(5), true);
        let late = begin + ms(400);
        assert_eq!(heard.block(late, ms(12), ms(5), true), late + ms(12));
    }
}
