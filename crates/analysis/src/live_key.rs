//! The key of what plays, followed live: the main output, fed block by
//! block, gives a root and a scale once a second.
//!
//! How: the last [`WINDOW_S`] seconds, at the analysis rate, give a chroma
//! (all registers) and a bass chroma (the lowest two octaves). The seven
//! note scale that holds the most of the chroma is the pitch set; too little
//! of the chroma in it and the music is not tonal enough to name. Each of the
//! set's seven notes may be the root: the one the bass and the chroma lean on
//! most (with its fifth) wins and names the mode. When that lean is not
//! clear, the root is kept with only major or minor, from its third.
//!
//! The reading changes only after [`AGREE`] estimates in a row agree, and is
//! steady (shown at full strength) only while they keep agreeing on a clear
//! mode. Silence clears it at once.
//!
//! Not for the audio thread: it allocates.

use std::collections::VecDeque;

use crate::key::{LOWEST_MIDI, SEMITONES, semitone_spectrogram};
use crate::signal::{ANALYSIS_RATE, Resampler};

/// How much music one estimate looks at.
pub const WINDOW_S: usize = 12;
/// How often an estimate is made.
pub const HOP_S: f32 = 1.0;
/// The least music, in seconds, before the first estimate.
const FIRST_S: f32 = 4.0;
/// Estimates in a row that must agree before the reading changes.
pub const AGREE: u8 = 3;
/// Below this level (RMS over the last hop) the output counts as silent:
/// about -50 dBFS.
const SILENT_RMS: f32 = 0.003;
/// The least share of the chroma in the best seven note scale for the music
/// to count as tonal (an even spread puts 7/12, about 0.58, in any scale).
pub const TONAL_SHARE: f32 = 0.70;
/// How far ahead of the next root the best one must be for its mode to be
/// named: a share of the best root's score.
pub const CLEAR_MARGIN: f32 = 0.15;
/// Frames quieter than this share of the window's loudest are left out of
/// the chroma (a near-silent frame, once normalised, would count as much as
/// the music).
const QUIET_FRAME: f32 = 1e-3;
/// The bass chroma's notes: the spectrogram's lowest two octaves.
const BASS_SEMITONES: usize = 24;
/// Where the chroma for the pitch set starts: an octave above the
/// spectrogram's lowest note. Lower down a semitone is narrower than the
/// analysis resolves, so a bass note spills onto its neighbours.
const SET_FROM: usize = 12;
/// How much the bass counts in a root's score, against the whole chroma.
const BASS_WEIGHT: f32 = 2.0;
/// How far the root's share of the bass must be ahead of any other note of
/// the set for its mode to be named: a bass shared between two roots names
/// neither.
pub const BASS_LEAD: f32 = 0.10;
/// How much a root's fifth counts in its score.
const FIFTH_WEIGHT: f32 = 0.5;

/// The major scale's steps from its root; the modes start on each of them.
const MAJOR_STEPS: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];

/// A scale, named as the readout shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scale {
    /// Ionian.
    Major,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    /// Aeolian.
    Minor,
    Locrian,
}

impl Scale {
    /// The modes in the order of the major scale's degrees they start on.
    pub const MODES: [Self; 7] = [
        Self::Major,
        Self::Dorian,
        Self::Phrygian,
        Self::Lydian,
        Self::Mixolydian,
        Self::Minor,
        Self::Locrian,
    ];

    /// The scale's name, in lowercase, as the readout writes it after the
    /// root.
    pub fn name(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Dorian => "dorian",
            Self::Phrygian => "phrygian",
            Self::Lydian => "lydian",
            Self::Mixolydian => "mixolydian",
            Self::Minor => "minor",
            Self::Locrian => "locrian",
        }
    }

    /// Major or minor: the scale's quality, from its third.
    #[must_use]
    pub fn quality(self) -> Self {
        match self {
            Self::Major | Self::Lydian | Self::Mixolydian => Self::Major,
            Self::Minor | Self::Dorian | Self::Phrygian | Self::Locrian => Self::Minor,
        }
    }

    fn index(self) -> u8 {
        Self::MODES
            .iter()
            .position(|&m| m == self)
            .map_or(0, |i| i as u8)
    }
}

/// A root (0 is C) and a scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tonality {
    pub root: u8,
    pub scale: Scale,
}

/// What the readout shows: a tonality or nothing, and whether it is steady
/// (else shown dimmed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reading {
    pub tonality: Option<Tonality>,
    pub steady: bool,
}

const NOTHING: u8 = 0xFF;
const STEADY: u8 = 0x80;

