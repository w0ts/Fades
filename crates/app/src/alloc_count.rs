//! A counting allocator for the tests that measure how much memory a piece of
//! work holds at its peak (`deck_view::load_footprint`): live bytes, the
//! highest they got since the last `reset_peak`, and the total ever
//! allocated. It only counts what Rust allocates; a C library's `malloc`
//! (the ONNX runtime) shows in the kernel's footprint instead.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static TOTAL: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    TOTAL.fetch_add(by, Relaxed);
    let now = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(now, Relaxed);
}

#[allow(unsafe_code, reason = "a GlobalAlloc impl is unsafe by definition")]
// SAFETY: every call is passed to `System` unchanged; the counters only observe.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: as for `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: `ptr` and `layout` come from a matching `alloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size >= layout.size() {
            grew(new_size - layout.size());
        } else {
            LIVE.fetch_sub(layout.size() - new_size, Relaxed);
        }
        // SAFETY: `ptr` and `layout` come from a matching `alloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Bytes allocated and not yet freed.
pub fn live() -> usize {
    LIVE.load(Relaxed)
}

/// The most live bytes since the last `reset_peak`.
pub fn peak() -> usize {
    PEAK.load(Relaxed)
}

/// Total bytes allocated so far (never goes down).
pub fn total() -> usize {
    TOTAL.load(Relaxed)
}

/// Starts a new peak from what is live now.
pub fn reset_peak() {
    PEAK.store(LIVE.load(Relaxed), Relaxed);
}

/// What a piece of work cost.
#[derive(Debug, Clone, Copy)]
pub struct Cost {
    /// Live bytes at the peak, above what was live before.
    pub peak: usize,
    /// Live bytes left when it ended, above what was live before.
    pub kept: usize,
    /// Bytes allocated in all along the way.
    pub allocated: usize,
}

/// Runs `work` and tells what it cost (its own threads included).
pub fn measure<T>(work: impl FnOnce() -> T) -> (T, Cost) {
    let (live0, total0) = (live(), total());
    reset_peak();
    let out = work();
    let cost = Cost {
        peak: peak().saturating_sub(live0),
        kept: live().saturating_sub(live0),
        allocated: total() - total0,
    };
    (out, cost)
}

/// Bytes as MiB for a report line.
pub fn mib(bytes: usize) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}
