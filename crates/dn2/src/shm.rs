// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! dn2d's audio rings in shared memory, the reader's side: one writer
//! (dn2d), any number of readers, each with its own position. The writer
//! never waits. Layout version 1: a 4 KiB header, 256 transfer stamps, then
//! 42 planar rings of `CAPACITY` f32. Every shared word is read through
//! atomics: no lock, no allocation, no system call on the audio path.

pub use crate::ring::{CAPACITY, CHANNELS, FrameSource, MARGIN};
use crate::sys::SharedMemory;
use std::sync::Arc;
use std::sync::atomic::Ordering::{Acquire, Relaxed};

pub const MAGIC: u64 = u64::from_le_bytes(*b"DN2DSHM1");
pub const VERSION: u32 = 1;
const STAMPS: usize = 256;

const OFF_MAGIC: usize = 0;
const OFF_VERSION: usize = 8;
const OFF_CHANNELS: usize = 12;
const OFF_CAPACITY: usize = 16;
const OFF_STAMPS: usize = 24;
const OFF_WRITE: usize = 64;
const OFF_STREAMING: usize = 192;
const DATA_BASE: usize = 8192;
pub const SHM_LEN: usize = DATA_BASE + CHANNELS * CAPACITY * 4;
const _: () = assert!(CAPACITY.is_power_of_two());

/// A read-only mapping of dn2d's region.
#[derive(Debug)]
pub struct Shm {
    mem: SharedMemory,
}

impl Shm {
    /// Maps the region `name` and checks its layout.
    pub fn open(name: &str) -> Result<Arc<Self>, String> {
        let shm = Self {
            mem: SharedMemory::open(name, SHM_LEN)?,
        };
        shm.check()?;
        Ok(Arc::new(shm))
    }

    fn check(&self) -> Result<(), String> {
        if self.mem.word64(OFF_MAGIC).load(Acquire) != MAGIC {
            return Err("shared memory: not the helper's region".into());
        }
        let got = [OFF_VERSION, OFF_CHANNELS, OFF_CAPACITY, OFF_STAMPS]
            .map(|o| self.mem.word32(o).load(Relaxed));
        let want = [VERSION, CHANNELS as u32, CAPACITY as u32, STAMPS as u32];
        if got != want {
            return Err(format!(
                "shared memory layout {got:?} (version, channels, capacity, stamps), this build reads {want:?}"
            ));
        }
        Ok(())
    }

    /// Frames published since dn2d started.
    pub fn written(&self) -> u64 {
        self.mem.word64(OFF_WRITE).load(Acquire)
    }

    pub fn streaming(&self) -> bool {
        self.mem.word32(OFF_STREAMING).load(Relaxed) != 0
    }

    fn sample(&self, ch: usize, slot: usize) -> f32 {
        f32::from_bits(
            self.mem
                .word32(DATA_BASE + (ch * CAPACITY + slot) * 4)
                .load(Relaxed),
        )
    }
}

/// One reader with its own position; never blocks the writer. Starts at
/// the newest frame.
#[derive(Debug)]
pub struct RingReader {
    shm: Arc<Shm>,
    pos: u64,
    /// Times this reader fell more than `CAPACITY - MARGIN` behind.
    pub overruns: u64,
}

impl RingReader {
    pub fn new(shm: Arc<Shm>) -> Self {
        let pos = shm.written();
        Self {
            shm,
            pos,
            overruns: 0,
        }
    }

    pub fn shm(&self) -> &Arc<Shm> {
        &self.shm
    }

    fn overrun(&mut self, w: u64) {
        self.overruns += 1;
        self.pos = w;
    }
}

impl FrameSource for RingReader {
    fn available(&self) -> u64 {
        self.shm.written().saturating_sub(self.pos)
    }

    fn position(&self) -> u64 {
        self.pos
    }

    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let w = self.shm.written();
        if w < self.pos {
            self.pos = w;
            return 0;
        }
        if w - self.pos > CAPACITY as u64 - MARGIN {
            self.overrun(w);
            return 0;
        }
        let n = ((w - self.pos) as usize).min(max).min(out.len() / CHANNELS);
        for (k, frame) in out
            .as_chunks_mut::<CHANNELS>()
            .0
            .iter_mut()
            .take(n)
            .enumerate()
        {
            let slot = (self.pos + k as u64) as usize & (CAPACITY - 1);
            for (ch, x) in frame.iter_mut().enumerate() {
                *x = self.shm.sample(ch, slot);
            }
        }
        // Overtaken while copying: the oldest frames may be torn, drop all.
        let w2 = self.shm.written();
        if w2 - self.pos > CAPACITY as u64 - MARGIN {
            self.overrun(w2);
            return 0;
        }
        self.pos += n as u64;
        n
    }

    fn skip(&mut self, frames: u64) -> u64 {
        let n = frames.min(self.available());
        self.pos += n;
        n
    }
}
