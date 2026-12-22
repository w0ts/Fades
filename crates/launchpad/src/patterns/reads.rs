//! What to ask the Digitone, and when: the opening reads, the chain, the
//! polls of the playing bank.

use crate::live::types::{self, BANK_PLAYING, BANKS, CHAIN_MAX};

use super::{OPEN_GAP_MS, POLL_MS, POLL_SLOW_MS, Patterns};

/// A request to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Req {
    /// PATTERNS: bank 0..7, or `BANK_PLAYING`.
    Bank(u8),
    /// PATTERN read (how 255).
    CueRead,
    /// CHAIN read from this index.
    ChainRead(u8),
}

/// What the Digitone takes (`due`'s `ok`): PATTERNS ...
pub const OK_READS: u8 = 1;
/// ... PATTERN ...
pub const OK_CUE: u8 = 2;
/// ... CHAIN ...
pub const OK_CHAIN: u8 = 4;
/// ... and the status is protocol 7 (the patterns come with it).
pub const OK_LIVE7: u8 = 8;

impl Patterns {
    /// The next request due at `now_ms` (send it and ask again at once),
    /// else `None`; `ok`: the `OK_*` bits. The opening reads, one bank per `OPEN_GAP_MS`; the
    /// chain when due; then every `POLL_MS` (`POLL_SLOW_MS` with protocol
    /// 7) the playing bank, the PATTERN read right after it (not with
    /// protocol 7), and one bank that never answered.
    pub fn due(&mut self, now_ms: u32, ok: u8) -> Option<Req> {
        let reads = ok & OK_READS != 0;
        let live7 = ok & OK_LIVE7 != 0;
        if !reads {
            self.sweep = BANKS; // a Digitone without PATTERNS: no bank to read
        }
        if self.sweep < BANKS {
            if self
                .last
                .is_some_and(|at| now_ms.wrapping_sub(at) < OPEN_GAP_MS)
            {
                return None;
            }
            let bank = self.sweep as u8;
            self.sweep += 1;
            return Some(self.bank_req(now_ms, bank));
        }
        if std::mem::take(&mut self.chain_due) && ok & OK_CHAIN != 0 {
            return Some(Req::ChainRead(self.chain_first));
        }
        if std::mem::take(&mut self.cue_due) && ok & OK_CUE != 0 && !live7 {
            return Some(Req::CueRead);
        }
        if !reads {
            return None;
        }
        if std::mem::take(&mut self.retry_due)
            && let Some(b) = self.missing_bank()
        {
            return Some(Req::Bank(b)); // a request lost on the way, one per poll
        }
        let poll = if live7 { POLL_SLOW_MS } else { POLL_MS };
        let at = self.last?; // (not open: nothing)
        if now_ms.wrapping_sub(at) < poll {
            return None;
        }
        self.cue_due = true;
        self.retry_due = true;
        Some(self.bank_req(now_ms, BANK_PLAYING))
    }

    /// CHAIN READ's answer (one part).
    pub fn on_chain(&mut self, c: &types::Chain) {
        if c.first == 0 {
            self.chain = 0;
        }
        self.chain |= u128::from_le_bytes(c.member);
        self.chain_count = c.count;
        if c.count == 0 {
            self.chain = 0;
        }
        let next = usize::from(c.first) + usize::from(c.k);
        if c.k != 0 && next < usize::from(c.count) && next < CHAIN_MAX {
            self.chain_due = true; // more than one answer holds: the rest
            self.chain_first = next as u8;
        }
    }

    /// The chain's length in the status: a change reads it again.
    pub fn on_chain_count(&mut self, count: u16) {
        if count != self.chain_count {
            self.chain_count = count;
            self.chain_due = true;
            self.chain_first = 0;
        }
    }

    fn bank_req(&mut self, now_ms: u32, bank: u8) -> Req {
        self.last = Some(now_ms);
        Req::Bank(bank)
    }

    /// The first bank not read yet.
    fn missing_bank(&self) -> Option<u8> {
        (0..BANKS as u8).find(|b| self.have & (1 << b) == 0)
    }
}
