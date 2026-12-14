//! This process's memory as the system's limit counts it. iOS stops an app
//! by its `phys_footprint` (resident, compressed and GPU-mapped memory
//! together), not by its resident size. Only for the Core ML probe: the one
//! file in the crate with `unsafe`, four plain calls into libSystem that
//! read this process's own numbers and write nothing else.

#![allow(
    unsafe_code,
    reason = "reads this process's own footprint and processor time; no other unsafe"
)]

/// What the kernel says about this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Footprint {
    /// `phys_footprint` now, in bytes.
    pub current: u64,
    /// The highest `phys_footprint` this process has had, in bytes.
    pub peak: u64,
    /// The resident size, for comparison (it is not what the limit counts).
    pub resident: u64,
}

/// `TASK_VM_INFO` in `<mach/task_info.h>`.
#[cfg(target_vendor = "apple")]
const TASK_VM_INFO: u32 = 22;
/// The 8-byte word of `task_vm_info` that holds `resident_size` (offset 16),
/// `phys_footprint` (offset 144) and `ledger_phys_footprint_peak` (offset 152).
#[cfg(target_vendor = "apple")]
const RESIDENT: usize = 2;
#[cfg(target_vendor = "apple")]
const PHYS_FOOTPRINT: usize = 18;
#[cfg(target_vendor = "apple")]
const PHYS_FOOTPRINT_PEAK: usize = 19;
/// Room for the whole structure (it has grown over the years; the kernel
/// takes only the size it knows, and answers with it) in 8-byte words.
#[cfg(target_vendor = "apple")]
const WORDS: usize = 64;

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    static mach_task_self_: u32;
    fn task_info(task: u32, flavor: u32, info: *mut i32, count: *mut u32) -> i32;
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    /// `<sys/resource.h>`: fills `usage` (a `struct rusage`) for `who`.
    fn getrusage(who: i32, usage: *mut i64) -> i32;
}

/// `RUSAGE_SELF`.
#[cfg(target_vendor = "apple")]
const RUSAGE_SELF: i32 = 0;
/// `struct rusage` is two `timeval`s and fourteen longs: 144 bytes, 18 words.
#[cfg(target_vendor = "apple")]
const RUSAGE_WORDS: usize = 18;

/// The processor time (user plus system) this process has used so far, in
/// ns, threads that have ended included; `None` when the kernel refuses.
#[cfg(target_vendor = "apple")]
pub fn cpu_time_ns() -> Option<u64> {
    let mut words = [0i64; RUSAGE_WORDS];
    // SAFETY: `words` is 144 writable bytes, the size of `struct rusage`;
    // `RUSAGE_SELF` asks about this process only.
    let status = unsafe { getrusage(RUSAGE_SELF, words.as_mut_ptr()) };
    if status != 0 {
        return None;
    }
    // A `timeval` is a 64-bit second count, a 32-bit microsecond count and
    // 4 bytes of padding: the microseconds are the low half of the word.
    let ns = |seconds: i64, micros_word: i64| {
        let micros = micros_word & 0xffff_ffff;
        u64::try_from(seconds)
            .ok()?
            .checked_mul(1_000_000_000)?
            .checked_add(u64::try_from(micros).ok()? * 1_000)
    };
    ns(words[0], words[1])?.checked_add(ns(words[2], words[3])?)
}

#[cfg(not(target_vendor = "apple"))]
pub fn cpu_time_ns() -> Option<u64> {
    None
}

#[cfg(target_os = "ios")]
unsafe extern "C" {
    /// `<os/proc.h>`, iOS 13 and later: bytes the app may still use before
    /// the system stops it.
    fn os_proc_available_memory() -> usize;
}

/// This process's footprint, or `None` when the kernel refuses.
#[cfg(target_vendor = "apple")]
pub fn read() -> Option<Footprint> {
    let mut words = [0u64; WORDS];
    let mut count = (WORDS * 2) as u32;
    // SAFETY: `words` is 512 writable bytes and `count` says so in 4-byte
    // units; the task port is this process's own, a constant of libSystem.
    let status = unsafe {
        task_info(
            mach_task_self_,
            TASK_VM_INFO,
            words.as_mut_ptr().cast::<i32>(),
            &raw mut count,
        )
    };
    // An older kernel's structure stops before the peak word: no answer then.
    (status == 0 && count as usize > PHYS_FOOTPRINT_PEAK * 2 + 1).then(|| Footprint {
        current: words[PHYS_FOOTPRINT],
        peak: words[PHYS_FOOTPRINT_PEAK],
        resident: words[RESIDENT],
    })
}

#[cfg(not(target_vendor = "apple"))]
pub fn read() -> Option<Footprint> {
    None
}

/// The bytes the app may still use before the system stops it (iOS only).
#[cfg(target_os = "ios")]
pub fn available() -> Option<u64> {
    // SAFETY: takes no arguments and only reads the process's own limit.
    Some(unsafe { os_proc_available_memory() } as u64)
}

#[cfg(not(target_os = "ios"))]
pub fn available() -> Option<u64> {
    None
}

#[cfg(all(test, target_vendor = "apple"))]
mod tests {
    use super::*;

    /// Set in the child process that measures alone.
    const ALONE: &str = "FADES_FOOTPRINT_ALONE";

    #[test]
    fn the_footprint_is_read_and_grows_with_touched_memory() {
        // The footprint is the whole process's: tests running beside this
        // one allocate and free at the same time. So it measures in a copy
        // of this test binary that runs this test only.
        if std::env::var_os(ALONE).is_none() {
            let exe = std::env::current_exe().expect("the test binary");
            let name =
                "probe::footprint::tests::the_footprint_is_read_and_grows_with_touched_memory";
            let status = std::process::Command::new(exe)
                .args(["--exact", name, "--test-threads=1"])
                .env(ALONE, "1")
                .status()
                .expect("the test binary runs again");
            assert!(status.success(), "the footprint measured alone");
            return;
        }
        let before = read().expect("task_info works on this process");
        assert!(before.current > 0 && before.peak >= before.current);
        // The footprint is of the order of the resident size.
        assert!(before.current < before.resident * 4 + (64 << 20));
        let mut block = vec![0u8; 256 << 20];
        for (i, b) in block.iter_mut().enumerate().step_by(4096) {
            *b = i as u8;
        }
        let after = read().expect("read again");
        assert!(after.current >= before.current + (200 << 20));
        assert!(after.peak >= after.current);
        drop(block);
    }

    #[test]
    fn the_processor_time_is_read_and_only_grows() {
        let before = cpu_time_ns().expect("getrusage works on this process");
        let mut x = 0u64;
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(30) {
            x = std::hint::black_box(x.wrapping_add(1));
        }
        let after = cpu_time_ns().expect("read again");
        // 30 ms of spinning is at least 10 ms of this process's time.
        assert!(after >= before + 10_000_000, "{before} -> {after}");
    }
}
