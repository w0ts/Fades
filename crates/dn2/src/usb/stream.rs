// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The stream's end of a box's audio: its blocks into the shared ring, and
//! for the Digitone II the deck's music out to it (`follow.rs`). Real-time
//! safe: stores and loads only.

use std::time::{Duration, Instant};

use super::blocks::{FRAMES_PER_BLOCK, PRIVATE_LEN};
use super::follow::{Allow, Follow};
use super::pipe::BlockSink;
use super::region::RingWriter;
use super::sync_region::SyncRegion;
use crate::sys::{host_ticks, timebase};

/// The Digitone II's music: its sync region and what follows it.
#[derive(Debug)]
struct Song {
    region: SyncRegion,
    follow: Follow,
}

#[derive(Debug)]
pub struct Stream {
    writer: RingWriter,
    /// None: this box does not follow the deck; its OUT blocks carry no
    /// message.
    song: Option<Song>,
    channels: usize,
    quiet: Vec<f32>,
    numer: u64,
    denom: u64,
}

impl Stream {
    /// `sync`: the Digitone II's sync region. Allocates here, never later.
    pub fn new(writer: RingWriter, sync: Option<SyncRegion>, allow: Allow) -> Self {
        let (numer, denom) = timebase();
        let song = sync.map(|region| Song {
            follow: Follow::new(&region, allow),
            region,
        });
        let channels = writer.channels();
        Self {
            writer,
            song,
            channels,
            quiet: vec![0.0; FRAMES_PER_BLOCK * channels],
            numer: u64::from(numer),
            denom: u64::from(denom),
        }
    }

    /// Does this stream send the deck's music?
    pub fn follows(&self) -> bool {
        self.song.is_some()
    }
}

impl BlockSink for Stream {
    fn frames(&mut self, samples: &[f32], frames: usize) {
        let ch = self.channels;
        let Some(song) = self.song.as_mut() else {
            self.writer
                .write_interleaved(&samples[..frames * ch], frames);
            return;
        };
        for block in samples[..frames * ch].chunks(FRAMES_PER_BLOCK * ch) {
            let at = self.writer.position();
            let mut ours = false;
            for (k, f) in block.chunks_exact(ch).enumerate() {
                if song.follow.pulse(at + k as u64, f) {
                    if !ours {
                        self.quiet[..block.len()].copy_from_slice(block);
                        ours = true;
                    }
                    self.quiet[k * ch..(k + 1) * ch].fill(0.0);
                }
            }
            let written = if ours {
                &self.quiet[..block.len()]
            } else {
                block
            };
            self.writer.write_interleaved(written, block.len() / ch);
        }
    }

    fn transfer_end(&mut self, at: Instant) {
        // the completion in the computer's ticks: now minus the time spent
        // since the completion was seen
        let ns = at.elapsed().as_nanos() as u64;
        let ticks = ns * self.denom / self.numer.max(1);
        self.writer
            .note_transfer(host_ticks().saturating_sub(ticks));
    }

    fn lost(&mut self, blocks: u64) {
        if let Some(song) = self.song.as_mut() {
            song.follow.lost(blocks * FRAMES_PER_BLOCK as u64);
        }
    }

    fn out_begin(&mut self, dry: Duration) {
        let Some(song) = self.song.as_mut() else {
            return;
        };
        if !dry.is_zero() {
            song.follow.starved((dry.as_secs_f64() * 48_000.0) as u64);
        }
        song.follow.take(&song.region);
    }

    fn leaving(&mut self) -> bool {
        self.song.as_mut().is_some_and(|s| s.follow.leave())
    }

    fn out_private(&mut self, private: &mut [u8; PRIVATE_LEN]) -> u8 {
        match self.song.as_mut() {
            Some(song) => song.follow.block(self.writer.position(), private),
            None => 0xff,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::FrameSource;
    use crate::shm::{RingReader, Shm};
    use crate::usb::region::Region;

    /// A box other than the DN2: no sync region, so its stream sends no
    /// message and never lingers.
    #[test]
    fn a_box_without_the_song_writes_plain_frames_and_sends_nothing() {
        let name = format!("/fades.st{}", std::process::id());
        let region = Region::create(&name, 12, 0x0b2c).unwrap();
        let mut s = Stream::new(RingWriter::new(region), None, Allow::SongAndPulse);
        let mut r = RingReader::new(Shm::open(&name).unwrap());
        assert!(!s.follows());
        // full scale everywhere: the DN2's pulse would blank it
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
        // and the DN2's has its song
        let dn2 = format!("/fades.sd{}", std::process::id());
        let region = Region::create(&dn2, 42, 0x0b34).unwrap();
        let sync = SyncRegion::create(&dn2).unwrap();
        assert!(Stream::new(RingWriter::new(region), Some(sync), Allow::Song).follows());
    }
}
