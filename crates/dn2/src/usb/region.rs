// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A box's audio rings in shared memory, the writer's side: made by the
//! box's stream, written by its USB thread, read by the deck (`crate::shm`,
//! whose constants are the layout). One writer, any number of readers; the
//! writer never waits. Every shared word is written through atomics
//! (relaxed for the data, one release per published block): no lock, no
//! allocation, no system call on the USB thread.

use std::sync::Arc;
use std::sync::atomic::Ordering::{Relaxed, Release};

use crate::mem::SharedMemory;
use crate::ring::CAPACITY;
use crate::shm::{
    DATA_BASE, MAGIC, MAX_CHANNELS, OFF_CAPACITY, OFF_CHANNELS, OFF_MAGIC, OFF_PID, OFF_RATE,
    OFF_STAMPS, OFF_STAMPS_WRITTEN, OFF_STARTS, OFF_STREAMING, OFF_TB_DENOM, OFF_TB_NUMER,
    OFF_USB_PID, OFF_VERSION, OFF_WRITE, RATE, STAMP_BASE, STAMPS, VERSION, shm_len,
};
use crate::sys::timebase;

/// A box's region, as its maker holds it. The name goes with it.
#[derive(Debug)]
pub struct Region {
    mem: SharedMemory,
    channels: usize,
    name: String,
}

impl Region {
    /// Makes the region `name` of a box with `channels` input channels and
    /// this USB product id, its header written.
    pub fn create(name: &str, channels: usize, usb_pid: u16) -> Result<Arc<Self>, String> {
        if !(1..=MAX_CHANNELS).contains(&channels) {
            return Err(format!(
                "shared memory {name}: {channels} channels (1..={MAX_CHANNELS})"
            ));
        }
        let region = Self {
            mem: SharedMemory::create(name, shm_len(channels))?,
            channels,
            name: name.to_string(),
        };
        region.init(usb_pid);
        Ok(Arc::new(region))
    }

    fn init(&self, usb_pid: u16) {
        let (numer, denom) = timebase();
        for (off, v) in [
            (OFF_VERSION, VERSION),
            (OFF_CHANNELS, self.channels as u32),
            (OFF_USB_PID, u32::from(usb_pid)),
            (OFF_CAPACITY, CAPACITY as u32),
            (OFF_RATE, RATE),
            (OFF_STAMPS, STAMPS as u32),
            (OFF_TB_NUMER, numer),
            (OFF_TB_DENOM, denom),
            (OFF_PID, std::process::id()),
        ] {
            self.mem.word32(off).store(v, Relaxed);
        }
        self.mem.word64(OFF_MAGIC).store(MAGIC, Release);
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The stream state for the readers.
    pub fn set_streaming(&self, on: bool) {
        if on {
            self.mem.word32(OFF_STARTS).fetch_add(1, Relaxed);
        }
        self.mem.word32(OFF_STREAMING).store(u32::from(on), Release);
    }
}

/// The one writer of a region (the USB thread's).
#[derive(Debug)]
pub struct RingWriter {
    region: Arc<Region>,
    pos: u64,
}

impl RingWriter {
    pub fn new(region: Arc<Region>) -> Self {
        let pos = region.mem.word64(OFF_WRITE).load(Relaxed);
        Self { region, pos }
    }

    /// `frames` frames of the region's channels, interleaved. Real-time
    /// safe: stores, then one release.
    #[inline]
    pub fn write_interleaved(&mut self, samples: &[f32], frames: usize) {
        let ch = self.region.channels;
        let frames = frames.min(samples.len() / ch);
        for (k, row) in samples.chunks_exact(ch).take(frames).enumerate() {
            let slot = (self.pos + k as u64) as usize & (CAPACITY - 1);
            for (c, v) in row.iter().enumerate() {
                self.region
                    .mem
                    .word32(DATA_BASE + (c * CAPACITY + slot) * 4)
                    .store(v.to_bits(), Relaxed);
            }
        }
        self.pos += frames as u64;
        self.region.mem.word64(OFF_WRITE).store(self.pos, Release);
    }

    /// The end of one USB transfer (all of its frames written), completed
    /// at `host_ticks`.
    #[inline]
    pub fn note_transfer(&mut self, host_ticks: u64) {
        let written = self.region.mem.word64(OFF_STAMPS_WRITTEN);
        let n = written.load(Relaxed);
        let base = STAMP_BASE + (n as usize % STAMPS) * 16;
        self.region.mem.word64(base).store(self.pos, Relaxed);
        self.region.mem.word64(base + 8).store(host_ticks, Relaxed);
        written.store(n + 1, Release);
    }

