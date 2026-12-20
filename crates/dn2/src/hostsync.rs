// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Where the music is, from the audio thread to dn2d: a small shared region
//! the client writes and dn2d reads. No lock, no allocation, no system call
//! after opening it.
//!
//! There is no clock time in it. A `Segment` ties a frame of the DN2's
//! audio (an index in dn2d's ring) to a place in the music: the DN2 frame
//! that is heard exactly there. dn2d then makes the DN2's sequencer land on
//! that frame, so neither callback jitter nor the drift between the two
//! clocks gets into the result. One writer at a time per dn2d.

use crate::follow::SyncSink;
pub use crate::follow::{Report, Segment};
use crate::sys::SharedMemory;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

const MAGIC: u64 = u64::from_le_bytes(*b"DN2DSYN1");
const SEGMENTS: usize = 128;
const WORDS: usize = 8;
const OFF_WRITTEN: usize = 64;
const OFF_REPORT: usize = 128;
const OFF_ENTRIES: usize = 256;
const LEN: usize = OFF_ENTRIES + SEGMENTS * WORDS * 8;

/// A client's writable mapping of the sync region.
#[derive(Debug)]
pub struct SyncShm {
    mem: SharedMemory,
}

/// The region that belongs to the ring `shm_name`.
fn region(shm_name: &str) -> String {
    format!("{shm_name}.s")
}

impl SyncShm {
    pub fn open(shm_name: &str) -> Result<Self, String> {
        let s = Self {
            mem: SharedMemory::open_writable(&region(shm_name), LEN)?,
        };
        if s.mem.word64(0).load(Acquire) != MAGIC {
            return Err("the sync memory is not this version's".into());
        }
        Ok(s)
    }
}

impl SyncSink for SyncShm {
    /// The audio thread; one writer at a time.
    fn push(&self, s: &Segment) {
        let n = self.mem.word64(OFF_WRITTEN).load(Relaxed);
        let at = OFF_ENTRIES + (n as usize % SEGMENTS) * WORDS * 8;
        let words = encode(s);
        // A reader that sees any of these words also sees the count before
        // them, and so knows its entry is being replaced.
        std::sync::atomic::fence(Release);
        for (k, w) in words.iter().enumerate() {
            self.mem.word64(at + 8 * k).store(*w, Relaxed);
        }
        self.mem.word64(OFF_WRITTEN).store(n + 1, Release);
    }

    fn report(&self) -> Report {
        decode_report(
            self.mem.word64(OFF_REPORT).load(Relaxed),
            self.mem.word64(OFF_REPORT + 8).load(Relaxed),
        )
    }
}

fn encode(s: &Segment) -> [u64; 7] {
    [
        s.frame.to_bits(),
        s.beats.to_bits(),
        s.beats_per_frame.to_bits(),
        u64::from(s.tempo120),
        s.run,
        s.start_beat.to_bits(),
        s.bar_beats.to_bits(),
    ]
}

fn decode_report(w: u64, late: u64) -> Report {
    Report {
        allowed: w >> 34 & 1 != 0,
        round_trip: w as u32,
        measured: w >> 32 & 1 != 0,
        playing: w >> 33 & 1 != 0,
        late_starts: late as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_is_written_word_for_word_in_dn2ds_order() {
        let s = Segment {
            frame: 10.25,
            beats: 4.5,
            beats_per_frame: 1e-5,
            tempo120: 14_400,
            run: 7,
            start_beat: 8.0,
            bar_beats: 4.0,
        };
        let w = encode(&s);
        assert_eq!(f64::from_bits(w[0]), 10.25);
        assert_eq!(w[3], 14_400);
        assert_eq!(w[4], 7);
        assert_eq!(f64::from_bits(w[6]), 4.0);
    }

    #[test]
    fn the_report_reads_dn2ds_bits() {
        let w = 0x3f8 | 1 << 32 | 1 << 33 | 1 << 34;
        assert_eq!(
            decode_report(w, 2),
            Report {
                allowed: true,
                round_trip: 1_016,
                measured: true,
                playing: true,
                late_starts: 2
            }
        );
    }
}
