// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The cue flag a host holds on the DN2 so that its Overbridge cue pair
//! (channels 40/41) carries the cued track instead of the DN2's input.
//!
//! The flag is LIVE ON's bit 0x20, held under live control's 10 s lease:
//! any live request renews it, so LIVE STATUS is asked every 1.5 s. The
//! LIVE ON bits are one set per DN2, shared with the other hosts (the
//! Wishes app holds 0x10): the bits already held are kept, 0x20 is added,
//! and on the way out only 0x20 is taken away. The pair counts as the cue
//! only once a LIVE STATUS shows the bit held. A build before live
//! protocol 21 does not know the bit: the cue stays off there.
//!
//! Pure: the caller sends the bytes returned and feeds the replies.

use std::time::{Duration, Instant};

use crate::wishes::frame::{Reply, encode};

/// 44 LIVE: sub 0 STATUS, 1 ON {bits}, 2 OFF.
pub const CMD_LIVE: u8 = 44;
const SUB_STATUS: u8 = 0;
const SUB_ON: u8 = 1;
const SUB_OFF: u8 = 2;
/// LIVE ON's bit for the cue pair (`LC_OBCUE`).
pub const LC_OBCUE: u8 = 0x20;
/// The first live protocol that knows `LC_OBCUE`.
pub const MIN_PROTO_OBCUE: u8 = 21;
/// How often LIVE STATUS is asked: well inside the 10 s lease.
pub const POLL: Duration = Duration::from_millis(1500);
/// This host's sequence numbers: apart from the USB mode keeper's (0x5A00)
/// and the Wishes app's (0x7B00); bit 15 is never set.
const SEQ_BASE: u16 = 0x5B00;
const ST_OK: u8 = 0;

/// What the DN2 says of the cue flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueFlag {
    /// Not known yet, or asked for and not confirmed.
    Waiting,
    /// Held: the cue pair carries the cued track.
    Held,
    /// The DN2's build does not know the flag (live protocol before 21).
    Unsupported,
}

#[derive(Debug)]
pub struct CueLease {
    seq: u8,
    status_seq: Option<u16>,
    on_seq: Option<u16>,
    polled: Option<Instant>,
    /// The LIVE ON bits the last LIVE STATUS showed.
    bits: u8,
    flag: CueFlag,
}

impl Default for CueLease {
    fn default() -> Self {
        Self::new()
    }
}

impl CueLease {
    pub fn new() -> Self {
        Self {
            seq: 0,
            status_seq: None,
            on_seq: None,
            polled: None,
            bits: 0,
            flag: CueFlag::Waiting,
        }
    }

    pub fn flag(&self) -> CueFlag {
        self.flag
    }

    /// The cue pair carries the cued track.
    pub fn held(&self) -> bool {
        self.flag == CueFlag::Held
    }

    fn next_seq(&mut self) -> u16 {
        self.seq = self.seq.wrapping_add(1);
        SEQ_BASE | u16::from(self.seq)
    }

    /// The LIVE STATUS to send now, when one is due.
    pub fn tick(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.flag == CueFlag::Unsupported || self.polled.is_some_and(|t| now - t < POLL) {
            return None;
        }
        self.polled = Some(now);
        let seq = self.next_seq();
        self.status_seq = Some(seq);
        Some(encode(seq, CMD_LIVE, &[SUB_STATUS]))
    }

    /// A reply from the DN2; returns the LIVE ON to send when the flag is
    /// not held. Replies to other commands or other hosts are ignored.
    pub fn on_reply(&mut self, r: &Reply) -> Option<Vec<u8>> {
        if r.cmd != CMD_LIVE {
            return None;
        }
        if self.on_seq == Some(r.seq) {
            self.on_seq = None;
            if r.status != ST_OK {
                // The build refuses the bit (or live control is off on the
                // DN2): the next status says which.
                self.flag = CueFlag::Waiting;
            }
            return None;
        }
        if self.status_seq != Some(r.seq) {
            return None;
        }
        self.status_seq = None;
        let (Some(&proto), Some(&bits)) = (r.data.first(), r.data.get(1)) else {
            self.flag = CueFlag::Waiting;
            return None;
        };
        if r.status != ST_OK {
            self.flag = CueFlag::Waiting;
            return None;
        }
        if proto < MIN_PROTO_OBCUE {
            self.flag = CueFlag::Unsupported;
            return None;
        }
        self.bits = bits;
        if bits & LC_OBCUE != 0 {
            self.flag = CueFlag::Held;
            return None;
        }
        self.flag = CueFlag::Waiting;
        let seq = self.next_seq();
        self.on_seq = Some(seq);
        Some(encode(seq, CMD_LIVE, &[SUB_ON, bits | LC_OBCUE]))
    }

