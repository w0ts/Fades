//! The Launchpad's side of the link: bringing it into Programmer mode,
//! keeping it there, and its lights. Pure: the host passes the time and
//! the Launchpad's messages in and sends what comes back.
//!
//! - A Launchpad that just appeared gets `ATTACH_WAIT_MS` before the first
//!   message (one whose firmware is not up yet may drop it).
//! - The start messages go again every `ACK_WAIT_MS` until it answers that
//!   it is in the mode; after `ACK_TRIES` with no answer, or at once for a
//!   model that answers nothing, it goes on anyway.
//! - Then the setup messages, `SETTLE_MS` of quiet, and the lights: only
//!   what changed, at most `LIGHTS_PER_PUMP` messages a pass.
//! - Every `REFRESH_MS` every light again (one may have been lost) and the
//!   mode query: an answer that it is out of the mode brings it back in.
//! - Leaving: every light off; a Launchpad whose Programmer mode is command
//!   `0Eh` (the X, the Mini MK3) is put back in its own mode.

use crate::lpx::frame::Frame;
use crate::lpx::{Model, Shown};

/// After the Launchpad appears, before its first message.
pub const ATTACH_WAIT_MS: u32 = 500;
/// The start messages go again this often until it answers.
pub const ACK_WAIT_MS: u32 = 400;
/// Start messages sent without an answer before the lights go anyway.
pub const ACK_TRIES: u8 = 4;
/// After the setup messages, before the first light.
pub const SETTLE_MS: u32 = 400;
/// Every light again, and the mode query, this often.
pub const REFRESH_MS: u32 = 2000;
/// Light messages in one pass.
pub const LIGHTS_PER_PUMP: usize = 16;
/// The next pass while lights wait for the next pass's budget.
pub const LIGHTS_AGAIN_MS: u32 = 10;
/// The command byte of Programmer mode on the models that leave it with
/// a 0 (the X, the Mini MK3).
const PROGRAMMER: u8 = 0x0E;

/// Where a message to the Launchpad goes: the model's `cable` (lights) or
/// its `sysex_cable`; the host maps each to the device's port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadPort {
    Lights,
    Sysex,
}

/// Where the link stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Just appeared: the wait starts at the next pass.
    New,
    /// Start messages sent `tries` times; the next one at `next_ms`.
    Asking { tries: u8, next_ms: u32 },
    /// In the mode: the setup messages go at the next pass.
    Setup,
    /// Lights from `settle_ms`; every light again at `refresh_ms`.
    Lit { settle_ms: u32, refresh_ms: u32 },
}

/// The Launchpad's link.
#[derive(Debug, Clone)]
pub struct PadLink {
    model: &'static Model,
    stage: Stage,
    shown: Shown,
    /// A start message has gone out (leaving has something to undo).
    started: bool,
    /// The last pass used its whole light budget: more may wait.
    more: bool,
}

/// `true` once `at` has come.
fn due(now_ms: u32, at: u32) -> bool {
    now_ms.wrapping_sub(at) < u32::MAX / 2
}

/// Ms from `now_ms` to `at` (0: due).
fn left(now_ms: u32, at: u32) -> u32 {
    if due(now_ms, at) {
        0
    } else {
        at.wrapping_sub(now_ms)
    }
}

fn to(port: PadPort, msgs: Vec<Vec<u8>>) -> Vec<(PadPort, Vec<u8>)> {
    msgs.into_iter().map(|m| (port, m)).collect()
}

impl PadLink {
    /// A Launchpad that just appeared.
    #[must_use]
    pub fn new(model: &'static Model) -> Self {
        Self {
            model,
            stage: Stage::New,
            shown: Shown::default(),
            started: false,
            more: false,
        }
    }

