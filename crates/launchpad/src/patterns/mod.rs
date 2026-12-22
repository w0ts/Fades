//! The Session page: the Digitone's 128 patterns, 8 banks (A..H) of 16.
//! Two pad rows per bank, four banks a page, from the top: A01..A08,
//! A09..A16, then B, C, D; up / down switch to banks E..H and back. The
//! playing pattern green, pulsing; a cued one green, flashing; a pattern
//! of the chain green's third; a pattern that holds trigs red's third; an
//! empty pattern (or one not read yet) dark.
//!
//! What it knows comes from the Digitone: PATTERNS per bank, read once for
//! all 8 banks when the page opens (one request every `OPEN_GAP_MS`), then
//! only the playing pattern's bank every `POLL_MS` while the page is
//! shown, nothing while it is closed; PATTERN's answer or read: the next
//! pattern. With the protocol-7 status the playing and next patterns come
//! with it: no PATTERN read, and the playing bank only every
//! `POLL_SLOW_MS` (for its trigs). CHAIN: read when the page opens, after
//! a SET or a CLEAR, and when the status's chain count changes.
//!
//! A press cues its pattern: it flashes at once, and the Digitone's
//! "nothing next" is not believed for `CUE_HOLD_MS`. A chain: pads pressed
//! while the first pad is still held (on either page) follow it, in order;
//! letting go of the first pad sends them all (CHAIN SET, 2..64; the first
//! was already cued). Holding the playing pattern's pad alone for
//! `CLEAR_HOLD_MS` clears the chain.

mod chain;
mod frame;
mod reads;

#[cfg(test)]
mod tests;

pub use chain::{Press, Release};
pub use reads::{OK_CHAIN, OK_CUE, OK_LIVE7, OK_READS, Req};

use crate::live::types::{self, BANK_PATTERNS, BANKS, CHAIN_MAX, NO_PATTERN, PATTERNS};

/// The two pages: banks A..D, E..H.
pub const HALVES: u8 = 2;
pub const BANKS_SHOWN: u8 = 4;
/// The opening reads, one bank each, this far apart.
pub const OPEN_GAP_MS: u32 = 60;
/// Then the playing pattern's bank, this often ...
pub const POLL_MS: u32 = 500;
/// ... or this often when the status gives the playing and next patterns.
pub const POLL_SLOW_MS: u32 = 2000;
/// A press's cue is not undone by an older "nothing next".
pub const CUE_HOLD_MS: u32 = 500;
/// The playing pattern's pad held alone this long clears the chain.
pub const CLEAR_HOLD_MS: u32 = 1000;
/// Green, pulsing.
pub const COLOR_PLAYING: u8 = 21;
/// Green, flashing with dark.
pub const COLOR_CUED: u8 = 21;
/// Green's third: a pattern of the chain (and of one being built).
pub const COLOR_CHAIN: u8 = 23;
/// Red's third: a pattern that holds trigs.
pub const COLOR_FILLED: u8 = 7;

const ROWS_PER_BANK: u8 = 2;
const PADS_PER_ROW: u8 = 8;

/// The Session page.
#[derive(Debug, Clone)]
pub struct Patterns {
    /// Bit k: pattern 16 x bank + k holds a trig.
    mask: [u16; BANKS],
    /// Bit b: bank b has been read.
    have: u8,
    playing: Option<u8>,
    cued: Option<u8>,
    /// 0: banks A..D, 1: E..H.
    half: u8,
    /// The next bank of the opening reads; `BANKS` when they are done.
    sweep: usize,
    /// A PATTERN read goes with the next request ...
    cue_due: bool,
    /// ... and a bank that never answered, after it.
    retry_due: bool,
    /// The last read since the page opened.
    last: Option<u32>,
    /// The last cue pressed.
    cue_ms: u32,
    /// Bit p: pattern p is in the Digitone's chain (as last read or sent).
    chain: u128,
    /// The chain's length as the Digitone last said.
    chain_count: u16,
    /// CHAIN is to be read from `chain_first`.
    chain_due: bool,
    chain_first: u8,
    /// A pad held (0..63) and since when: the first pattern of a chain.
    hold: Option<(u8, u32)>,
    /// The chain being built (it stays after it is sent, until the next
    /// press).
    build: Vec<u8>,
}