    /// What to send on the way out: the other hosts' bits kept, or live
    /// control off when no other host holds any. Nothing when the flag was
    /// never asked for.
    pub fn end(&mut self) -> Option<Vec<u8>> {
        let asked = self.flag == CueFlag::Held || self.on_seq.is_some();
        self.flag = CueFlag::Waiting;
        if !asked {
            return None;
        }
        let rest = self.bits & !LC_OBCUE;
        let seq = self.next_seq();
        Some(if rest == 0 {
            encode(seq, CMD_LIVE, &[SUB_OFF])
        } else {
            encode(seq, CMD_LIVE, &[SUB_ON, rest])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wishes::frame::{HEADER, unpack7};

    fn reply(seq: u16, status: u8, data: &[u8]) -> Reply {
        Reply {
            seq,
            cmd: CMD_LIVE,
            status,
            data: data.to_vec(),
        }
    }

    /// The (seq, args) of a LIVE request.
    fn args(bytes: &[u8]) -> (u16, Vec<u8>) {
        let body = bytes
            .strip_prefix(&HEADER[..])
            .and_then(|b| b.strip_suffix(&[0xF7]))
            .expect("a framed request");
        let d = unpack7(body);
        assert_eq!(d[2], CMD_LIVE);
        (u16::from_be_bytes([d[0], d[1]]), d[3..].to_vec())
    }

    #[test]
    fn the_flag_is_asked_with_the_other_hosts_bits_kept_and_held_once_confirmed() {
        let mut lease = CueLease::new();
        let t = Instant::now();
        let (seq, a) = args(&lease.tick(t).unwrap());
        assert_eq!(a, [SUB_STATUS]);
        let on = lease.on_reply(&reply(seq, 0, &[21, 0x10, 10])).unwrap();
        let (on_seq, a) = args(&on);
        assert_eq!(a, [SUB_ON, 0x10 | LC_OBCUE], "the app's 0x10 is kept");
        assert!(!lease.held(), "not before a status shows it");
        assert_eq!(lease.on_reply(&reply(on_seq, 0, &[])), None);
        assert!(lease.tick(t + POLL / 2).is_none(), "polls every 1.5 s");
        let (seq, _) = args(&lease.tick(t + POLL).unwrap());
        assert_eq!(lease.on_reply(&reply(seq, 0, &[21, 0x30, 10])), None);
        assert!(lease.held());
    }

    #[test]
    fn a_host_that_takes_the_bit_away_gets_it_asked_back() {
        let mut lease = CueLease::new();
        let t = Instant::now();
        let (seq, _) = args(&lease.tick(t).unwrap());
        lease.on_reply(&reply(seq, 0, &[21, 0x20, 10]));
        assert!(lease.held());
        let (seq, _) = args(&lease.tick(t + POLL).unwrap());
        let on = lease.on_reply(&reply(seq, 0, &[21, 0x10, 10])).unwrap();
        assert!(!lease.held(), "the pair is the input again until confirmed");
        assert_eq!(args(&on).1, [SUB_ON, 0x30]);
    }

    #[test]
    fn an_older_build_leaves_the_cue_off_and_is_not_asked_again() {
        let mut lease = CueLease::new();
        let t = Instant::now();
        let (seq, _) = args(&lease.tick(t).unwrap());
        assert_eq!(lease.on_reply(&reply(seq, 0, &[20, 0, 10])), None);
        assert_eq!(lease.flag(), CueFlag::Unsupported);
        assert!(lease.tick(t + POLL * 4).is_none());
        assert!(lease.end().is_none());
    }

    #[test]
    fn leaving_takes_only_the_cue_bit_away() {
        let mut lease = CueLease::new();
        let t = Instant::now();
        let (seq, _) = args(&lease.tick(t).unwrap());
        lease.on_reply(&reply(seq, 0, &[21, 0x30, 10]));
        assert_eq!(args(&lease.end().unwrap()).1, [SUB_ON, 0x10]);

        let mut alone = CueLease::new();
        let (seq, _) = args(&alone.tick(t).unwrap());
        alone.on_reply(&reply(seq, 0, &[21, 0x20, 10]));
        assert_eq!(args(&alone.end().unwrap()).1, [SUB_OFF]);
    }

    #[test]
    fn replies_to_others_are_ignored() {
        let mut lease = CueLease::new();
        let t = Instant::now();
        let (seq, _) = args(&lease.tick(t).unwrap());
        assert_eq!(lease.on_reply(&reply(seq ^ 1, 0, &[21, 0, 10])), None);
        let mut other = reply(seq, 0, &[21, 0, 10]);
        other.cmd = 0x57;
        assert_eq!(lease.on_reply(&other), None);
        assert_eq!(lease.flag(), CueFlag::Waiting);
        assert!(lease.end().is_none(), "never asked: nothing to give back");
    }
}
