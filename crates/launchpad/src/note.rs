//! Note mode's pad layouts: which note each of the 8x8 pads plays, and
//! its colour against the scale.
//!
//! - chromatic: a row up is a fourth (5 semitones), a column right a
//!   semitone; the 12 notes from the key.
//! - diatonic: a row up is a third (3 scale steps), a column right one
//!   scale step.
//! - chords: a column right is a third (2 scale steps), a row up one step.
//! - absolute: the bottom left pad is a fixed note (C) whatever the key;
//!   relative: it is the key's root.
//!
//! Pads (x = column 0..7 from the left, y = row 0..7 from the bottom) that
//! come out above 127 or below 0 play nothing.

use crate::live::types::TRACKS;

pub const SCALE_MAX: usize = 12;

/// A scale: its notes as semitones above the root (the first 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    pub name: &'static str,
    /// Notes in the scale, 1..`SCALE_MAX`.
    pub n: u8,
    pub iv: [u8; SCALE_MAX],
}

impl Scale {
    /// The scale whose notes are the bits of `mask` (bit k: k semitones
    /// above the root).
    pub const fn from_mask(name: &'static str, mask: u16) -> Self {
        let mut iv = [0u8; SCALE_MAX];
        let mut n = 0usize;
        let mut k = 0u8;
        while k < 12 {
            if (mask >> k) & 1 != 0 {
                iv[n] = k;
                n += 1;
            }
            k += 1;
        }
        // n <= 12: fits a u8.
        Self {
            name,
            n: n as u8,
            iv,
        }
    }

    /// The scale's notes as a 12-bit mask.
    pub fn mask(&self) -> u16 {
        self.notes().iter().fold(0, |m, &k| m | 1 << k)
    }

    pub fn notes(&self) -> &[u8] {
        &self.iv[..usize::from(self.n)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    Chromatic,
    #[default]
    Diatonic,
    Chords,
}

/// The root (bright purple).
pub const COLOR_ROOT: u8 = 49;
/// The scale's 3rd and 5th step.
pub const COLOR_HIGHLIGHT: u8 = 37;
pub const COLOR_IN_SCALE: u8 = 38;
/// A note outside the scale (never white: the track pads' colour).
pub const COLOR_OUT_OF_SCALE: u8 = 43;
/// Against major: a note in natural minor but not in major.
pub const COLOR_MINOR_ONLY: u8 = 46;
/// A note the Digitone sounds.
pub const COLOR_PLAYING: u8 = 21;

const TOP_OCTAVE_DIATONIC: u8 = 6;
const TOP_OCTAVE_OTHER: u8 = 7;
const DEFAULT_OCTAVE: u8 = 3;
const CHROMATIC_SIZE: i32 = 12;
const CHROMATIC_ROW_STEP: i32 = 5;
const DIATONIC_ROW_STEP: i32 = 3;
const CHORDS_COLUMN_STEP: i32 = 2;
const MAJOR: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
const MAJOR_MASK: u16 = 0xAB5;
const MINOR_MASK: u16 = 0x5AD;

/// The layout's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notes {
    pub layout: Layout,
    /// 0 C .. 11 B.
    pub key: u8,
    /// The bottom left pad is in MIDI octave `octave + 1`: 0..5 diatonic,
    /// 0..6 otherwise.
    pub octave: u8,
    pub absolute: bool,
    /// A row is a run of scale steps (chords: a column is).
    pub horizontal: bool,
    /// The Digitone track the pads play on, 0..15.
    pub track: u8,
}

/// What one pad plays and how it lights.
#[allow(
    clippy::struct_excessive_bools,
    reason = "four facts of one note against the scale, which the colour rule reads in turn"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pad {
    /// The MIDI note; `None`: the pad plays nothing.
    pub note: Option<u8>,
    /// The scale's root (any octave).
    pub root: bool,
    /// The scale's 3rd or 5th step.
    pub highlight: bool,
    /// In the reference scale (the current one, or major for a scale of 12).
    pub in_scale: bool,
    /// Not in the reference, which is major, but in natural minor.
    pub minor_only: bool,
}

impl Default for Notes {
    /// Diatonic, C, octave 3, relative, track 0.
    fn default() -> Self {
        Self {
            layout: Layout::Diatonic,
            key: 0,
            octave: DEFAULT_OCTAVE,
            absolute: false,
            horizontal: true,
            track: 0,
        }
    }
}

fn top_octave(layout: Layout) -> u8 {
    if layout == Layout::Diatonic {
        TOP_OCTAVE_DIATONIC
    } else {
        TOP_OCTAVE_OTHER
    }
}

impl Notes {
    /// Sets the orientation and pulls the octave under the layout's top.
    pub fn set_layout(&mut self, l: Layout) {
        self.layout = l;
        self.horizontal = l != Layout::Chords;
        let top = top_octave(l);
        if self.octave >= top {
            self.octave = top - 1;
        }
    }

