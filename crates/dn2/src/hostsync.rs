// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Where the music is, from the audio thread to the USB thread: a small
//! shared region the deck writes and the box's stream reads
//! (`usb::sync_region`). No lock, no allocation, no system call after
//! opening it.
//!
//! There is no clock time in it. A `Segment` ties a frame of the DN2's
//! audio (an index in the box's ring) to a place in the music: the DN2
//! frame that is heard exactly there. The stream then makes the DN2's
//! sequencer land on that frame, so neither callback jitter nor the drift
//! between the two clocks gets into the result. One writer at a time.

use crate::follow::SyncSink;
pub use crate::follow::{Report, Segment};
use crate::mem::SharedMemory;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

pub(crate) const MAGIC: u64 = u64::from_le_bytes(*b"DN2DSYN1");
/// Segments kept: the newest `SEGMENTS` are readable.
pub(crate) const SEGMENTS: usize = 128;
const WORDS: usize = 8;
pub(crate) const OFF_WRITTEN: usize = 64;
pub(crate) const OFF_REPORT: usize = 128;
/// Ring frames a start may come late (tight starts), the deck's word.
pub(crate) const OFF_REACH: usize = 192;
const OFF_ENTRIES: usize = 256;
pub(crate) const LEN: usize = OFF_ENTRIES + SEGMENTS * WORDS * 8;

/// The deck's handle on the sync region.
#[derive(Debug)]
pub struct SyncShm {
    mem: SharedMemory,
}

/// Byte of segment `n`'s first word.
pub(crate) fn entry(n: u64) -> usize {
    OFF_ENTRIES + (n as usize % SEGMENTS) * WORDS * 8
}

/// The region that belongs to the ring `shm_name`.
pub(crate) fn region(shm_name: &str) -> String {
    format!("{shm_name}.s")
}

impl SyncShm {
    pub fn open(shm_name: &str) -> Result<Self, String> {
        let s = Self {
            mem: SharedMemory::open(&region(shm_name), LEN)?,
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
        let at = entry(n);
        let words = encode(s);
        // A reader that sees any of these words also sees the count before
        // them, and so knows its entry is being replaced.
        std::sync::atomic::fence(Release);
        for (k, w) in words.iter().enumerate() {
            self.mem.word64(at + 8 * k).store(*w, Relaxed);
        }
        self.mem.word64(OFF_WRITTEN).store(n + 1, Release);
    }

    fn set_reach(&self, frames: u32) {
        self.mem.word64(OFF_REACH).store(u64::from(frames), Relaxed);
    }

    fn report(&self) -> Report {
        decode_report(
            self.mem.word64(OFF_REPORT).load(Relaxed),
            self.mem.word64(OFF_REPORT + 8).load(Relaxed),
        )
    }
}

pub(crate) fn encode(s: &Segment) -> [u64; 7] {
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

/// A segment from its words, as `encode` wrote them.
pub(crate) fn decode(w: [u64; 7]) -> Segment {
    Segment {
        frame: f64::from_bits(w[0]),
        beats: f64::from_bits(w[1]),
        beats_per_frame: f64::from_bits(w[2]),
        tempo120: w[3] as u16,
        run: w[4],
        start_beat: f64::from_bits(w[5]),
        bar_beats: f64::from_bits(w[6]),
    }
}

/// The report's two words, as `decode_report` reads them.
pub(crate) fn encode_report(r: &Report) -> [u64; 2] {
    [
        u64::from(r.round_trip)
            | u64::from(r.measured) << 32
            | u64::from(r.playing) << 33
            | u64::from(r.allowed) << 34,
        u64::from(r.late_starts),
    ]
}

pub(crate) fn decode_report(w: u64, late: u64) -> Report {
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
    fn the_sync_region_has_64_bit_words_only() {
        // `mem`'s rule: every word here is 64-bit and aligned.
        for o in [
            OFF_WRITTEN,
            OFF_REPORT,
            OFF_REPORT + 8,
            OFF_REACH,
            entry(0),
            entry(127),
        ] {
            assert!(o.is_multiple_of(8) && o + 8 <= LEN, "{o}");
        }
        assert_eq!(entry(127) + 7 * 8, LEN - 8, "the last segment's last word");
    }

    #[test]
    fn a_segment_is_written_word_for_word_in_the_stream_s_order() {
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
        assert_eq!(decode(w), s);
        assert_eq!(f64::from_bits(w[0]), 10.25);
        assert_eq!(w[3], 14_400);
        assert_eq!(w[4], 7);
        assert_eq!(f64::from_bits(w[6]), 4.0);
    }

    #[test]
    fn the_report_reads_the_stream_s_bits() {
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
        let r = decode_report(w, 2);
        let [a, b] = encode_report(&r);
        assert_eq!(decode_report(a, b), r);
    }
}
