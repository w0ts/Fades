//! The DVS log's audio side. While the log is on, the renderer holds a
//! `DvsTap` (`Command::DvsLog`): each timecode deck's block goes through
//! its `Watch` (`watch`), and what it finds goes out as small fixed-size
//! records on a preallocated ring, for a thread of the app to write out.
//! With audio clips on, each timecode deck's raw input pair goes out on a
//! ring of its own as well. A full ring drops what does not fit and
//! counts it; nothing here allocates, locks or does I/O. Off, the
//! renderer holds no tap: the cost is one check of an `Option`.

use super::policy::{Correction, DeckView, Drive, Motion};
use super::watch::{Block, Detail, Kind, Watch};
use super::{Format, Mode, Signal, TimecodeDeck};
use crate::input::InputFeed;
use crate::record::{RecordFeed, RecordTap, record_tap};
use crate::{DECKS, MAX_BLOCK_FRAMES};

/// Records the ring holds (each about 200 bytes).
pub const EVENTS: usize = 1024;
/// Seconds of each deck's raw input its clip ring holds: the app's
/// thread empties it about every 50 ms.
pub const CLIP_RING_S: f64 = 4.0;

/// A deck as the log sees it in one block.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // independent facts shown apart
pub struct Snapshot {
    /// The playhead at the block's start (seconds of track).
    pub position_s: Option<f64>,
    /// The needle's position, when locked (seconds of record).
    pub record_s: Option<f64>,
    pub pitch: f64,
    pub forwards: bool,
    /// The decoder's signal level (0 to 1) and the block's raw peak.
    pub level: f64,
    pub peak: f32,
    /// The share of locked blocks over the last second.
    pub quality: f32,
    pub signal: Signal,
    /// Bits in a row that matched the code.
    pub valid_bits: u32,
    pub since_last_bit: f64,
    pub inverted: bool,
    pub rolling: bool,
    pub coasting: bool,
    pub following: bool,
    pub synced: bool,
    pub mode: Mode,
    pub format: Option<Format>,
    /// The input pair (0-based).
    pub routing: (u16, u16),
    pub phono: bool,
    pub sample_rate: u32,
    /// Frames in this block.
    pub frames: u32,
    /// The engine's counts so far: callbacks the device missed, and
    /// callbacks that took longer than their buffer.
    pub xruns: u64,
    pub overruns: u64,
    pub motion: Motion,
    pub correction: Correction,
}

/// One record of the log.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Record {
    pub kind: Kind,
    /// The deck (0-based).
    pub deck: u8,
    /// The engine's frame count at the block's start.
    pub frame: u64,
    pub detail: Detail,
    pub snapshot: Snapshot,
    /// Records the ring had no room for so far.
    pub dropped: u64,
    /// Frames of this deck's input sent to its clip ring so far, this
    /// block's included: where the record sits in that stream.
    pub clip_frames: u64,
    /// Frames of this deck's input the clip ring had no room for so far.
    pub clip_dropped: u64,
}

/// The renderer's end.
#[derive(Debug)]
pub struct DvsTap {
    events: rtrb::Producer<Record>,
    clips: Option<Box<[RecordTap]>>,
    left: Box<[f32]>,
    right: Box<[f32]>,
    stereo: Box<[f32]>,
    watch: [Watch; DECKS],
    dropped: u64,
    clip_frames: [u64; DECKS],
    clip_dropped: [u64; DECKS],
}

/// The app's end.
#[derive(Debug)]
pub struct DvsFeed {
    pub events: rtrb::Consumer<Record>,
    /// Each deck's raw input pair, interleaved; `None` without clips.
    pub clips: Option<Vec<RecordFeed>>,
}

