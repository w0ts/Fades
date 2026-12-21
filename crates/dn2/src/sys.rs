// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The macOS system calls the crate needs that have no safe wrapper: the
//! computer's steady clock and the scheduling of the USB audio thread. The only file of the crate that
//! calls unsafe code; everything that decides anything lives in the safe
//! files next to it.

#![allow(
    unsafe_code,
    reason = "mach_absolute_time, mach_timebase_info, thread_policy_set and pthread_set_qos_class_self_np have no safe wrapper in the libc crate; this is their only caller"
)]

#[repr(C)]
struct MachTimebase {
    numer: u32,
    denom: u32,
}

// The libc crate has these two only as deprecated items (it points to
// another crate); declared here instead.
unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut MachTimebase) -> libc::c_int;
}

/// The computer's steady clock in ticks (Mach absolute time, the sound
/// system's host time).
pub fn host_ticks() -> u64 {
    // SAFETY: no arguments, no state.
    unsafe { mach_absolute_time() }
}

/// (numer, denom): ticks × numer / denom = ns.
pub fn timebase() -> (u32, u32) {
    let mut tb = MachTimebase { numer: 0, denom: 0 };
    // SAFETY: writes the two fields of `tb`.
    let r = unsafe { mach_timebase_info(&raw mut tb) };
    if r != 0 || tb.numer == 0 || tb.denom == 0 {
        (1, 1)
    } else {
        (tb.numer, tb.denom)
    }
}

/// Puts the calling thread in the user-interactive class. Whether it took.
pub fn raise_thread_priority() -> bool {
    // SAFETY: affects only the calling thread; no pointers are passed.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) == 0
    }
}

/// Puts the calling thread under the time-constraint policy, in Mach ticks.
/// The kernel's result (0 = done).
pub fn set_time_constraint(period: u32, computation: u32, constraint: u32) -> i64 {
    let mut policy = libc::thread_time_constraint_policy {
        period,
        computation,
        constraint,
        preemptible: 1,
    };
    // SAFETY: the policy struct is the layout thread_policy_set expects for
    // this flavor and count; the thread port from pthread_mach_thread_np is
    // the caller's own and needs no release.
    let r = unsafe {
        let me = libc::pthread_mach_thread_np(libc::pthread_self());
        libc::thread_policy_set(
            me,
            libc::THREAD_TIME_CONSTRAINT_POLICY as libc::thread_policy_flavor_t,
            std::ptr::from_mut(&mut policy).cast(),
            libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT,
        )
    };
    i64::from(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_counts_nanoseconds() {
        let (n, d) = timebase();
        let t = host_ticks();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let ms = (host_ticks() - t) as f64 * f64::from(n) / f64::from(d) / 1e6;
        assert!((19.0..2000.0).contains(&ms), "{ms} ms");
    }
}
