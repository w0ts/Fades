// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The system calls the client needs that have no safe wrapper: mapping
//! dn2d's shared memory and no SIGPIPE on its
//! socket. The only file of the crate that calls unsafe code; everything
//! that decides anything lives in the safe files next to it.

#![allow(
    unsafe_code,
    reason = "shm_open, mmap, munmap and setsockopt have no safe wrapper in the libc crate; this is their only caller"
)]

use std::ffi::CString;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// A mapping of a named shared memory region that dn2d created. Unmapped
/// when dropped; the name stays (dn2d owns it).
#[derive(Debug)]
pub struct SharedMemory {
    /// Page-aligned, so aligned for every word.
    base: *mut u64,
    len: usize,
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
        // after this (every reference borrows `self`).
        unsafe {
            libc::munmap(self.base.cast(), self.len);
        }
    }
}

/// `~/Library/Caches`.
pub fn user_cache() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
        .join("Library/Caches")
}

/// A write to a socket dn2d closed returns an error instead of killing the
/// process.
pub fn no_sigpipe(s: &UnixStream) {
    let one: libc::c_int = 1;
    // SAFETY: a valid socket, a valid option and a value of the size given.
    let status = unsafe {
        libc::setsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_NOSIGPIPE,
            std::ptr::from_ref(&one).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if status != 0 {
        log::warn!("dn2d socket: SO_NOSIGPIPE refused");
    }
}
