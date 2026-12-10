//! When a block is heard, for the clocks shared with other gear: a block's
//! first frame leaves the output the device's latency after its callback
//! began, and the clock's beat after the block's sync step is the beat of
//! that frame.

use std::time::Duration;

/// When the block begun at `start_us` is heard.
pub fn heard_us(start_us: i64, latency_us: i64) -> i64 {
    start_us.saturating_add(latency_us)
}

/// The time an outside clock is read at ahead of the block's sync step: the
/// step then moves the clock on by the block, onto [`heard_us`].
pub fn follow_us(start_us: i64, latency_us: i64, block_us: i64) -> i64 {
    heard_us(start_us, latency_us).saturating_sub(block_us)
}

/// The delay the MIDI clock goes out by, one block on: the output latency,
/// at once while no clock runs; while it runs, never more than a tenth of
/// the block nearer to it, so a change of latency neither bunches the ticks
/// nor puts one before the one already queued.
pub fn next_delay(delay: Duration, latency: Duration, block: Duration, running: bool) -> Duration {
    if !running {
        return latency;
    }
    let step = block / 10;
    latency.clamp(delay.saturating_sub(step), delay.saturating_add(step))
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
        assert_eq!(next_delay(ms(0), ms(300), ms(10), false), ms(300));
        assert_eq!(next_delay(ms(300), ms(10), ms(10), false), ms(10));
    }

    #[test]
    fn a_running_clock_slides_to_a_new_latency_and_its_times_keep_rising() {
        for target in [ms(10), ms(600)] {
            let block = ms(10);
            let (mut delay, mut last) = (ms(300), Duration::ZERO);
            for k in 0..4_000u32 {
                let next = next_delay(delay, target, block, true);
                assert!(next.abs_diff(delay) <= ms(1), "{delay:?} to {next:?}");
                delay = next;
                let at = block * k + delay;
                assert!(k == 0 || at >= last + ms(9), "{at:?} after {last:?}");
                last = at;
            }
            assert_eq!(delay, target);
        }
    }
}