    /// The next frame's index.
    pub fn position(&self) -> u64 {
        self.pos
    }

    pub fn channels(&self) -> usize {
        self.region.channels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::{CHANNELS, FrameSource, MARGIN};
    use crate::shm::{RingReader, Shm};
    use std::sync::atomic::AtomicUsize;

    static N: AtomicUsize = AtomicUsize::new(0);

    fn name() -> String {
        format!("/fades.w{}.{}", std::process::id(), N.fetch_add(1, Relaxed))
    }

    /// Channel c of frame n: a value no other (c, n) in a test has.
    fn v(c: usize, n: u64) -> f32 {
        (n % 100_000) as f32 + c as f32 / 64.0
    }

    fn frames(channels: usize, from: u64, n: usize) -> Vec<f32> {
        (0..n)
            .flat_map(|k| (0..channels).map(move |c| v(c, from + k as u64)))
            .collect()
    }

    #[test]
    fn the_reader_reads_what_the_writer_wrote_across_the_ring_s_end() {
        let region = Region::create(&name(), CHANNELS, 0x0b34).unwrap();
        let mut w = RingWriter::new(region.clone());
        let shm = Shm::open(region.name()).unwrap();
        assert_eq!(
            (shm.channels(), shm.usb_pid(), shm.streaming()),
            (42, 0x0b34, false)
        );
        region.set_streaming(true);
        assert!(shm.streaming());
        let mut r = RingReader::new(shm);
        let mut out = vec![0.0f32; 1000 * CHANNELS];
        let mut next = 0u64;
        while next < 3 * CAPACITY as u64 {
            let n = 997;
            w.write_interleaved(&frames(CHANNELS, w.position(), n), n);
            w.note_transfer(next);
            loop {
                let got = r.read_all(&mut out, 1000);
                if got == 0 {
                    break;
                }
                for k in 0..got {
                    let want = frames(CHANNELS, next, 1);
                    assert_eq!(
                        out[k * CHANNELS..(k + 1) * CHANNELS],
                        want[..],
                        "frame {next}"
                    );
                    next += 1;
                }
            }
        }
        assert_eq!((r.overruns, next), (0, w.position()));
    }

    #[test]
    fn a_twelve_channel_box_reads_as_wide_frames_with_the_rest_silent() {
        let region = Region::create(&name(), 12, 0x0b2c).unwrap();
        let mut w = RingWriter::new(region.clone());
        let shm = Shm::open(region.name()).unwrap();
        assert_eq!((shm.channels(), shm.usb_pid()), (12, 0x0b2c));
        let mut r = RingReader::new(shm);
        let rows = frames(12, 0, 30);
        w.write_interleaved(&rows, 30);
        let mut out = vec![-1.0f32; 30 * CHANNELS];
        assert_eq!(r.read_all(&mut out, 30), 30);
        for (k, frame) in out.as_chunks::<CHANNELS>().0.iter().enumerate() {
            assert_eq!(frame[..12], rows[k * 12..(k + 1) * 12]);
            assert!(frame[12..].iter().all(|x| *x == 0.0), "frame {k}");
        }
    }

    #[test]
    fn a_reader_that_falls_behind_overruns_and_the_writer_goes_on() {
        let region = Region::create(&name(), 2, 0x0b50).unwrap();
        let mut w = RingWriter::new(region.clone());
        let mut slow = RingReader::new(Shm::open(region.name()).unwrap());
        let n = (CAPACITY as u64 - MARGIN) as usize + 1;
        w.write_interleaved(&frames(2, 0, n), n);
        let mut out = vec![0.0f32; CAPACITY * CHANNELS];
        assert_eq!(slow.read_all(&mut out, CAPACITY), 0);
        assert_eq!((slow.overruns, slow.position()), (1, w.position()));
    }

    #[test]
    fn a_bad_width_or_name_is_refused_and_the_name_goes_with_the_region() {
        assert!(Region::create(&name(), 0, 1).is_err());
        assert!(Region::create(&name(), 65, 1).is_err());
        assert!(Region::create("no-slash", 2, 1).is_err());
        let n = name();
        let region = Region::create(&n, 2, 1).unwrap();
        drop(region);
        assert!(Shm::open(&n).is_err());
    }
}
