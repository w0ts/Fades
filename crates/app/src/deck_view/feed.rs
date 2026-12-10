//! Cuts the audio a decoder reports into the blocks of a `GrowingTrack`, so
//! the deck can play it while the rest of the file still decodes; or, for a
//! deck that streams (`streaming`), into the blocks of a raw file on flash.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use fades_engine::GrowingTrack;
use fades_engine::streamed::{Form, Layout, RawFile};

/// Where the blocks go.
#[derive(Debug, Clone)]
pub(super) enum Sink {
    Ram(Arc<GrowingTrack>),
    File(Arc<RawFile>),
}

impl Sink {
    fn blocks(&self) -> usize {
        match self {
            Self::Ram(t) => t.blocks(),
            Self::File(f) => f.layout().blocks(),
        }
    }

    fn block_frames(&self, b: usize) -> Range<usize> {
        match self {
            Self::Ram(t) => t.block_frames(b),
            Self::File(f) => f.layout().block_frames(b),
        }
    }

    fn rate_and_frames(&self) -> (u32, usize) {
        match self {
            Self::Ram(t) => (t.sample_rate(), t.frames()),
            Self::File(f) => (f.layout().rate, f.layout().frames),
        }
    }

    pub(super) fn frames(&self) -> usize {
        self.rate_and_frames().1
    }

    pub(super) fn sample_rate(&self) -> u32 {
        self.rate_and_frames().0
    }

    /// Puts block `b` (one slice per layer) in place; false when it does
    /// not fit or cannot be written.
    fn put(&self, b: usize, layers: Vec<Box<[f32]>>) -> bool {
        match self {
            Self::Ram(t) => t.publish(b, layers.into()),
            Self::File(f) => {
                let parts: Vec<&[f32]> = layers.iter().map(|l| &l[..]).collect();
                f.write_block(b, &parts)
                    .map_err(|e| log::warn!("streaming: cannot write block {b}: {e}"))
                    .is_ok()
            }
        }
    }
}

/// Listens to a decode of `layers` streams (one track, or its stems).
pub(super) struct Feed {
    layers: usize,
    /// The head waits for the sound to start at this level (dB): the cue.
    cue_db: Option<i32>,
    /// The raw file the blocks go to, for a deck that streams.
    file: Option<PathBuf>,
    track: OnceLock<Sink>,
    /// The streams do not make one growing track (a length the file does
    /// not state, rates or lengths that differ, more streams than layers).
    broken: AtomicBool,
    state: Mutex<State>,
    /// Told once the head is there.
    wake: Sender<()>,
}

struct State {
    /// Per layer: the next block to cut.
    next: Vec<usize>,
    /// Blocks waiting for their other layers.
    pending: BTreeMap<usize, Vec<Option<Box<[f32]>>>>,
    /// Blocks published so far; they go out in order, from the start.
    published: usize,
    cue: Cue,
    head: bool,
}

/// Where the sound starts.
#[derive(Clone, Copy)]
enum Cue {
    Searching,
    /// Found, or not asked for (`None`).
    Known(Option<f64>),
}

/// The start of a decoding track: it can play from here on.
pub(super) struct Head {
    pub track: Sink,
    /// Where the sound starts (only when asked for).
    pub cue_s: Option<f64>,
}

impl Feed {
    /// `file`: the blocks go to a raw file there instead of memory.
    pub fn new(
        layers: usize,
        cue_db: Option<i32>,
        wake: Sender<()>,
        file: Option<PathBuf>,
    ) -> Self {
        Self {
            layers,
            cue_db,
            file,
            track: OnceLock::new(),
            broken: AtomicBool::new(false),
            state: Mutex::new(State {
                next: vec![0; layers],
                pending: BTreeMap::new(),
                published: 0,
                cue: if cue_db.is_some() {
                    Cue::Searching
                } else {
                    Cue::Known(None)
                },
                head: false,
            }),
            wake,
        }
    }

    /// The decoding track once its first block (and the cue, when asked
    /// for) is there.
    pub fn head(&self) -> Option<Head> {
        if self.broken.load(Ordering::Acquire) {
            return None;
        }
        let state = self.state.lock().ok()?;
        let Cue::Known(cue_s) = state.cue else {
            return None;
        };
        if !state.head {
            return None;
        }
        Some(Head {
            track: self.track.get()?.clone(),
            cue_s,
        })
    }

    fn break_off(&self) {
        self.broken.store(true, Ordering::Release);
    }

    /// Cuts every whole block of `stream` that `stereo` now holds.
    fn cut(&self, stream: usize, stereo: &[f32]) {
        let Some(track) = self.track.get() else {
            return;
        };
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        while state.next[stream] < track.blocks() {
            let b = state.next[stream];
            let frames = track.block_frames(b);
            let Some(block) = stereo.get(2 * frames.start..2 * frames.end) else {
                break;
            };
            state.next[stream] += 1;
            let parts = state
                .pending
                .entry(b)
                .or_insert_with(|| vec![None; self.layers]);
            parts[stream] = Some(block.into());
            if parts.iter().all(Option::is_some) {
                let parts = state.pending.remove(&b).unwrap_or_default();
                self.publish(&mut state, track, b, parts.into_iter().flatten().collect());
            }
        }
    }

