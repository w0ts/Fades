// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A box's audio rings in shared memory, the reader's side: one writer
//! (`usb::region`, on the USB thread), any number of readers, each with its own position. The writer
//! never waits. Layout version 2: a 4 KiB header (with the box's channel
//! count and USB product id), 256 transfer stamps, then one planar ring of
//! `CAPACITY` f32 per channel of the box. Every shared word is read through
//! atomics: no lock, no allocation, no system call on the audio path.
//!
//! A reader's frames are always `CHANNELS` wide (the Digitone II's layout):
//! a box with fewer channels leaves the rest silent; its main is the first
//! pair, as on every box.

use crate::mem::SharedMemory;
pub use crate::ring::{CAPACITY, CHANNELS, FrameSource, MARGIN};
use std::sync::Arc;
use std::sync::atomic::Ordering::{Acquire, Relaxed};

pub const MAGIC: u64 = u64::from_le_bytes(*b"DN2DSHM1");
pub const VERSION: u32 = 2;
pub(crate) const STAMPS: usize = 256;
/// The most channels a box's region holds.
pub const MAX_CHANNELS: usize = 64;
/// Frames per second in the ring.
pub(crate) const RATE: u32 = 48_000;

pub(crate) const OFF_MAGIC: usize = 0;
pub(crate) const OFF_VERSION: usize = 8;
pub(crate) const OFF_CHANNELS: usize = 12;
pub(crate) const OFF_CAPACITY: usize = 16;
pub(crate) const OFF_RATE: usize = 20;
pub(crate) const OFF_STAMPS: usize = 24;
pub(crate) const OFF_TB_NUMER: usize = 28;
pub(crate) const OFF_TB_DENOM: usize = 32;
/// The writing process's id.
pub(crate) const OFF_PID: usize = 36;
pub(crate) const OFF_USB_PID: usize = 40;
const HEADER_LEN: usize = 4096;
pub(crate) const OFF_WRITE: usize = 64;
pub(crate) const OFF_STAMPS_WRITTEN: usize = 128;
pub(crate) const OFF_STREAMING: usize = 192;
pub(crate) const OFF_STARTS: usize = 196;
/// Each transfer stamp: the frame just past its last one, and the host
/// ticks it completed at (16 bytes).
pub(crate) const STAMP_BASE: usize = HEADER_LEN;
pub(crate) const DATA_BASE: usize = 8192;
/// The region's length for a box of `channels` channels.
pub const fn shm_len(channels: usize) -> usize {
    DATA_BASE + channels * CAPACITY * 4
}
const _: () = assert!(STAMP_BASE + STAMPS * 16 <= DATA_BASE);
const _: () = assert!(CAPACITY.is_power_of_two());

/// A reader's handle on a box's region.
#[derive(Debug)]
pub struct Shm {
    mem: SharedMemory,
    /// The box's channels in the region (its frame width).
    channels: usize,
}

impl Shm {
    /// Maps the region `name`: its header first, for the channel count,
    /// then the whole of it; checks the layout.
    pub fn open(name: &str) -> Result<Arc<Self>, String> {
        let header = SharedMemory::open(name, HEADER_LEN)?;
        let channels = check(&header)?;
        let shm = Self {
            mem: SharedMemory::open(name, shm_len(channels))?,
            channels,
        };
        check(&shm.mem)?;
        Ok(Arc::new(shm))
    }

    /// The box's channels in the region.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The box's USB product id.
    pub fn usb_pid(&self) -> u32 {
        self.mem.word32(OFF_USB_PID).load(Relaxed)
    }

    /// Frames published since the writer started.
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

/// Checks the header's layout; the box's channel count.
fn check(mem: &SharedMemory) -> Result<usize, String> {
    if mem.word64(OFF_MAGIC).load(Acquire) != MAGIC {
        return Err("shared memory: not a box's region".into());
    }
    let [version, channels, capacity, stamps] =
        [OFF_VERSION, OFF_CHANNELS, OFF_CAPACITY, OFF_STAMPS].map(|o| mem.word32(o).load(Relaxed));
    layout(version, channels, capacity, stamps)
}

/// Whether a header's numbers are the layout this build reads: the box's
/// channel count when they are.
fn layout(version: u32, channels: u32, capacity: u32, stamps: u32) -> Result<usize, String> {
    let channels = channels as usize;
    if version != VERSION || capacity as usize != CAPACITY || stamps as usize != STAMPS {
        return Err(format!(
            "shared memory layout {:?} (version, capacity, stamps), this build reads {:?}",
            [version, capacity, stamps],
            [VERSION, CAPACITY as u32, STAMPS as u32],
        ));
    }
    if !(1..=MAX_CHANNELS).contains(&channels) {
        return Err(format!("shared memory: {channels} channels"));
    }
    Ok(channels)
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
            let (theirs, beyond) = frame.split_at_mut(self.shm.channels.min(CHANNELS));
            for (ch, x) in theirs.iter_mut().enumerate() {
                *x = self.shm.sample(ch, slot);
            }
            beyond.fill(0.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_of_any_width_up_to_the_most_is_read() {
        assert_eq!(layout(2, 42, 16_384, 256), Ok(42), "Digitone II");
        assert_eq!(layout(2, 12, 16_384, 256), Ok(12), "Digitakt");
        assert_eq!(layout(2, 64, 16_384, 256), Ok(64));
        assert!(layout(2, 0, 16_384, 256).is_err());
        assert!(layout(2, 65, 16_384, 256).is_err());
    }

    #[test]
    fn another_layout_is_refused() {
        assert!(layout(1, 42, 16_384, 256).is_err(), "the earlier version");
        assert!(layout(2, 42, 8192, 256).is_err());
        assert!(layout(2, 42, 16_384, 128).is_err());
    }

    #[test]
    fn no_byte_is_part_of_a_32_bit_and_a_64_bit_word() {
        // `mem`'s rule: its two word sizes must never meet.
        let w32 = [
            OFF_VERSION,
            OFF_CHANNELS,
            OFF_CAPACITY,
            OFF_RATE,
            OFF_STAMPS,
            OFF_TB_NUMER,
            OFF_TB_DENOM,
            OFF_PID,
            OFF_USB_PID,
            OFF_STREAMING,
            OFF_STARTS,
        ]
        .map(|o| o..o + 4);
        let stamps = STAMP_BASE..STAMP_BASE + STAMPS * 16;
        let w64 = [OFF_MAGIC, OFF_WRITE, OFF_STAMPS_WRITTEN]
            .map(|o| o..o + 8)
            .into_iter()
            .chain(std::iter::once(stamps));
        let data = DATA_BASE..usize::MAX;
        for b in w64 {
            assert!(b.end <= DATA_BASE, "{b:?} reaches the samples");
            for a in &w32 {
                assert!(a.end <= b.start || b.end <= a.start, "{a:?} and {b:?}");
                assert!(!data.contains(&a.start) && a.start < DATA_BASE);
            }
        }
    }

    #[test]
    fn the_region_grows_with_the_box_s_channels() {
        assert_eq!(shm_len(42), 8192 + 42 * 65_536);
        assert_eq!(shm_len(4), 8192 + 4 * 65_536);
    }
}
