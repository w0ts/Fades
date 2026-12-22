//! A pad pressed cues its pattern and starts a chain; the pads pressed
//! while it is held follow it; its release sends the chain, or clears it.

use crate::live::types::{CHAIN_MAX, CHAIN_MIN};

use super::{CLEAR_HOLD_MS, Patterns};

/// What a pad press is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// The first pad held: cue its pattern (and start a chain).
    Cue,
    /// Added to the chain of the pad held.
    Added,
    /// The chain is full (`CHAIN_MAX`): not added.
    Full,
}

/// What the held pad's release asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    /// CHAIN SET of `chain_list()`.
    Set,
    /// CHAIN CLEAR.
    Clear,
}

impl Patterns {
    /// Pad `pad` (0..63, y * 8 + x) pressed for `pattern`: the first one
    /// held is a cue and the start of a chain; with it held, the others
    /// are added to the chain.
    pub fn press(&mut self, pad: u8, pattern: u8, now_ms: u32) -> Press {
        if self.hold.is_none() {
            self.hold = Some((pad, now_ms));
            self.build.clear();
            self.build.push(pattern);
            return Press::Cue;
        }
        if self.build.len() >= CHAIN_MAX {
            return Press::Full;
        }
        self.build.push(pattern);
        Press::Added
    }

    /// A pad let go: the held one sends its chain (2 or more), or, the
    /// playing pattern held alone `CLEAR_HOLD_MS`, clears it; `None` for
    /// anything else.
    pub fn release(&mut self, pad: u8, now_ms: u32) -> Option<Release> {
        let (_, since) = self.hold.filter(|&(p, _)| p == pad)?;
        self.hold = None;
        if self.build.len() >= CHAIN_MIN {
            return Some(Release::Set);
        }
        let first = self.build.first().copied();
        self.build.clear();
        (first.is_some() && first == self.playing && now_ms.wrapping_sub(since) >= CLEAR_HOLD_MS)
            .then_some(Release::Clear)
    }

    /// Pad `pad` is the one held.
    pub fn holds(&self, pad: u8) -> bool {
        self.hold.is_some_and(|(p, _)| p == pad)
    }

    /// The chain being built, in order (after `Release::Set` the one to
    /// send; it stays until the next press).
    pub fn chain_list(&self) -> &[u8] {
        &self.build
    }

    /// The chain was sent: shown at once, read back.
    pub fn chain_sent(&mut self) {
        self.chain = self.build.iter().fold(0, |c, &p| c | 1u128 << p);
        self.chain_due = true;
        self.chain_first = 0;
    }

    /// The chain was cleared: shown at once, read back.
    pub fn chain_cleared(&mut self) {
        self.chain = 0;
        self.build.clear();
        self.chain_due = true;
        self.chain_first = 0;
    }

    /// A pattern of the chain being built (lit before the Digitone hears
    /// of it).
    pub(super) fn in_build(&self, p: u8) -> bool {
        self.build.len() >= CHAIN_MIN && self.build.contains(&p)
    }

    /// A pattern of the Digitone's chain.
    pub(super) fn in_chain(&self, p: u8) -> bool {
        p < 128 && (self.chain >> p) & 1 != 0
    }
}
