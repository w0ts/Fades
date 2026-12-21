// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The system calls the crate needs that have no safe wrapper: named shared
//! memory (made, mapped, unnamed), the computer's steady clock, and the
//! scheduling of the USB audio thread. The only file of the crate that
//! calls unsafe code; everything that decides anything lives in the safe
//! files next to it.

#![allow(
    unsafe_code,
    reason = "shm_open, ftruncate, mmap, munmap, shm_unlink, mach_absolute_time, mach_timebase_info, thread_policy_set and pthread_set_qos_class_self_np have no safe wrapper in the libc crate; this is their only caller"
)]

use std::ffi::CString;

/// A mapping of a named shared memory region. Unmapped when dropped; the
/// name is removed too when this mapping made the region (`create`).
#[derive(Debug)]
pub struct SharedMemory {
    /// Page-aligned, so aligned for every word.
    base: *mut u64,
    len: usize,
    /// The region's name, when this mapping made it and removes it.
    owned: Option<CString>,
}

// SAFETY: the pointer never changes after mapping and every access to the
// memory behind it goes through atomics (`word32`, `word64`).
unsafe impl Send for SharedMemory {}
// SAFETY: as above.
unsafe impl Sync for SharedMemory {}

fn c_name(name: &str) -> Result<CString, String> {
    // macOS: at most 31 characters (PSHMNAMLEN), starting with '/'.
    if !name.starts_with('/') || name.len() > 31 || name[1..].contains('/') {
        return Err(format!("bad shared-memory name {name:?}"));
    }
    CString::new(name).map_err(|_| format!("bad shared-memory name {name:?}"))
}

fn os_err(what: &str, name: &str) -> String {
    format!("{what} {name}: {}", std::io::Error::last_os_error())
}

