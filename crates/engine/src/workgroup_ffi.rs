//! The audio work interval calls (`<AudioToolbox/AudioWorkInterval.h>`,
//! `<os/workgroup_object.h>`, `<os/workgroup_interval.h>`) and the mach
//! clock their times count in. The only file of the crate besides
//! `sched_ffi.rs` that calls unsafe code; what decides anything lives in
//! `workgroup.rs`.
//!
//! Present on iOS (14, the app's oldest, has them) and on Apple silicon Macs
//! (macOS 11 and later). An Intel Mac may run an older macOS that lacks the
//! symbols, and linking them would keep the app from starting there: it gets
//! the stand-ins at the end, which join nothing.

#![allow(
    unsafe_code,
    reason = "AudioWorkIntervalCreate, the os_workgroup calls and the mach clock have no safe wrapper in the crate's dependencies; this is the only caller"
)]

/// Whether this build can make and join a work interval.
pub(crate) const SUPPORTED: bool = cfg!(any(
    target_os = "ios",
    all(target_os = "macos", target_arch = "aarch64")
));

#[cfg(any(target_os = "ios", all(target_os = "macos", target_arch = "aarch64")))]
mod imp {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::marker::PhantomData;
    use std::ptr::NonNull;

    /// `OS_CLOCK_MACH_ABSOLUTE_TIME` (`<os/clock.h>`).
    const MACH_ABSOLUTE_TIME: u32 = 32;