impl Reading {
    /// The reading in one byte, to pass between threads in an atomic.
    pub fn encode(self) -> u8 {
        match self.tonality {
            None => NOTHING,
            Some(t) => (t.root % 12) * 7 + t.scale.index() + if self.steady { STEADY } else { 0 },
        }
    }

    /// The reading [`Reading::encode`] gave; nothing for a byte it never
    /// gives.
    pub fn decode(byte: u8) -> Self {
        let value = byte & !STEADY;
        if byte == NOTHING || value >= 84 {
            return Self::default();
        }
        Self {
            tonality: Some(Tonality {
                root: value / 7,
                scale: Scale::MODES[usize::from(value % 7)],
            }),
            steady: byte & STEADY != 0,
        }
    }
}

/// One estimate: the tonality, and whether its mode was clear (else the
/// scale is only major or minor).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub tonality: Tonality,
    pub clear: bool,
    /// The share of the chroma in the pitch set.
    pub share: f32,
}

/// The chroma of `rows` (all registers) and of their bass, each summing to
/// one, frames too quiet left out. `None` when nothing is heard.
pub fn chromas(rows: &[[f32; SEMITONES]]) -> Option<([f32; 12], [f32; 12])> {
    let loudest = rows
        .iter()
        .map(|r| r.iter().sum::<f32>())
        .fold(0.0f32, f32::max);
    if loudest <= f32::EPSILON {
        return None;
    }
    let mut all = [0.0f32; 12];
    let mut bass = [0.0f32; 12];
    for row in rows {
        let row = &without_overtones(row);
        let total: f32 = row[SET_FROM..].iter().sum();
        if total < QUIET_FRAME * loudest {
            continue;
        }
        let low: f32 = row[..BASS_SEMITONES].iter().sum();
        for (i, &m) in row.iter().enumerate() {
            let pc = (usize::from(LOWEST_MIDI) + i) % 12;
            if i >= SET_FROM {
                all[pc] += m / total;
            }
            if i < BASS_SEMITONES && low > f32::EPSILON {
                bass[pc] += m / low;
            }
        }
    }
    Some((unit(all), unit(bass)))
}

/// How far above a note its overtones 2 to 6 sound, in semitones.
const OVERTONES: [(usize, f32); 5] = [(12, 2.0), (19, 3.0), (24, 4.0), (28, 5.0), (31, 6.0)];

/// A spectrogram row with each note's likely overtones taken off the notes
/// above it (as if each overtone were `1/n` of its note): the third and
/// fifth a note's overtones fall on would otherwise count as notes played.
fn without_overtones(row: &[f32; SEMITONES]) -> [f32; SEMITONES] {
    std::array::from_fn(|i| {
        let overtones: f32 = OVERTONES
            .iter()
            .filter(|&&(up, _)| up <= i)
            .map(|&(up, n)| row[i - up] / n)
            .sum();
        (row[i] - overtones).max(0.0)
    })
}

fn unit(v: [f32; 12]) -> [f32; 12] {
    let total = v.iter().sum::<f32>().max(f32::EPSILON);
    v.map(|x| x / total)
}