impl SharedMemory {
    /// New zeroed memory of `len` bytes, readable and writable, for this
    /// process to write and others to read. What an earlier process left
    /// under the same name is removed first. The name goes with this value.
    pub fn create(name: &str, len: usize) -> Result<Self, String> {
        let c = c_name(name)?;
        let size =
            libc::off_t::try_from(len).map_err(|_| format!("shared memory {name}: {len} B"))?;
        // SAFETY: `c` is a NUL-terminated string; removing a name that does
        // not exist only fails.
        unsafe { libc::shm_unlink(c.as_ptr()) };
        // SAFETY: as above; the descriptor is closed on every path below.
        let fd = unsafe {
            libc::shm_open(
                c.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(os_err("cannot create shared memory", name));
        }
        // SAFETY: `fd` is open and ours.
        if unsafe { libc::ftruncate(fd, size) } != 0 {
            let e = os_err("cannot size shared memory", name);
            // SAFETY: `fd` is open and not used after this; `c` is valid.
            unsafe {
                libc::close(fd);
                libc::shm_unlink(c.as_ptr());
            }
            return Err(e);
        }
        let mapped = Self::map(fd, len, libc::PROT_READ | libc::PROT_WRITE, name);
        if mapped.is_err() {
            // SAFETY: `c` is a NUL-terminated string.
            unsafe { libc::shm_unlink(c.as_ptr()) };
        }
        let mut mem = mapped?;
        mem.owned = Some(c);
        Ok(mem)
    }

    /// Existing memory, for reading only.
    pub fn open(name: &str, len: usize) -> Result<Self, String> {
        Self::open_as(name, len, libc::O_RDONLY, libc::PROT_READ)
    }

    /// Existing memory, to write into as well.
    pub fn open_writable(name: &str, len: usize) -> Result<Self, String> {
        Self::open_as(name, len, libc::O_RDWR, libc::PROT_READ | libc::PROT_WRITE)
    }

    fn open_as(
        name: &str,
        len: usize,
        flags: libc::c_int,
        access: libc::c_int,
    ) -> Result<Self, String> {
        let c = c_name(name)?;
        // SAFETY: `c` is a NUL-terminated string; the descriptor is closed
        // on every path below and the mapping is owned by the result.
        let fd = unsafe { libc::shm_open(c.as_ptr(), flags, 0 as libc::c_uint) };
        if fd < 0 {
            return Err(os_err("cannot open shared memory", name));
        }
        // SAFETY: a zeroed `stat` is a valid value for fstat to fill.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is open and `st` is valid for writes.
        let stat_ok = unsafe { libc::fstat(fd, &raw mut st) } == 0;
        if !stat_ok || usize::try_from(st.st_size).unwrap_or(0) < len {
            // SAFETY: `fd` is open and not used after this.
            unsafe { libc::close(fd) };
            return Err(format!(
                "shared memory {name} is {} B, expected {len}",
                st.st_size
            ));
        }
        Self::map(fd, len, access, name)
    }

    /// Maps `len` bytes of the open object `fd` and closes `fd`.
    fn map(fd: libc::c_int, len: usize, access: libc::c_int, name: &str) -> Result<Self, String> {
        // SAFETY: a fresh shared mapping of `len` bytes of an object at
        // least that long; the kernel picks the address.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, access, libc::MAP_SHARED, fd, 0) };
        // SAFETY: `fd` is open; the mapping keeps the object alive.
        unsafe { libc::close(fd) };
        if p == libc::MAP_FAILED {
            return Err(os_err("cannot map shared memory", name));
        }
        Ok(Self {
            base: p.cast(),
            len,
            owned: None,
        })
    }

    /// The 32-bit word at byte `off`. Panics outside the mapping or when
    /// not aligned.
    pub fn word32(&self, off: usize) -> &std::sync::atomic::AtomicU32 {
        assert!(off.is_multiple_of(4) && off + 4 <= self.len, "word {off}");
        // SAFETY: in bounds and aligned (the mapping is page-aligned); it
        // lives as long as `self`, and is only reached through atomics.
        unsafe {
            &*self
                .base
                .cast::<u32>()
                .add(off / 4)
                .cast::<std::sync::atomic::AtomicU32>()
        }
    }

    /// The 64-bit word at byte `off`. Panics outside the mapping or when
    /// not aligned.
    pub fn word64(&self, off: usize) -> &std::sync::atomic::AtomicU64 {
        assert!(off.is_multiple_of(8) && off + 8 <= self.len, "word {off}");
        // SAFETY: as `word32`.
        unsafe {
            &*self
                .base
                .add(off / 8)
                .cast::<std::sync::atomic::AtomicU64>()
        }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // SAFETY: the mapping was made with `len` bytes and nothing uses it
        // after this (every reference borrows `self`); the name is a valid C
        // string.
        unsafe {
            libc::munmap(self.base.cast(), self.len);
            if let Some(name) = &self.owned {
                libc::shm_unlink(name.as_ptr());
            }
        }
    }
}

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
    fn made_memory_is_seen_by_a_second_mapping_and_gone_with_its_maker() {
        let name = format!("/fades.t{}", std::process::id());
        assert!(
            SharedMemory::open(&name, 4096).is_err(),
            "nothing there yet"
        );
        let a = SharedMemory::create(&name, 4096).unwrap();
        let b = SharedMemory::open(&name, 4096).unwrap();
        assert_eq!(
            b.word32(4092).load(std::sync::atomic::Ordering::Relaxed),
            0,
            "zeroed"
        );
        a.word32(4092)
            .store(7, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(b.word32(4092).load(std::sync::atomic::Ordering::Relaxed), 7);
        drop(a);
        assert!(
            SharedMemory::open(&name, 4096).is_err(),
            "the name went with its maker"
        );
        assert_eq!(
            b.word32(4092).load(std::sync::atomic::Ordering::Relaxed),
            7,
            "a reader keeps its mapping"
        );
        assert!(SharedMemory::create("no-slash", 4096).is_err());
    }

    #[test]
    fn the_clock_counts_nanoseconds() {
        let (n, d) = timebase();
        let t = host_ticks();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let ms = (host_ticks() - t) as f64 * f64::from(n) / f64::from(d) / 1e6;
        assert!((19.0..2000.0).contains(&ms), "{ms} ms");
    }
}