    fn publish(&self, state: &mut State, track: &Sink, b: usize, block: Vec<Box<[f32]>>) {
        if matches!(state.cue, Cue::Searching)
            && let Some(hit) = self
                .cue_db
                .and_then(|db| crate::auto_cue::first_sound(&block[0], db))
        {
            let frame = track.block_frames(b).start + hit;
            state.cue = Cue::Known(Some(crate::auto_cue::cue_at(frame, track.sample_rate())));
        }
        if !track.put(b, block) {
            self.break_off();
            return;
        }
        state.published += 1;
        if !state.head && matches!(state.cue, Cue::Known(_)) {
            state.head = true;
            // Nobody waits any more: nothing to wake.
            let _ = self.wake.send(());
        }
    }
}

impl Feed {
    /// Memory, or the raw file when the deck streams and it can be made.
    fn sink(&self, rate: u32, frames: usize) -> Sink {
        if let Some(path) = &self.file {
            let layout = Layout {
                rate,
                frames,
                layers: self.layers,
                form: Form::F32,
            };
            match RawFile::create(path.clone(), layout) {
                Ok(raw) => return Sink::File(Arc::new(raw)),
                Err(e) => log::warn!(
                    "streaming: cannot make {}, the deck plays from memory: {e}",
                    path.display()
                ),
            }
        }
        Sink::Ram(Arc::new(GrowingTrack::new(rate, frames, self.layers)))
    }
}

impl fades_decode::Progress for Feed {
    fn start(&self, stream: usize, rate: u32, frames: Option<u64>) {
        let frames = frames.and_then(|f| usize::try_from(f).ok());
        let (Some(frames), true) = (frames, stream < self.layers) else {
            self.break_off();
            return;
        };
        let track = self.track.get_or_init(|| self.sink(rate, frames));
        if track.rate_and_frames() != (rate, frames) {
            self.break_off();
        }
    }

    fn decoded(&self, stream: usize, stereo: &[f32]) {
        if stream < self.layers && !self.broken.load(Ordering::Acquire) {
            self.cut(stream, stereo);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_decode::Progress;
    use fades_engine::STEM_BLOCK as BLOCK;

    fn stereo(frames: usize, sound_from: usize) -> Vec<f32> {
        (0..2 * frames)
            .map(|i| if i / 2 >= sound_from { 0.5 } else { 0.0 })
            .collect()
    }

    #[test]
    fn blocks_go_out_as_soon_as_every_stem_has_them() {
        let (tx, rx) = std::sync::mpsc::channel();
        let feed = Feed::new(2, None, tx, None);
        let audio = stereo(2 * BLOCK + 5, 0);
        for s in 0..2 {
            feed.start(s, 44_100, Some(audio.len() as u64 / 2));
        }
        feed.decoded(0, &audio[..2 * BLOCK + 2]);
        assert!(feed.head().is_none(), "the second stem is missing");
        feed.decoded(1, &audio[..2 * BLOCK]);
        let head = feed.head().expect("block 0 of both");
        assert_eq!(head.cue_s, None);
        assert!(rx.try_recv().is_ok(), "told once");
        let Sink::Ram(track) = head.track else {
            panic!("in memory");
        };
        assert!(track.is_ready(0) && !track.is_ready(1));
        feed.decoded(0, &audio);
        feed.decoded(1, &audio);
        assert!(
            (0..3).all(|b| track.is_ready(b)),
            "the short last block too"
        );
        assert_eq!(track.frame(1, 2 * BLOCK as isize + 4), [0.5; 2]);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_head_waits_for_the_sound_to_start() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let feed = Feed::new(1, Some(-60), tx, None);
        let audio = stereo(3 * BLOCK, BLOCK + 300);
        feed.start(0, 1_500, Some(3 * BLOCK as u64));
        feed.decoded(0, &audio[..2 * BLOCK]);
        assert!(feed.head().is_none(), "silent so far");
        feed.decoded(0, &audio[..4 * BLOCK]);
        let cue = feed.head().and_then(|h| h.cue_s);
        assert_eq!(cue, crate::auto_cue::position(&audio, 1_500, -60));
        assert!(cue.is_some());
    }

    #[test]
    fn a_length_the_file_does_not_state_cannot_grow() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let feed = Feed::new(1, None, tx, None);
        feed.start(0, 44_100, None);
        feed.decoded(0, &stereo(BLOCK, 0));
        assert!(feed.head().is_none());
        let (tx, _rx) = std::sync::mpsc::channel();
        let feed = Feed::new(1, None, tx, None);
        feed.start(0, 44_100, Some(BLOCK as u64));
        feed.start(1, 44_100, Some(BLOCK as u64));
        feed.decoded(0, &stereo(BLOCK, 0));
        assert!(feed.head().is_none(), "more streams than layers");
    }
}
