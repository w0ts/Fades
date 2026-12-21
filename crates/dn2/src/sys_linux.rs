// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Linux's side of `sys`, without unsafe code: the steady clock from the
//! standard library, and real-time scheduling (`SCHED_FIFO`) through the
//! thread-priority crate the engine already uses.

use std::sync::OnceLock;
use std::time::Instant;

/// The first look at the clock: ticks count from it.
static START: OnceLock<Instant> = OnceLock::new();

/// The computer's steady clock in ticks: nanoseconds since the crate first
/// read it.
pub fn host_ticks() -> u64 {
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// (numer, denom): ticks × numer / denom = ns. Ticks are nanoseconds here.
pub fn timebase() -> (u32, u32) {
    (1, 1)
}

/// Puts the calling thread under `SCHED_FIFO` for a stream of `frames`
/// frames per wake at 48 kHz. Whether it took: the system refuses it
/// unless the user may use real-time priorities (an `rtprio` limit).
pub fn promote(frames: u32) -> bool {
    match audio_thread_priority::promote_current_thread_to_real_time(frames, 48_000) {
        // The thread keeps its priority until it ends.
        Ok(_handle) => true,
        Err(e) => {
            log::debug!("Overbridge: no real-time priority for this thread ({e})");
            false
        }
    }
}

/// Raises the calling thread (as `promote`, with no set period). Whether it
/// took.
pub fn raise_thread_priority() -> bool {
    promote(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_counts_nanoseconds() {
        let t = host_ticks();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let ms = (host_ticks() - t) as f64 / 1e6;
        assert!((19.0..2000.0).contains(&ms), "{ms} ms");
    }
}