/// A tap and its feed, for an engine at `sample_rate`; `clips` adds the
/// input rings. Allocates: build it off the audio thread.
pub fn dvs_tap(sample_rate: u32, clips: bool) -> (Box<DvsTap>, DvsFeed) {
    let (events, events_out) = rtrb::RingBuffer::new(EVENTS);
    let (taps, feeds) = if clips {
        let (taps, feeds): (Vec<_>, Vec<_>) = (0..DECKS)
            .map(|_| record_tap(sample_rate, CLIP_RING_S))
            .unzip();
        (Some(taps.into_boxed_slice()), Some(feeds))
    } else {
        (None, None)
    };
    let buffer = |n| vec![0.0; n].into_boxed_slice();
    let tap = Box::new(DvsTap {
        events,
        clips: taps,
        left: buffer(MAX_BLOCK_FRAMES),
        right: buffer(MAX_BLOCK_FRAMES),
        stereo: buffer(2 * MAX_BLOCK_FRAMES),
        watch: [Watch::default(); DECKS],
        dropped: 0,
        clip_frames: [0; DECKS],
        clip_dropped: [0; DECKS],
    });
    (
        tap,
        DvsFeed {
            events: events_out,
            clips: feeds,
        },
    )
}

/// What the renderer knows of a deck's block besides its timecode deck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DeckBlock {
    pub view: DeckView,
    pub looping: bool,
    pub user_jump: bool,
    pub deck_rate: f64,
    pub drive: Drive,
    pub frame: u64,
    pub frames: usize,
    pub sample_rate: u32,
    pub xruns: u64,
    pub overruns: u64,
}

impl DvsTap {
    /// Watches deck `ch`'s block: its raw input (sent on as a clip when
    /// clips are on), then what the watch finds, sent as records.
    pub(crate) fn observe(
        &mut self,
        ch: usize,
        tc: &TimecodeDeck,
        feed: Option<&InputFeed>,
        b: &DeckBlock,
    ) {
        if ch >= DECKS {
            return;
        }
        let peak = self.read_raw(ch, tc.routing(), feed, b.frames);
        let state = tc.state();
        let out = tc.output();
        let block = Block {
            dt: b.frames as f64 / f64::from(b.sample_rate.max(1)),
            position_s: b.view.position_s,
            track: b.view.track,
            looping: b.looping,
            user_jump: b.user_jump,
            deck_rate: b.deck_rate,
            record_s: state.record_s,
            pitch: state.pitch,
            since_last_bit: out.map_or(f64::INFINITY, |o| o.since_last_bit),
            level: state.level,
            peak,
            phono: tc.phono(),
            drive: b.drive,
        };
        let found = self.watch[ch].step(&block);
        if found.is_empty() {
            return;
        }
        let snapshot = Snapshot {
            position_s: b.view.position_s,
            record_s: state.record_s,
            pitch: state.pitch,
            forwards: state.forwards,
            level: state.level,
            peak,
            quality: state.quality,
            signal: state.signal,
            valid_bits: out.map_or(0, |o| o.valid_bits),
            since_last_bit: block.since_last_bit,
            inverted: state.inverted,
            rolling: state.rolling,
            coasting: state.coasting,
            following: state.following,
            synced: b.view.synced,
            mode: state.mode,
            format: state.format,
            routing: tc.routing(),
            phono: tc.phono(),
            sample_rate: b.sample_rate,
            frames: u32::try_from(b.frames).unwrap_or(u32::MAX),
            xruns: b.xruns,
            overruns: b.overruns,
            motion: b.drive.motion,
            correction: b.drive.correction,
        };
        for (kind, detail) in found.iter() {
            let record = Record {
                kind,
                deck: ch as u8,
                frame: b.frame,
                detail,
                snapshot,
                dropped: self.dropped,
                clip_frames: self.clip_frames[ch],
                clip_dropped: self.clip_dropped[ch],
            };
            if self.events.push(record).is_err() {
                self.dropped += 1;
            }
        }
    }

