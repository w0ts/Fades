// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Whether the box runs Wishes: one HELLO on Wishes' `SysEx` channel. A
//! reply with status 0 is Wishes; any other reply ("unknown command"), or
//! none after two tries, is a box without it (stock firmware, or another
//! Overbridge box), and Fades then sends it nothing else of Wishes.

use std::time::{Duration, Instant};

use super::frame::{self, Reply};

/// Wishes' HELLO: no arguments, answered with status 0.
pub const CMD_HELLO: u8 = 0x01;
/// The probe's own sequence numbers (the keeper uses 0x5A00, the cue lease
/// 0x5B00): only answers to these are read.
const SEQ_BASE: u16 = 0x5C00;
/// How long one try waits for its answer.
pub const WAIT: Duration = Duration::from_millis(600);
/// Tries before the box counts as one without Wishes.
const TRIES: u16 = 2;

/// What the box runs, as far as Fades knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firmware {
    /// The HELLO is out; no answer yet.
    Asking,
    Wishes,
    /// Stock firmware or another box: no Wishes requests for it.
    Other,
}

#[derive(Debug, Clone)]
pub struct Probe {
    firmware: Firmware,
    sent_at: Option<Instant>,
    tries: u16,
}

impl Default for Probe {
    fn default() -> Self {
        Self::new()
    }
}

impl Probe {
    pub fn new() -> Self {
        Self {
            firmware: Firmware::Asking,
            sent_at: None,
            tries: 0,
        }
    }

    pub fn firmware(&self) -> Firmware {
        self.firmware
    }

    /// The HELLO to send now: the first, or a retry once the last one has
    /// waited long enough. After the last try, the box counts as one
    /// without Wishes and nothing more is sent.
    pub fn tick(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.firmware != Firmware::Asking || self.sent_at.is_some_and(|t| now - t < WAIT) {
            return None;
        }
        if self.tries >= TRIES {
            self.firmware = Firmware::Other;
            return None;
        }
        let seq = SEQ_BASE + self.tries;
        self.tries += 1;
        self.sent_at = Some(now);
        Some(frame::encode(seq, CMD_HELLO, &[]))
    }

    /// A reply from the box: only an answer to one of the probe's HELLOs
    /// counts.
    pub fn on_reply(&mut self, reply: &Reply) {
        let ours = (SEQ_BASE..SEQ_BASE + TRIES).contains(&reply.seq);
        if self.firmware != Firmware::Asking || reply.cmd != CMD_HELLO || !ours {
            return;
        }
        self.firmware = if reply.status == 0 {
            Firmware::Wishes
        } else {
            Firmware::Other
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(seq: u16, cmd: u8, status: u8) -> Reply {
        Reply {
            seq,
            cmd,
            status,
            data: Vec::new(),
        }
    }

    #[test]
    fn the_hello_is_wishes_command_one_without_arguments() {
        let mut p = Probe::new();
        let hello = p.tick(Instant::now()).unwrap();
        assert_eq!(
            hello,
            [
                0xf0, 0x00, 0x20, 0x3c, 0x7d, 0x01, 0x00, 0x5c, 0x00, 0x01, 0xf7
            ]
        );
    }

    #[test]
    fn a_status_zero_answer_is_wishes() {
        let mut p = Probe::new();
        p.tick(Instant::now());
        p.on_reply(&answer(SEQ_BASE, CMD_HELLO, 0));
        assert_eq!(p.firmware(), Firmware::Wishes);
        assert!(p.tick(Instant::now() + WAIT * 3).is_none(), "nothing more");
    }

    #[test]
    fn unknown_command_is_a_box_without_wishes() {
        let mut p = Probe::new();
        p.tick(Instant::now());
        p.on_reply(&answer(SEQ_BASE, CMD_HELLO, 1));
        assert_eq!(p.firmware(), Firmware::Other);
    }

    #[test]
    fn silence_after_two_tries_is_a_box_without_wishes() {
        let t0 = Instant::now();
        let mut p = Probe::new();
        assert!(p.tick(t0).is_some());
        assert!(p.tick(t0 + WAIT / 2).is_none(), "still waiting");
        assert!(p.tick(t0 + WAIT).is_some(), "the retry");
        assert_eq!(p.firmware(), Firmware::Asking);
        assert!(p.tick(t0 + WAIT * 2).is_none());
        assert_eq!(p.firmware(), Firmware::Other);
    }

    #[test]
    fn the_retry_s_answer_counts_and_others_do_not() {
        let t0 = Instant::now();
        let mut p = Probe::new();
        p.tick(t0);
        p.tick(t0 + WAIT);
        p.on_reply(&answer(0x5A00, CMD_HELLO, 0));
        p.on_reply(&answer(SEQ_BASE + 1, 0x57, 0));
        assert_eq!(
            p.firmware(),
            Firmware::Asking,
            "the keeper's, another command"
        );
        p.on_reply(&answer(SEQ_BASE + 1, CMD_HELLO, 0));
        assert_eq!(p.firmware(), Firmware::Wishes);
    }
}
