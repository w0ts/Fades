//! Whether a Digitone II runs Wishes, by the rule the Wishes editor itself
//! decides it with (`dn2ui::wedit_io::WeditDriver::start`), so Fades and the
//! editor in its popup always agree on stock vs Wishes:
//!
//! - LIVE STATUS (Wishes' live control) is asked once; no answer within
//!   `wishmidi::link::LIVE_TIMEOUT` is stock;
//! - an answer with status 2 ("bad arguments") is not enough: stock under
//!   Multitone answers every command so, and so does a Wishes build older
//!   than live control. HELLO decides then (asked up to
//!   `wishmidi::link::TRIES` times): status 0 is Wishes, any other answer or
//!   none is stock;
//! - any other answer to LIVE STATUS is Wishes.
//!
//! The requests are Wishes' own (`wishmidi`); this is only the non-blocking
//! side of the same questions, for the deck's session, which owns the port
//! and the clock. Nothing but these two reads is ever sent from here.

use std::time::{Duration, Instant};

use fades_dn2::wishes::buildinfo::BuildInfo;
use wishmidi::frame::Reply;
use wishmidi::link::{LIVE_TIMEOUT, REPLY_TIMEOUT, TRIES};
use wishmidi::live::{CMD_LIVE, LiveRequest, ST_ARGS, ST_OK};
use wishmidi::request::{CMD_HELLO, Request};

use crate::snapshots::Facts;

/// The detection's own sequence numbers (the keeper uses Wishes' 0x7B00,
/// the cue lease 0x5B00): only answers to these are read. Bit 15 stays
/// clear (Wishes' "pause engine" bit).
const SEQ_BASE: u16 = 0x5C00;

/// What the box runs, as far as Fades knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firmware {
    /// Asked; no answer yet.
    Asking,
    Wishes,
    /// Stock firmware: no Wishes requests for it.
    Stock,
}

/// The question out now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Live,
    /// HELLO, the `n`th try.
    Hello(u32),
}

impl Stage {
    fn wait(self) -> Duration {
        match self {
            Self::Live => LIVE_TIMEOUT,
            Self::Hello(_) => REPLY_TIMEOUT,
        }
    }
}

/// The questions and their answers, without I/O: `tick` gives what to
/// send, `on_reply` takes every answer of the box.
#[derive(Debug, Clone)]
pub struct Detect {
    firmware: Firmware,
    stage: Stage,
    /// The question out: its sequence number and when it went.
    out: Option<(u16, Instant)>,
    seq: u16,
}

impl Default for Detect {
    fn default() -> Self {
        Self::new()
    }
}

impl Detect {
    pub fn new() -> Self {
        Self {
            firmware: Firmware::Asking,
            stage: Stage::Live,
            out: None,
            seq: SEQ_BASE,
        }
    }

    pub fn firmware(&self) -> Firmware {
        self.firmware
    }

    fn next_seq(&mut self) -> u16 {
        self.seq = SEQ_BASE | (self.seq.wrapping_add(1) & 0x00FF);
        self.seq
    }

    /// The request to send now: the first question, HELLO after a LIVE
    /// STATUS answered 2, or HELLO again after one went unanswered. A
    /// question that waited long enough counts as unanswered.
    pub fn tick(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.firmware != Firmware::Asking {
            return None;
        }
        if let Some((_, at)) = self.out {
            if now.saturating_duration_since(at) < self.stage.wait() {
                return None;
            }
            self.out = None;
            self.stage = match self.stage {
                Stage::Hello(n) if n < TRIES => Stage::Hello(n + 1),
                Stage::Live | Stage::Hello(_) => {
                    self.firmware = Firmware::Stock;
                    return None;
                }
            };
        }
        let seq = self.next_seq();
        let bytes = match self.stage {
            Stage::Live => LiveRequest::status(seq).ok()?.bytes().to_vec(),
            Stage::Hello(_) => Request::hello(seq).bytes().to_vec(),
        };
        self.out = Some((seq, now));
        Some(bytes)
    }

    /// One of the box's answers; those to other questions are left alone.
    pub fn on_reply(&mut self, reply: &Reply) {
        let Some((seq, _)) = self.out else {
            return;
        };
        if self.firmware != Firmware::Asking || reply.seq != seq {
            return;
        }
        match (self.stage, reply.cmd) {
            (Stage::Live, CMD_LIVE) if reply.status == ST_ARGS => {
                self.out = None;
                self.stage = Stage::Hello(1);
            }
            (Stage::Live, CMD_LIVE) => self.firmware = Firmware::Wishes,
            (Stage::Hello(_), CMD_HELLO) => {
                self.firmware = if reply.status == ST_OK && reply.data.len() >= 2 {
                    Firmware::Wishes
                } else {
                    Firmware::Stock
                };
            }
            _ => {}
        }
    }
}

/// What the box runs, for its snapshots, once known (`None` while it is
/// asked): stock at once, Wishes once its BUILDINFO answered or did not in
/// time (`build_done`).
pub fn facts(firmware: Firmware, build_done: bool, build: Option<&BuildInfo>) -> Option<Facts> {
    match firmware {
        Firmware::Asking => None,
        Firmware::Stock => Some(Facts::default()),
        Firmware::Wishes => build_done.then(|| Facts {
            wishes: true,
            build: build.cloned(),
        }),
    }
}

/// Runs a detection against a box that answers each question (sequence
/// number, command) with `answer`, on a clock of its own: what it found,
/// and the commands it asked, in order. For the tests.
#[cfg(test)]
pub fn settle(answer: impl Fn(u16, u8) -> Option<Reply>) -> (Firmware, Vec<u8>) {
    let mut d = Detect::new();
    let mut now = Instant::now();
    let mut asked = Vec::new();
    for _ in 0..200 {
        if let Some(bytes) = d.tick(now) {
            let body = wishmidi::frame::unpack7(&bytes[6..bytes.len() - 1]);
            let (seq, cmd) = (u16::from_be_bytes([body[0], body[1]]), body[2]);
            asked.push(cmd);
            if let Some(reply) = answer(seq, cmd) {
                d.on_reply(&reply);
            }
        }
        if d.firmware() != Firmware::Asking {
            break;
        }
        now += Duration::from_millis(50);
    }
    (d.firmware(), asked)
}

#[cfg(test)]
#[path = "firmware_tests.rs"]
mod tests;
