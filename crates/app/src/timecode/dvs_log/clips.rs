//! The DVS log's audio clips: each timecode deck's raw input kept for
//! the last few seconds, and the seconds around a problem cut out of it
//! once they have all arrived. Pure: the logger thread feeds it and
//! writes what it gives (`wav`).

use std::collections::VecDeque;

/// Seconds kept before a problem...
pub const PRE_S: f64 = 5.0;
/// ...and waited for after it.
pub const POST_S: f64 = 5.0;
/// Kept beyond `PRE_S`: a problem reaches the thread after the input
/// that followed it (by up to the thread's 50 ms in real time).
const SLACK_S: f64 = 1.0;
/// At most one clip per deck this often (seconds of input)...
pub const GAP_S: f64 = 10.0;
/// ...and this many per session (each is about 4 MB at 48 kHz).
pub const MAX_CLIPS: usize = 12;
/// The input pair: two channels.
const CHANNELS: usize = 2;

/// What became of a problem's clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// A new clip, with this name.
    New(String),
    /// The clip already waiting covers it.
    Same(String),
    /// The deck's last clip was too recent.
    TooSoon,
    /// The session has all its clips.
    Limit,
}

impl Note {
    /// The note in the log line.
    pub fn text(&self) -> String {
        match self {
            Note::New(name) => format!("clip {name}"),
            Note::Same(name) => format!("in clip {name}"),
            Note::TooSoon => format!("no clip (one per deck per {GAP_S} s)"),
            Note::Limit => format!("no clip (all {MAX_CLIPS} of the session taken)"),
        }
    }
}

/// A clip ready to write: interleaved stereo at `rate`.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub name: String,
    pub rate: u32,
    pub samples: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq)]
struct Pending {
    name: String,
    from: u64,
    to: u64,
}

#[derive(Debug, Clone, Default)]
struct DeckClips {
    /// The input frame `buf` starts at.
    start: u64,
    buf: VecDeque<f32>,
    pending: Option<Pending>,
    last_at: Option<u64>,
}

impl DeckClips {
    fn end(&self) -> u64 {
        self.start + (self.buf.len() / CHANNELS) as u64
    }

    /// Frames `from..to` of what is kept.
    fn cut(&self, from: u64, to: u64) -> Vec<f32> {
        let from = from.clamp(self.start, self.end());
        let to = to.clamp(from, self.end());
        let a = usize::try_from(from - self.start).unwrap_or(0) * CHANNELS;
        let b = usize::try_from(to - self.start).unwrap_or(0) * CHANNELS;
        self.buf.range(a..b).copied().collect()
    }
}

/// Every deck's clips of one session.
#[derive(Debug, Clone)]
pub struct Clips {
    rate: u32,
    decks: Vec<DeckClips>,
    taken: usize,
    /// Clips complete, not given yet.
    done: Vec<Clip>,
}

impl Clips {
    pub fn new(decks: usize, rate: u32) -> Self {
        Self {
            rate,
            decks: vec![DeckClips::default(); decks],
            taken: 0,
            done: Vec::new(),
        }
    }

    fn frames(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.rate)) as u64
    }

    /// The input restarts from frame 0 at `rate` (a new tap): what is
    /// waiting is given as it is, and the decks start again.
    pub fn restart(&mut self, rate: u32) -> Vec<Clip> {
        let left = self.flush();
        self.rate = rate;
        for deck in &mut self.decks {
            *deck = DeckClips::default();
        }
        left
    }

    /// Deck `d`'s next input frames (interleaved stereo).
    pub fn push(&mut self, d: usize, samples: &[f32]) {
        let pre = self.frames(PRE_S + SLACK_S);
        let Some(deck) = self.decks.get_mut(d) else {
            return;
        };
        deck.buf.extend(samples.iter().copied());
        let keep_from = deck
            .pending
            .as_ref()
            .map_or(deck.end().saturating_sub(pre), |p| p.from);
        let drop_frames = keep_from.saturating_sub(deck.start);
        let drop = usize::try_from(drop_frames)
            .unwrap_or(usize::MAX)
            .saturating_mul(CHANNELS)
            .min(deck.buf.len());
        deck.buf.drain(..drop);
        deck.start += (drop / CHANNELS) as u64;
    }

    /// A problem on deck `d` at input frame `at`: a clip around it when
    /// the limits allow, named by `name`.
    pub fn event(&mut self, d: usize, at: u64, name: impl FnOnce() -> String) -> Note {
        let (pre, post, gap) = (self.frames(PRE_S), self.frames(POST_S), self.frames(GAP_S));
        let full = self.taken >= MAX_CLIPS;
        let rate = self.rate;
        let Some(deck) = self.decks.get_mut(d) else {
            return Note::Limit;
        };
        if let Some(p) = &deck.pending {
            if at < p.to {
                return Note::Same(p.name.clone());
            }
            // Its seconds after are in (they come before the problems):
            // it is complete.
            if let Some(p) = deck.pending.take() {
                self.done.push(Clip {
                    samples: deck.cut(p.from, p.to),
                    name: p.name,
                    rate,
                });
            }
        }
        if deck.last_at.is_some_and(|last| at < last + gap) {
            return Note::TooSoon;
        }
        if full {
            return Note::Limit;
        }
        let name = name();
        deck.pending = Some(Pending {
            name: name.clone(),
            from: at.saturating_sub(pre),
            to: at + post,
        });
        deck.last_at = Some(at);
        self.taken += 1;
        Note::New(name)
    }

    /// The clips whose seconds after have all arrived.
    pub fn ready(&mut self) -> Vec<Clip> {
        self.take(false)
    }

    /// Every clip waiting, with what has arrived (the session ends).
    pub fn flush(&mut self) -> Vec<Clip> {
        self.take(true)
    }

    fn take(&mut self, all: bool) -> Vec<Clip> {
        let rate = self.rate;
        let mut clips = std::mem::take(&mut self.done);
        clips.extend(self.decks.iter_mut().filter_map(|deck| {
            let done = deck
                .pending
                .as_ref()
                .is_some_and(|p| all || deck.end() >= p.to);
            if !done {
                return None;
            }
            let p = deck.pending.take()?;
            Some(Clip {
                samples: deck.cut(p.from, p.to),
                name: p.name,
                rate,
            })
        }));
        clips
    }
}

/// A clip as a WAV file: 32-bit float, so the input is kept exactly as
/// it came.
pub fn wav(clip: &Clip) -> Vec<u8> {
    use crate::recorder::wav::{Pcm, header};
    let data = clip.samples.len() * 4;
    let mut bytes = header(
        Pcm::Float32,
        clip.rate,
        u32::try_from(data).unwrap_or(u32::MAX),
    );
    bytes.reserve(data);
    for s in &clip.samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    bytes
}