impl Default for Patterns {
    fn default() -> Self {
        Self::new()
    }
}

impl Patterns {
    /// Nothing known; nothing read until the page opens.
    pub fn new() -> Self {
        Self {
            mask: [0; BANKS],
            have: 0,
            playing: None,
            cued: None,
            half: 0,
            sweep: BANKS,
            cue_due: false,
            retry_due: false,
            last: None,
            cue_ms: 0,
            chain: 0,
            chain_count: 0,
            chain_due: false,
            chain_first: 0,
            hold: None,
            build: Vec::with_capacity(CHAIN_MAX),
        }
    }

    /// The page opens (or live control came back): every bank is read
    /// again, the chain, then PATTERN once (a build without it says so at
    /// once, not at the first press). A pad held when the page was left
    /// is forgotten.
    pub fn open(&mut self) {
        self.sweep = 0;
        self.last = None;
        self.cue_due = true;
        self.retry_due = false;
        self.chain_due = true;
        self.chain_first = 0;
        self.hold = None;
        self.build.clear();
    }

    /// Live control went away: nothing known is shown any more (the page
    /// shown stays).
    pub fn forget(&mut self) {
        let (half, sweep) = (self.half, self.sweep);
        *self = Self::new();
        self.half = half;
        self.sweep = sweep;
    }

    /// The Digitone's PATTERNS answer: one bank.
    pub fn on_patterns(&mut self, p: &types::Patterns) {
        let bank = usize::from(p.bank);
        if bank >= BANKS || usize::from(p.playing) >= PATTERNS {
            return;
        }
        self.mask[bank] = p.mask;
        self.have |= 1 << bank;
        self.playing = Some(p.playing);
        if self.cued == self.playing {
            self.cued = None; // the cued pattern plays now
        }
    }

    /// The playing and next patterns (PATTERN's answer, or the protocol-7
    /// status); `next` `NO_PATTERN`: nothing cued.
    pub fn on_next(&mut self, playing: u8, next: u8, now_ms: u32) {
        if usize::from(playing) >= PATTERNS || (usize::from(next) >= PATTERNS && next != NO_PATTERN)
        {
            return;
        }
        self.playing = Some(playing);
        if next != NO_PATTERN && next != playing {
            self.cued = Some(next);
        } else if self.cued == Some(playing) || now_ms.wrapping_sub(self.cue_ms) >= CUE_HOLD_MS {
            self.cued = None; // (a press's cue is kept a moment: this may be older)
        }
    }

    /// A press cued `pattern`: it flashes until the Digitone says
    /// otherwise.
    pub fn cue(&mut self, pattern: u8, now_ms: u32) {
        if usize::from(pattern) < PATTERNS {
            self.cued = Some(pattern);
            self.cue_ms = now_ms;
        }
    }

    /// No cue shown (a Digitone that refuses PATTERN).
    pub fn clear_cue(&mut self) {
        self.cued = None;
    }

    pub fn playing(&self) -> Option<u8> {
        self.playing
    }

    pub fn cued(&self) -> Option<u8> {
        self.cued
    }

    /// 0: banks A..D shown, 1: E..H.
    pub fn half(&self) -> u8 {
        self.half
    }

    /// The pattern of pad (x, y from the bottom) on the half shown.
    pub fn pattern_of_pad(&self, x: u8, y: u8) -> u8 {
        let r = 7 - (y & 7);
        let bank = self.half * BANKS_SHOWN + r / ROWS_PER_BANK;
        bank * BANK_PATTERNS as u8 + (r % ROWS_PER_BANK) * PADS_PER_ROW + (x & 7)
    }

    /// Up (-1) / down (+1): the half; `true` when it changed.
    pub fn half_step(&mut self, dir: i8) -> bool {
        if dir < 0 && self.half > 0 {
            self.half -= 1;
            return true;
        }
        if dir > 0 && self.half + 1 < HALVES {
            self.half += 1;
            return true;
        }
        false
    }
}

/// "A01" .. "H16".
pub fn name(pattern: u8) -> String {
    let bank = (pattern / BANK_PATTERNS as u8) % BANKS as u8;
    let k = pattern % BANK_PATTERNS as u8 + 1;
    format!("{}{k:02}", char::from(b'A' + bank))
}
