//! The real source of the meters: this process's own numbers. The operating
//! system reads are the few small functions here; every rule is in
//! `series.rs`.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::Shared;
use super::series::{MemoryReading, Source};

/// The audio load is not known (no engine) when the atomic holds this.
pub const NO_AUDIO: u32 = u32::MAX;

/// The system, plus the audio load the screen hands over each frame.
pub struct System {
    shared: Arc<Shared>,
}

impl System {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }
}

impl Source for System {
    fn cores(&self) -> usize {
        std::thread::available_parallelism().map_or(1, usize::from)
    }

    fn cpu_ns(&self) -> Option<u64> {
        process_cpu_ns()
    }

    fn memory(&self) -> Option<MemoryReading> {
        let used = fades_separate::probe::footprint()?.current;
        // iOS says what the app may still use; elsewhere the limit is the
        // machine's memory (0: not known).
        let limit = crate::memory::available()
            .map(|left| used.saturating_add(left))
            .or_else(|| Some(crate::memory::physical()).filter(|&p| p > 0));
        Some(MemoryReading { used, limit })
    }

    fn stems_ns(&self) -> u64 {
        fades_separate::busy_ns()
    }

    fn stems_on_gpu(&self) -> bool {
        fades_separate::busy_on_gpu()
    }

    fn stem_speed(&self) -> Option<f32> {
        fades_separate::stem_speed()
    }

    fn audio_permille(&self) -> Option<u32> {
        let load = self.shared.audio.load(Ordering::Relaxed);
        (load != NO_AUDIO).then_some(load)
    }
}

/// Processor time (user and system) this process has used, in ns. Linux
/// reads `/proc/self/stat`; macOS and iOS ask the kernel through the one
/// unsafe file of `fades-separate`. Windows has none in the standard
/// library: it shows no CPU meter rather than a made-up one.
#[cfg(target_os = "linux")]
fn process_cpu_ns() -> Option<u64> {
    parse_proc_stat(&std::fs::read_to_string("/proc/self/stat").ok()?)
}

#[cfg(target_vendor = "apple")]
fn process_cpu_ns() -> Option<u64> {
    fades_separate::probe::cpu_time_ns()
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn process_cpu_ns() -> Option<u64> {
    None
}

/// Clock ticks a second in `/proc/<pid>/stat` (`USER_HZ`, fixed at 100 in
/// the kernel's interface to programs).
#[cfg(any(target_os = "linux", test))]
const TICKS_PER_SECOND: u64 = 100;

/// Ns of user plus system time from a `/proc/<pid>/stat` line. The name in
/// parentheses may hold spaces, so the fields are counted after the last
/// closing parenthesis: `utime` and `stime` are the 12th and 13th of those.
#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat(line: &str) -> Option<u64> {
    let after = &line[line.rfind(')')? + 1..];
    let mut fields = after.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some((user + system) * (1_000_000_000 / TICKS_PER_SECOND))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_times_come_out_of_a_stat_line() {
        let line = "42 (fades app) S 1 42 42 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 8 0 1000";
        assert_eq!(parse_proc_stat(line), Some(300 * 10_000_000));
    }

    #[test]
    fn a_short_or_broken_line_gives_nothing() {
        assert_eq!(parse_proc_stat("42 (x) S 1 2"), None);
        assert_eq!(parse_proc_stat("no parenthesis"), None);
    }
}