    /// One octave up (`dir` > 0) or down, inside the layout's octaves.
    pub fn octave_step(&mut self, dir: i32) {
        if dir > 0 && self.octave + 1 < top_octave(self.layout) {
            self.octave += 1;
        } else if dir < 0 && self.octave > 0 {
            self.octave -= 1;
        }
    }

    /// How many octaves the layout has.
    pub fn octaves(self) -> u8 {
        top_octave(self.layout)
    }

    /// An octave past the layout's last changes nothing.
    pub fn set_octave(&mut self, octave: u8) {
        if octave < top_octave(self.layout) {
            self.octave = octave;
        }
    }

    /// One track left / right, no wrap.
    pub fn track_step(&mut self, dir: i32) {
        if dir > 0 && usize::from(self.track) + 1 < TRACKS {
            self.track += 1;
        } else if dir < 0 && self.track > 0 {
            self.track -= 1;
        }
    }

    /// Where index 0 sits: absolute puts the bottom left pad on C.
    fn origin(self, sc: &Scale) -> i32 {
        if !self.absolute {
            return 0;
        }
        let first = i32::from(self.key);
        if self.layout == Layout::Chromatic {
            return -first;
        }
        let n = i32::from(sc.n);
        sc.notes()
            .iter()
            .position(|&iv| first + i32::from(iv) >= 12)
            .map_or(0, |k| k as i32 - n)
    }

    fn pad_index(self, sc: &Scale, x: u8, y: u8) -> i32 {
        let origin = self.origin(sc);
        let (x, y) = (i32::from(x), i32::from(y));
        if self.layout == Layout::Chromatic {
            (origin + x) + CHROMATIC_ROW_STEP * y
        } else if self.horizontal {
            (origin + x) + DIATONIC_ROW_STEP * y
        } else {
            CHORDS_COLUMN_STEP * x + (origin + y)
        }
    }

    /// The note `index` steps along the scale (chromatic: semitones) from
    /// the layout's origin.
    fn at_index(self, sc: &Scale, index: i32) -> Pad {
        let chromatic = self.layout == Layout::Chromatic;
        let size = if chromatic {
            CHROMATIC_SIZE
        } else {
            i32::from(sc.n.max(1))
        };
        let k = index.rem_euclid(size);
        let rel = if chromatic {
            k
        } else {
            i32::from(sc.iv[k as usize])
        };
        let midi = (i32::from(self.octave) + 1) * 12
            + 12 * index.div_euclid(size)
            + i32::from(self.key)
            + rel;
        let reference: &[u8] = if sc.n as usize == SCALE_MAX {
            &MAJOR
        } else {
            sc.notes()
        };
        let mask = reference.iter().fold(0u16, |m, &k| m | 1 << k);
        let in_scale = (mask >> rel) & 1 != 0;
        let step = |i: usize| reference.get(i).is_some_and(|&s| i32::from(s) == rel);
        Pad {
            note: u8::try_from(midi).ok().filter(|&m| m < 128),
            root: rel == 0,
            highlight: step(2) || step(4),
            in_scale,
            minor_only: mask == MAJOR_MASK && !in_scale && (MINOR_MASK >> rel) & 1 != 0,
        }
    }

    /// The pad at column `x`, row `y` (0 the bottom).
    pub fn pad(self, sc: &Scale, x: u8, y: u8) -> Pad {
        self.at_index(sc, self.pad_index(sc, x, y))
    }

    /// The step modes' 4x4 keyboard: 16 different notes, key `i = y * 4 +
    /// x` (the bottom left 0), the scale's steps one after the other from
    /// the origin (a row up = 4 steps; chromatic: semitones). Chords gives
    /// the same keys as diatonic.
    pub fn key(self, sc: &Scale, i: u8) -> Pad {
        let mut t = self;
        if t.layout == Layout::Chords {
            t.layout = Layout::Diatonic;
        }
        t.at_index(sc, t.origin(sc) + i32::from(i))
    }
}

/// A pad's palette index; playing wins over everything; a pad that plays
/// nothing is dark.
pub fn color(p: &Pad, playing: bool) -> u8 {
    if p.note.is_none() {
        0
    } else if playing {
        COLOR_PLAYING
    } else if p.root {
        COLOR_ROOT
    } else if p.highlight {
        COLOR_HIGHLIGHT
    } else if p.in_scale {
        COLOR_IN_SCALE
    } else if p.minor_only {
        COLOR_MINOR_ONLY
    } else {
        COLOR_OUT_OF_SCALE
    }
}

#[cfg(test)]
mod tests;
