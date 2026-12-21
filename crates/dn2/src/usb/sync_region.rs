// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The Digitone II's sync region, the stream's side: made beside the box's
//! ring, written by the deck (`crate::hostsync::SyncShm`, whose constants
//! are the layout), read on the USB thread. No lock, no allocation, no
//! system call after making it.

use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use crate::follow::{Report, Segment};
use crate::hostsync::{
    LEN, MAGIC, OFF_REACH, OFF_REPORT, OFF_WRITTEN, SEGMENTS, decode, encode_report, entry, region,
};
use crate::sys::SharedMemory;

#[derive(Debug)]
pub struct SyncRegion {
    mem: SharedMemory,
}

impl SyncRegion {
    /// Makes the sync region of the ring `shm_name`. The name goes with it.
    pub fn create(shm_name: &str) -> Result<Self, String> {
        let s = Self {
            mem: SharedMemory::create(&region(shm_name), LEN)?,
        };
        s.mem.word64(0).store(MAGIC, Release);
        Ok(s)
    }

    /// Segments the deck wrote so far.
    pub fn written(&self) -> u64 {
        self.mem.word64(OFF_WRITTEN).load(Acquire)
    }

    /// Segment `n`, unless it was overwritten or is being.
    pub fn segment(&self, n: u64) -> Option<Segment> {
        let at = entry(n);
        let w: [u64; 7] = std::array::from_fn(|k| self.mem.word64(at + 8 * k).load(Relaxed));
        std::sync::atomic::fence(Acquire);
        (self.written() - n < SEGMENTS as u64).then(|| decode(w))
    }

    /// Ring frames a start may come late, as the deck set it.
    pub fn reach(&self) -> u32 {
        u32::try_from(self.mem.word64(OFF_REACH).load(Relaxed)).unwrap_or(u32::MAX)
    }

    pub fn set_report(&self, r: &Report) {
        let [a, b] = encode_report(r);
        self.mem.word64(OFF_REPORT).store(a, Relaxed);
        self.mem.word64(OFF_REPORT + 8).store(b, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::follow::SyncSink;
    use crate::hostsync::SyncShm;

    #[test]
    fn segments_and_the_report_cross_the_memory() {
        let name = format!("/fades.y{}", std::process::id());
        let a = SyncRegion::create(&name).unwrap();
        let b = SyncShm::open(&name).unwrap();
        let s = |k: u64| Segment {
            frame: k as f64 + 0.25,
            beats: 4.5,
            beats_per_frame: 1e-5,
            tempo120: 14_400,
            run: k,
            start_beat: 8.0,
            bar_beats: 4.0,
        };
        (0..200).for_each(|k| b.push(&s(k)));
        assert_eq!(a.written(), 200);
        assert_eq!(a.segment(199), Some(s(199)));
        assert_eq!(a.segment(10), None, "overwritten");
        let r = Report {
            allowed: true,
            round_trip: 1_016,
            measured: true,
            playing: true,
            late_starts: 2,
        };
        a.set_report(&r);
        assert_eq!(b.report(), r);
        assert_eq!(a.reach(), 0);
        b.set_reach(1_728);
        assert_eq!(a.reach(), 1_728);
        drop(a);
        assert!(SyncShm::open(&name).is_err(), "the name went with it");
    }
}