    #[must_use]
    pub fn model(&self) -> &'static Model {
        self.model
    }

    /// The lights go out (the setup is done and settled).
    #[must_use]
    pub fn lit(&self, now_ms: u32) -> bool {
        matches!(self.stage, Stage::Lit { settle_ms, .. } if due(now_ms, settle_ms))
    }

    /// A message from the Launchpad: `true` when it was its answer to the
    /// start or query messages (taken here), `false` for anything else.
    pub fn on_message(&mut self, msg: &[u8], now_ms: u32) -> bool {
        let Some(in_mode) = self.model.ack(msg) else {
            return false;
        };
        match self.stage {
            Stage::New | Stage::Asking { .. } => {
                if in_mode {
                    self.stage = Stage::Setup;
                }
            }
            Stage::Setup | Stage::Lit { .. } => {
                if !in_mode {
                    // out of the mode (it takes no lights there): in again
                    self.stage = Stage::Asking {
                        tries: 0,
                        next_ms: now_ms,
                    };
                }
            }
        }
        true
    }

    /// A pass: the messages to send now, `want` the lights wanted.
    pub fn pump(&mut self, now_ms: u32, want: &Frame) -> Vec<(PadPort, Vec<u8>)> {
        match self.stage {
            Stage::New => {
                self.stage = Stage::Asking {
                    tries: 0,
                    next_ms: now_ms.wrapping_add(ATTACH_WAIT_MS),
                };
                Vec::new()
            }
            Stage::Asking { tries, next_ms } => self.ask(now_ms, tries, next_ms),
            Stage::Setup => {
                self.shown.forget(); // it just entered the mode: it shows nothing known
                let settle_ms = now_ms.wrapping_add(SETTLE_MS);
                self.stage = Stage::Lit {
                    settle_ms,
                    refresh_ms: settle_ms.wrapping_add(REFRESH_MS),
                };
                to(PadPort::Sysex, self.model.setup_messages())
            }
            Stage::Lit {
                settle_ms,
                refresh_ms,
            } => self.lights(now_ms, settle_ms, refresh_ms, want),
        }
    }

    fn ask(&mut self, now_ms: u32, tries: u8, next_ms: u32) -> Vec<(PadPort, Vec<u8>)> {
        if !due(now_ms, next_ms) {
            return Vec::new();
        }
        let tries = tries.saturating_add(1);
        self.started = true;
        self.stage = if self.model.ack.is_none() || tries >= ACK_TRIES {
            Stage::Setup // it answers nothing, or never answered: on anyway
        } else {
            Stage::Asking {
                tries,
                next_ms: now_ms.wrapping_add(ACK_WAIT_MS),
            }
        };
        to(PadPort::Sysex, self.model.start_messages())
    }

    fn lights(
        &mut self,
        now_ms: u32,
        settle_ms: u32,
        refresh_ms: u32,
        want: &Frame,
    ) -> Vec<(PadPort, Vec<u8>)> {
        if !due(now_ms, settle_ms) {
            return Vec::new();
        }
        if due(now_ms, refresh_ms) {
            self.shown.forget();
            self.stage = Stage::Lit {
                settle_ms,
                refresh_ms: now_ms.wrapping_add(REFRESH_MS),
            };
            let query = self.model.query_messages();
            if !query.is_empty() {
                self.more = true; // the lights follow at the next pass
                return to(PadPort::Sysex, query);
            }
        }
        let lights = self.model.diff(&mut self.shown, want, LIGHTS_PER_PUMP);
        self.more = lights.len() + crate::lpx::diff::LIGHT_MAX > LIGHTS_PER_PUMP;
        to(PadPort::Lights, lights)
    }

    /// Ms until the next pass has something to do (0: now).
    #[must_use]
    pub fn next_wake_ms(&self, now_ms: u32) -> u32 {
        match self.stage {
            Stage::New | Stage::Setup => 0,
            Stage::Asking { next_ms, .. } => left(now_ms, next_ms),
            Stage::Lit {
                settle_ms,
                refresh_ms,
            } => {
                let settle = left(now_ms, settle_ms);
                if settle > 0 {
                    return settle;
                }
                let refresh = left(now_ms, refresh_ms);
                if self.more {
                    refresh.min(LIGHTS_AGAIN_MS)
                } else {
                    refresh
                }
            }
        }
    }

    /// Leaving: every light off and the Launchpad back in its own mode
    /// (nothing when nothing was sent to it). The link starts afresh.
    pub fn leave(&mut self) -> Vec<(PadPort, Vec<u8>)> {
        if !self.started {
            self.stage = Stage::New;
            return Vec::new();
        }
        self.shown.forget();
        let mut out = to(
            PadPort::Lights,
            self.model
                .diff(&mut self.shown, &Frame::default(), usize::MAX),
        );
        if self.model.ack.is_some_and(|a| a.byte == PROGRAMMER) {
            out.push((PadPort::Sysex, self.model.sysex(&[PROGRAMMER, 0x00])));
        }
        self.stage = Stage::New;
        self.started = false;
        self.shown.forget();
        out
    }
}