    /// Reads deck `ch`'s raw input pair (before any correction), sends it
    /// to its clip ring when clips are on, and gives its peak.
    fn read_raw(
        &mut self,
        ch: usize,
        routing: (u16, u16),
        feed: Option<&InputFeed>,
        frames: usize,
    ) -> f32 {
        let frames = frames.min(self.left.len());
        let (left, right) = (&mut self.left[..frames], &mut self.right[..frames]);
        if let Some(feed) = feed {
            feed.planar(routing, left, right);
        } else {
            left.fill(0.0);
            right.fill(0.0);
        }
        let peak = left
            .iter()
            .chain(right.iter())
            .fold(0.0f32, |m, v| m.max(v.abs()));
        if let Some(taps) = self.clips.as_deref_mut()
            && let Some(tap) = taps.get_mut(ch)
        {
            let stereo = &mut self.stereo[..2 * frames];
            for ((frame, l), r) in stereo
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(left.iter())
                .zip(right.iter())
            {
                *frame = [*l, *r];
            }
            if tap.push(stereo) {
                self.clip_frames[ch] += frames as u64;
            } else {
                self.clip_dropped[ch] += frames as u64;
            }
        }
        peak
    }

    /// Records the ring had no room for so far.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Whether it sends the decks' input for clips.
    pub fn clips(&self) -> bool {
        self.clips.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timecode::policy::Motion;
    use crate::timecode::watch::Counts;

    fn record(deck: u8) -> Record {
        Record {
            kind: Kind::Summary,
            deck,
            frame: 0,
            detail: Detail::Summary {
                counts: Counts::default(),
                peak: 0.0,
            },
            snapshot: Snapshot {
                position_s: None,
                record_s: None,
                pitch: 0.0,
                forwards: true,
                level: 0.0,
                peak: 0.0,
                quality: 0.0,
                signal: Signal::None,
                valid_bits: 0,
                since_last_bit: 0.0,
                inverted: false,
                rolling: false,
                coasting: false,
                following: false,
                synced: false,
                mode: Mode::Relative,
                format: None,
                routing: (0, 1),
                phono: false,
                sample_rate: 48_000,
                frames: 256,
                xruns: 0,
                overruns: 0,
                motion: Motion::Free,
                correction: Correction::None,
            },
            dropped: 0,
            clip_frames: 0,
            clip_dropped: 0,
        }
    }

    #[test]
    fn a_full_ring_drops_and_counts_and_the_next_record_carries_the_count() {
        let (mut tap, mut feed) = dvs_tap(48_000, false);
        for _ in 0..EVENTS + 5 {
            let r = Record {
                dropped: tap.dropped,
                ..record(0)
            };
            if tap.events.push(r).is_err() {
                tap.dropped += 1;
            }
        }
        assert_eq!(tap.dropped(), 5);
        let mut n = 0;
        while feed.events.pop().is_ok() {
            n += 1;
        }
        assert_eq!(n, EVENTS);
        let r = Record {
            dropped: tap.dropped,
            ..record(1)
        };
        assert!(tap.events.push(r).is_ok());
        assert_eq!(feed.events.pop().map(|r| r.dropped), Ok(5));
        assert!(feed.clips.is_none() && !tap.clips());
    }

    #[test]
    fn clips_send_the_raw_input_and_count_what_does_not_fit() {
        let (mut tap, mut feed) = dvs_tap(1_000, true);
        // 4 s at 1 kHz: 4000 frames fit, the fifth block of 1000 does not.
        for _ in 0..5 {
            tap.read_raw(2, (0, 1), None, 1000);
        }
        assert_eq!(tap.clip_frames[2], 4000);
        assert_eq!(tap.clip_dropped[2], 1000);
        let clips = feed.clips.as_mut().unwrap();
        let mut out = Vec::new();
        clips[2].drain(&mut out);
        assert_eq!(out.len(), 8000);
        clips[0].drain(&mut out);
        assert_eq!(out.len(), 8000, "other decks send nothing");
    }
}
