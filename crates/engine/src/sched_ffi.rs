//! The two scheduler calls the channel workers need that have no safe Rust
//! wrapper: the number of fast cores (`sysctlbyname`) and the thread's
//! quality-of-service class. The only file of the crate that calls unsafe
//! code; both are plain libc calls with values this file owns, and
//! everything that decides anything lives in the safe files next to it.

#![allow(
    unsafe_code,
    reason = "sysctlbyname and pthread_set_qos_class_self_np have no safe wrapper in the libc crate or elsewhere; this is the only caller"
)]

/// `sysctlbyname(name)` as a positive integer; `None` when the name is
/// unknown on this system or holds something else.
#[cfg(target_vendor = "apple")]
pub(crate) fn sysctl_count(name: &std::ffi::CStr) -> Option<usize> {
    let mut value: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    // SAFETY: `name` is a NUL-terminated string; `value` and `size` are
    // valid for writes and `size` is the size of `value`, so the call writes
    // at most that many bytes. No new value is set (null, 0).
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::from_mut(&mut value).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && size == std::mem::size_of::<libc::c_int>())
        .then(|| usize::try_from(value).ok())
        .flatten()
        .filter(|&n| n > 0)
}

#[cfg(not(target_vendor = "apple"))]
pub(crate) fn sysctl_count(_name: &std::ffi::CStr) -> Option<usize> {
    None
}

/// Puts the calling thread in the user-interactive class, the one the
/// scheduler serves first and keeps on the fast cores. Whether it took.
#[cfg(target_vendor = "apple")]
pub(crate) fn set_user_interactive() -> bool {
    // SAFETY: affects only the calling thread; no pointers are passed.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) == 0
    }
}

#[cfg(not(target_vendor = "apple"))]
pub(crate) fn set_user_interactive() -> bool {
    false
}
