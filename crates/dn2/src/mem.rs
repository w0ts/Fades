// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Named memory shared inside this process: the box's stream makes a
//! region under a name, the deck opens it by that name. The writer and the
//! readers are threads of Fades, so the region is plain memory of the
//! process (no system call, no unsafe code), reached only through atomics.
//!
//! Each region is one array of 32-bit words and one of 64-bit words over
//! the same byte offsets: `word32(off)` and `word64(off)` are separate
//! atomics. A layout must therefore never use one byte as part of both a
//! 32-bit and a 64-bit word (the layouts in `shm` and `hostsync` do not:
//! their tests list the offsets). Orderings work across the two arrays as
//! across any atomics of the process.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex, PoisonError, Weak};

#[derive(Debug)]
struct Words {
    w32: Box<[AtomicU32]>,
    w64: Box<[AtomicU64]>,
}

impl Words {
    fn zeroed(len: usize) -> Self {
        Self {
            w32: (0..len.div_ceil(4)).map(|_| AtomicU32::new(0)).collect(),
            w64: (0..len.div_ceil(8)).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    fn len(&self) -> usize {
        self.w32.len() * 4
    }
}

/// The regions by name; a name lives as long as the region's maker.
static NAMES: Mutex<Option<HashMap<String, Weak<Words>>>> = Mutex::new(None);

fn with_names<R>(f: impl FnOnce(&mut HashMap<String, Weak<Words>>) -> R) -> R {
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    f(names.get_or_insert_with(HashMap::new))
}

/// The same rule the system's named memory had: a '/', then at most 30
/// characters without another '/'.
fn check_name(name: &str) -> Result<(), String> {
    if !name.starts_with('/') || name.len() > 31 || name[1..].contains('/') {
        return Err(format!("bad shared-memory name {name:?}"));
    }
    Ok(())
}

/// A handle on a named region. The name goes when the handle that made the
/// region (`create`) is dropped; the memory goes with the last handle.
#[derive(Debug)]
pub struct SharedMemory {
    words: Arc<Words>,
    /// The bytes this handle may reach.
    len: usize,
    /// The region's name, when this handle made it and removes it.
    owned: Option<String>,
}

impl SharedMemory {
    /// New zeroed memory of `len` bytes under `name`. A region left under
    /// the same name loses the name (its handles keep their memory).
    /// Allocates: never on the audio or USB thread.
    pub fn create(name: &str, len: usize) -> Result<Self, String> {
        check_name(name)?;
        let words = Arc::new(Words::zeroed(len));
        with_names(|names| names.insert(name.to_string(), Arc::downgrade(&words)));
        Ok(Self {
            words,
            len,
            owned: Some(name.to_string()),
        })
    }

    /// The region made under `name`, its first `len` bytes.
    pub fn open(name: &str, len: usize) -> Result<Self, String> {
        check_name(name)?;
        let words = with_names(|names| names.get(name).and_then(Weak::upgrade))
            .ok_or_else(|| format!("cannot open shared memory {name}: not there"))?;
        if words.len() < len {
            return Err(format!(
                "shared memory {name} is {} B, expected {len}",
                words.len()
            ));
        }
        Ok(Self {
            words,
            len,
            owned: None,
        })
    }

    /// The 32-bit word at byte `off`. Panics outside the handle's bytes or
    /// when not aligned.
    pub fn word32(&self, off: usize) -> &AtomicU32 {
        assert!(off.is_multiple_of(4) && off + 4 <= self.len, "word {off}");
        &self.words.w32[off / 4]
    }

    /// The 64-bit word at byte `off`. Panics outside the handle's bytes or
    /// when not aligned.
    pub fn word64(&self, off: usize) -> &AtomicU64 {
        assert!(off.is_multiple_of(8) && off + 8 <= self.len, "word {off}");
        &self.words.w64[off / 8]
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        let Some(name) = &self.owned else { return };
        with_names(|names| {
            // Only this region's name: a newer one may have taken it.
            if names
                .get(name)
                .is_some_and(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(&self.words)))
            {
                names.remove(name);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn made_memory_is_seen_by_a_second_handle_and_the_name_goes_with_its_maker() {
        let name = "/fades.mem.t1";
        assert!(SharedMemory::open(name, 4096).is_err(), "nothing there yet");
        let a = SharedMemory::create(name, 4096).unwrap();
        let b = SharedMemory::open(name, 4096).unwrap();
        assert_eq!(b.word32(4092).load(Relaxed), 0, "zeroed");
        a.word32(4092).store(7, Relaxed);
        a.word64(8).store(9, Relaxed);
        assert_eq!(
            (b.word32(4092).load(Relaxed), b.word64(8).load(Relaxed)),
            (7, 9)
        );
        assert!(SharedMemory::open(name, 8192).is_err(), "too short");
        drop(a);
        assert!(
            SharedMemory::open(name, 4096).is_err(),
            "the name went with its maker"
        );
        assert_eq!(b.word32(4092).load(Relaxed), 7, "a reader keeps its memory");
        assert!(SharedMemory::create("no-slash", 4096).is_err());
        assert!(SharedMemory::create("/a/b", 4096).is_err());
    }

    #[test]
    fn a_new_region_takes_the_name_and_the_old_maker_leaves_it() {
        let name = "/fades.mem.t2";
        let old = SharedMemory::create(name, 64).unwrap();
        let new = SharedMemory::create(name, 64).unwrap();
        new.word32(0).store(5, Relaxed);
        drop(old);
        let seen = SharedMemory::open(name, 64).unwrap();
        assert_eq!(seen.word32(0).load(Relaxed), 5);
        drop(new);
        assert!(SharedMemory::open(name, 64).is_err());
    }

    #[test]
    #[should_panic(expected = "word 4096")]
    fn a_word_past_the_handle_s_bytes_panics() {
        let m = SharedMemory::create("/fades.mem.t3", 4096).unwrap();
        let _ = m.word32(4096);
    }
}