/// The tonality of a chroma and its bass chroma; `None` when too little of
/// the chroma fits a seven note scale.
pub fn estimate(all: &[f32; 12], bass: &[f32; 12]) -> Option<Estimate> {
    let share = |root: u8| -> f32 {
        MAJOR_STEPS
            .iter()
            .map(|&s| all[usize::from((root + s) % 12)])
            .sum()
    };
    let (set, best_share) = (0..12u8)
        .map(|r| (r, share(r)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    if best_share < TONAL_SHARE {
        return None;
    }
    let score = |root: u8| -> f32 {
        let r = usize::from(root % 12);
        BASS_WEIGHT * bass[r] + all[r] + FIFTH_WEIGHT * all[(r + 7) % 12]
    };
    let mut roots: Vec<(usize, f32)> = MAJOR_STEPS
        .iter()
        .enumerate()
        .map(|(degree, &s)| (degree, score(set + s)))
        .collect();
    roots.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (degree, top) = roots[0];
    let next = roots.get(1).map_or(0.0, |r| r.1);
    let root_bass = bass[usize::from((set + MAJOR_STEPS[degree]) % 12)];
    let other_bass = MAJOR_STEPS
        .iter()
        .enumerate()
        .filter(|&(d, _)| d != degree)
        .map(|(_, &s)| bass[usize::from((set + s) % 12)])
        .fold(0.0f32, f32::max);
    let clear = top > f32::EPSILON
        && (top - next) / top >= CLEAR_MARGIN
        && root_bass - other_bass >= BASS_LEAD;
    let mode = Scale::MODES[degree];
    Some(Estimate {
        tonality: Tonality {
            root: (set + MAJOR_STEPS[degree]) % 12,
            scale: if clear { mode } else { mode.quality() },
        },
        clear,
        share: best_share,
    })
}

/// Holds a reading until enough estimates agree on another.
#[derive(Debug, Default, Clone)]
struct Hold {
    reading: Reading,
    /// Estimates in a row that gave the shown tonality.
    agreeing: u8,
    candidate: Option<(Option<Tonality>, u8)>,
}

impl Hold {
    fn note(&mut self, estimate: Option<Estimate>, silent: bool) -> Reading {
        if silent {
            *self = Self::default();
            return self.reading;
        }
        let seen = estimate.map(|e| e.tonality);
        let clear = estimate.is_some_and(|e| e.clear);
        if self.reading.tonality.is_none() && seen.is_some() {
            self.reading.tonality = seen;
            self.agreeing = 1;
            self.candidate = None;
        } else if seen == self.reading.tonality {
            self.agreeing = self.agreeing.saturating_add(1);
            self.candidate = None;
        } else {
            let count = match self.candidate {
                Some((c, n)) if c == seen => n + 1,
                _ => 1,
            };
            self.candidate = Some((seen, count));
            if count >= AGREE {
                self.reading.tonality = seen;
                self.agreeing = count;
                self.candidate = None;
            }
        }
        self.reading.steady = self.reading.tonality.is_some()
            && self.agreeing >= AGREE
            && self.candidate.is_none()
            && clear;
        self.reading
    }
}

/// Follows the key of a stereo stream at `sample_rate`.
#[derive(Debug)]
pub struct LiveKey {
    resampler: Resampler,
    /// Mono input not yet fully used, from absolute sample `input_start`.
    input: Vec<f32>,
    input_start: usize,
    /// The absolute index of the next output sample.
    produced: usize,
    window: VecDeque<f32>,
    since_estimate: usize,
    hold: Hold,
}

impl LiveKey {
    pub fn new(sample_rate: u32) -> Self {
        let window = WINDOW_S * ANALYSIS_RATE as usize;
        Self {
            resampler: Resampler::new(sample_rate.max(1), ANALYSIS_RATE),
            input: Vec::new(),
            input_start: 0,
            produced: 0,
            window: VecDeque::with_capacity(window),
            since_estimate: 0,
            hold: Hold::default(),
        }
    }

    /// Takes interleaved stereo samples; gives a new reading each time an
    /// estimate is made (about once a [`HOP_S`]).
    pub fn feed(&mut self, stereo: &[f32]) -> Option<Reading> {
        let (frames, _) = stereo.as_chunks::<2>();
        self.input
            .extend(frames.iter().map(|&[l, r]| l.midpoint(r)));
        let total = self.input_start + self.input.len();
        let capacity = WINDOW_S * ANALYSIS_RATE as usize;
        let hop = (HOP_S * ANALYSIS_RATE as f32) as usize;
        let mut reading = None;
        loop {
            let span = self.resampler.input_span(self.produced..self.produced + 1);
            if span.end > total as isize {
                break;
            }
            let (input, start) = (&self.input, self.input_start);
            let x = self
                .resampler
                .at(total, self.produced, |i| input[i - start]);
            self.produced += 1;
            if self.window.len() == capacity {
                self.window.pop_front();
            }
            self.window.push_back(x);
            self.since_estimate += 1;
            if self.since_estimate >= hop
                && self.window.len() as f32 >= FIRST_S * ANALYSIS_RATE as f32
            {
                self.since_estimate = 0;
                reading = Some(self.estimate_now(hop));
            }
        }
        let needed = self.resampler.input_span(self.produced..self.produced + 1);
        let keep_from = usize::try_from(needed.start.max(0))
            .unwrap_or(0)
            .clamp(self.input_start, total);
        self.input.drain(..keep_from - self.input_start);
        self.input_start = keep_from;
        reading
    }

    fn estimate_now(&mut self, hop: usize) -> Reading {
        let window = self.window.make_contiguous();
        let last = &window[window.len().saturating_sub(hop)..];
        let rms = (last.iter().map(|x| x * x).sum::<f32>() / last.len().max(1) as f32).sqrt();
        let silent = rms < SILENT_RMS;
        let estimate = if silent {
            None
        } else {
            chromas(&semitone_spectrogram(window)).and_then(|(all, bass)| estimate(&all, &bass))
        };
        if silent {
            // What played before the silence says nothing of what comes next.
            self.window.clear();
        }
        self.hold.note(estimate, silent)
    }
}

#[cfg(test)]
mod tests;
