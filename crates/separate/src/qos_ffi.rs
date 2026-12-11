//! The calling thread's quality-of-service class, set and read back with
//! the two libSystem calls that work on a thread already running
//! (`NSThread`'s setter only takes before its thread starts, so a thread that
//! sets its own class through it stays where it was). The only file of the
//! crate besides `coreml/ffi.rs` and `probe/footprint.rs` with `unsafe`: two
//! plain calls on the calling thread, no pointers; what decides anything
//! lives in `threads.rs`.

#![allow(
    unsafe_code,
    reason = "pthread_set_qos_class_self_np and qos_class_self have no safe wrapper in the crate's dependencies; this is the only caller"
)]

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    /// `<pthread/qos.h>`: 0 when the class took.
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    /// `<pthread/qos.h>`: the class the calling thread asks for now.
    fn qos_class_self() -> u32;
}

/// Puts the calling thread in `class` (a `qos_class_t`). Whether it took:
/// the system refuses a thread whose scheduling was set by hand before.
#[cfg(target_vendor = "apple")]
pub(crate) fn set_self(class: u32) -> bool {
    // SAFETY: affects only the calling thread; no pointers are passed, and
    // an unknown class is refused with an error code, not undefined.
    unsafe { pthread_set_qos_class_self_np(class, 0) == 0 }
}

#[cfg(not(target_vendor = "apple"))]
pub(crate) fn set_self(_class: u32) -> bool {
    false
}

/// The class the calling thread asks for now (a `qos_class_t`).
#[cfg(target_vendor = "apple")]
pub(crate) fn current() -> u32 {
    // SAFETY: reads the calling thread's own class; no arguments.
    unsafe { qos_class_self() }
}