    /// `os_workgroup_join_token_s` on a 64-bit target (`<os/workgroup_base.h>`:
    /// a signature and 36 opaque bytes), filled by the join.
    #[repr(C)]
    struct JoinToken {
        sig: u32,
        opaque: [u8; 36],
    }

    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        /// A new interval (+1 reference), or null.
        fn AudioWorkIntervalCreate(
            name: *const c_char,
            clock: u32,
            attr: *mut c_void,
        ) -> *mut c_void;
    }

    unsafe extern "C" {
        fn os_workgroup_join(wg: *mut c_void, token: *mut JoinToken) -> c_int;
        fn os_workgroup_leave(wg: *mut c_void, token: *mut JoinToken);
        fn os_workgroup_max_parallel_threads(wg: *mut c_void, attr: *mut c_void) -> c_int;
        fn os_workgroup_interval_start(
            wg: *mut c_void,
            start: u64,
            deadline: u64,
            data: *mut c_void,
        ) -> c_int;
        fn os_workgroup_interval_finish(wg: *mut c_void, data: *mut c_void) -> c_int;
        fn os_release(object: *mut c_void);
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut Timebase) -> c_int;
    }

    /// An audio work interval of our own, held for as long as this lives.
    /// Not `Send`: it is made, joined and released on one worker thread.
    pub(crate) struct Interval(NonNull<c_void>);

    impl Interval {
        /// Makes one, measured on the mach clock; `None` when the system
        /// refuses. Allocates: never on the audio thread.
        pub(crate) fn create(name: &CStr) -> Option<Self> {
            // SAFETY: `name` is NUL-terminated and outlives the call; the
            // attribute is null as the header asks. The result is a +1
            // reference released in `drop`, or null.
            let wg = unsafe {
                AudioWorkIntervalCreate(name.as_ptr(), MACH_ABSOLUTE_TIME, std::ptr::null_mut())
            };
            NonNull::new(wg).map(Self)
        }

        /// The threads the system advises for it (0: no advice).
        pub(crate) fn max_parallel_threads(&self) -> i32 {
            // SAFETY: a live workgroup; the attribute is null as the header asks.
            unsafe { os_workgroup_max_parallel_threads(self.0.as_ptr(), std::ptr::null_mut()) }
        }

        /// Joins the calling thread: it is a member until the membership
        /// is dropped, on this same thread. The error is the errno.
        pub(crate) fn join(&self) -> Result<Membership<'_>, i32> {
            let mut token = Box::new(JoinToken {
                sig: 0,
                opaque: [0; 36],
            });
            // SAFETY: a live workgroup and a token the call may fill; the
            // token is kept, unmoved in its box, for the leave.
            let status = unsafe { os_workgroup_join(self.0.as_ptr(), &raw mut *token) };
            if status == 0 {
                Ok(Membership {
                    interval: self,
                    token,
                    _thread: PhantomData,
                })
            } else {
                Err(status)
            }
        }
    }

    impl Drop for Interval {
        fn drop(&mut self) {
            // SAFETY: the +1 reference `create` got, released once; every
            // membership borrowed it and has left already.
            unsafe { os_release(self.0.as_ptr()) }
        }
    }

    /// The calling thread's membership of an interval; leaves when dropped.
    /// Neither `Send` nor `Sync`: leaving and the interval calls must come
    /// from the thread that joined.
    pub(crate) struct Membership<'a> {
        interval: &'a Interval,
        token: Box<JoinToken>,
        _thread: PhantomData<*const ()>,
    }

    impl Membership<'_> {
        /// One instance of the work starts: begun at `start`, due at
        /// `deadline` (mach clock). Real-time safe (the header says so):
        /// no allocation, no lock. The error is the errno.
        pub(crate) fn start(&self, start: u64, deadline: u64) -> Result<(), i32> {
            // SAFETY: a live workgroup this thread is a member of; data is
            // null as the header asks.
            let status = unsafe {
                os_workgroup_interval_start(
                    self.interval.0.as_ptr(),
                    start,
                    deadline,
                    std::ptr::null_mut(),
                )
            };
            if status == 0 { Ok(()) } else { Err(status) }
        }

        /// The instance `start` began is done. Real-time safe.
        pub(crate) fn finish(&self) -> Result<(), i32> {
            // SAFETY: as in `start`.
            let status = unsafe {
                os_workgroup_interval_finish(self.interval.0.as_ptr(), std::ptr::null_mut())
            };
            if status == 0 { Ok(()) } else { Err(status) }
        }
    }

    impl Drop for Membership<'_> {
        fn drop(&mut self) {
            // An instance still open (the worker died inside it) would make
            // the system end the whole process when the interval goes. With
            // none open this only returns an error.
            let _ = self.finish();
            // SAFETY: the token of this thread's join of this live workgroup
            // (the membership cannot leave the thread), used once.
            unsafe { os_workgroup_leave(self.interval.0.as_ptr(), &raw mut *self.token) }
        }
    }

    /// Now on the mach clock, in its ticks. One plain call: no allocation,
    /// no lock.
    pub(crate) fn now_ticks() -> u64 {
        // SAFETY: no arguments; reads the clock.
        unsafe { mach_absolute_time() }
    }

    /// The mach clock's ticks as a fraction of a nanosecond
    /// (`numer / denom` ns per tick); `None` when the system does not say.
    pub(crate) fn timebase() -> Option<(u32, u32)> {
        let mut info = Timebase { numer: 0, denom: 0 };
        // SAFETY: `info` is valid for the call's one write.
        let status = unsafe { mach_timebase_info(&raw mut info) };
        (status == 0 && info.numer > 0 && info.denom > 0).then_some((info.numer, info.denom))
    }
}

#[cfg(not(any(target_os = "ios", all(target_os = "macos", target_arch = "aarch64"))))]
mod imp {
    use std::ffi::CStr;

    /// No work intervals here: never made.
    pub(crate) enum Interval {}

    impl Interval {
        pub(crate) fn create(_name: &CStr) -> Option<Self> {
            None
        }

        pub(crate) fn max_parallel_threads(&self) -> i32 {
            match *self {}
        }

        pub(crate) fn join(&self) -> Result<Membership<'_>, i32> {
            match *self {}
        }
    }

    pub(crate) struct Membership<'a>(&'a Interval);

    impl Membership<'_> {
        pub(crate) fn start(&self, _start: u64, _deadline: u64) -> Result<(), i32> {
            match *self.0 {}
        }

        pub(crate) fn finish(&self) -> Result<(), i32> {
            match *self.0 {}
        }
    }

    /// Leaves, like the real one (never made here).
    impl Drop for Membership<'_> {
        fn drop(&mut self) {
            match *self.0 {}
        }
    }

    pub(crate) fn now_ticks() -> u64 {
        0
    }

    pub(crate) fn timebase() -> Option<(u32, u32)> {
        None
    }
}

pub(crate) use imp::{Interval, Membership, now_ticks, timebase};
