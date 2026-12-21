// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The stream's end of a box's audio: its blocks into the shared ring.
//! Real-time safe: stores and loads only.

use std::time::Instant;

use super::pipe::BlockSink;
use super::region::RingWriter;
use crate::sys::{host_ticks, timebase};

#[derive(Debug)]
pub struct Stream {
    writer: RingWriter,
    channels: usize,
    numer: u64,
    denom: u64,
}

impl Stream {
    pub fn new(writer: RingWriter) -> Self {
        let (numer, denom) = timebase();
        let channels = writer.channels();
        Self {
            writer,
            channels,
            numer: u64::from(numer),
            denom: u64::from(denom),
        }
    }
}

impl BlockSink for Stream {
    fn frames(&mut self, samples: &[f32], frames: usize) {
        self.writer
            .write_interleaved(&samples[..frames * self.channels], frames);
    }

    fn transfer_end(&mut self, at: Instant) {
        // the completion in the computer's ticks: now minus the time spent
        // since the completion was seen
        let ns = at.elapsed().as_nanos() as u64;
        let ticks = ns * self.denom / self.numer.max(1);
        self.writer
            .note_transfer(host_ticks().saturating_sub(ticks));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ring::FrameSource;
    use crate::shm::{RingReader, Shm};
    use crate::usb::blocks::{FRAMES_PER_BLOCK, PRIVATE_LEN};
    use crate::usb::region::Region;

    /// A box's stream writes its frames as they come and sends no message
    /// on its OUT blocks, and never lingers.
    #[test]
    fn a_box_s_stream_writes_plain_frames_and_sends_nothing() {
        let name = format!("/fades.st{}", std::process::id());
        let region = Region::create(&name, 12, 0x0b2c).unwrap();
        let mut s = Stream::new(RingWriter::new(region));
        let mut r = RingReader::new(Shm::open(&name).unwrap());
        let full = vec![1.0f32; FRAMES_PER_BLOCK * 12];
        s.frames(&full, FRAMES_PER_BLOCK);
        s.out_begin(Duration::from_millis(5));
        let mut p = [0xaa; PRIVATE_LEN];
        assert_eq!(s.out_private(&mut p), 0xff);
        assert!(p.iter().all(|b| *b == 0xaa), "private bytes untouched");
        assert!(!s.leaving());
        s.lost(3);
        s.transfer_end(Instant::now());
        let mut out = vec![0f32; FRAMES_PER_BLOCK * crate::ring::CHANNELS];
        assert_eq!(r.read_all(&mut out, 7), 7);
        assert!(
            out.as_chunks::<{ crate::ring::CHANNELS }>()
                .0
                .iter()
                .all(|f| f[..12] == [1.0; 12])
        );
    }
}
