//! Who starts and stops: the rule between the Digitone's own transport
//! and the host's.
//!
//! - No tempo peers on the network, and the Digitone has TRANSPORT: the
//!   Digitone leads. The start / stop button sends TRANSPORT (PLAY when it
//!   is stopped or paused, STOP when it plays); the host's own transport
//!   is not touched. The light follows the Digitone's transport; a press
//!   shows at once and an older status does not put it back for
//!   `HOLD_MS`.
//! - Peers there: the network leads. The button is the host's transport,
//!   and the Digitone's own PLAY / STOP keys, seen as a change of its
//!   transport, start / stop the host's too. Against a loop: a change
//!   only counts when it differs from what the host does, and not within
//!   `GUARD_MS` of a change the host made itself (its start reaches the
//!   Digitone, whose transport then changes: that must not come back).
//! - A Digitone without TRANSPORT, or before its first answer: the button
//!   is the host's transport.

use crate::live::types::{TR_PAUSED, TR_PLAY, TR_PLAYING, TR_STOP, TR_STOPPED};

/// After a change the host made, the Digitone's transport following it is
/// not sent back.
pub const GUARD_MS: u32 = 1000;
/// After a TRANSPORT press, an older status does not undo the light.
pub const HOLD_MS: u32 = 500;
/// The host's clock sent its MIDI Stop this long ago: TRANSPORT STOP
/// follows (the MIDI Stop is out first).
pub const STOP_FOLLOW_MS: u32 = 30;

/// Whether the Digitone takes TRANSPORT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Command {
    /// It has not been refused ...
    ok: bool,
    /// ... and has answered: until then the button is the host's.
    answered: bool,
}

/// Who starts and stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transport {
    /// Tempo peers on the network: the network leads.
    peers: bool,
    cmd: Command,
    /// The Digitone's transport as last read (`TR_STOPPED` ..).
    state: Option<u8>,
    /// The host's own transport plays.
    host: bool,
    guard: Option<u32>,
    hold: Option<u32>,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport {
    pub fn new() -> Self {
        Self {
            peers: false,
            cmd: Command {
                ok: true,
                answered: false,
            },
            state: None,
            host: false,
            guard: None,
            hold: None,
        }
    }

    pub fn set_peers(&mut self, peers: bool) {
        self.peers = peers;
    }

    /// Whether the Digitone takes TRANSPORT (it refused it: `false`; the
    /// probe runs each time live control comes up). A refusal forgets its
    /// answer.
    pub fn set_command(&mut self, ok: bool) {
        self.cmd.ok = ok;
        if !ok {
            self.cmd.answered = false;
        }
    }

    /// The Digitone leads: no peers, TRANSPORT answered and not refused,
    /// live control up.
    pub fn dn2_leads(&self, live: bool) -> bool {
        live && !self.peers && self.cmd.ok && self.cmd.answered
    }

    /// The start / stop button pressed: the TRANSPORT op to send
    /// (`TR_PLAY` / `TR_STOP`), shown at once; `None`: the host's own
    /// transport.
    pub fn press(&mut self, live: bool, now_ms: u32) -> Option<u8> {
        if !self.dn2_leads(live) {
            return None;
        }
        let playing = self.state == Some(TR_PLAYING);
        self.state = Some(if playing { TR_STOPPED } else { TR_PLAYING });
        self.hold = Some(now_ms);
        Some(if playing { TR_STOP } else { TR_PLAY })
    }

    /// The Digitone's transport: a status, or TRANSPORT's own `answer`
    /// (always taken). What the host's transport must do: `Some(true)`
    /// start, `Some(false)` stop, only while the network leads and the
    /// change is the Digitone's own.
    pub fn on_dn2(&mut self, state: u8, answer: bool, now_ms: u32) -> Option<bool> {
        if state > TR_PAUSED {
            return None;
        }
        if !answer
            && self
                .hold
                .is_some_and(|at| now_ms.wrapping_sub(at) < HOLD_MS)
        {
            return None; // a status older than the press
        }
        let was = self.state;
        let playing = state == TR_PLAYING;
        self.hold = None;
        self.state = Some(state);
        if answer {
            self.cmd.answered = true;
        }
        let was_playing = was == Some(TR_PLAYING);
        if !self.peers || was.is_none() || was_playing == playing || playing == self.host {
            return None; // the Digitone leads, nothing changed, or it follows the host
        }
        if self
            .guard
            .is_some_and(|at| now_ms.wrapping_sub(at) < GUARD_MS)
        {
            return None; // the host's own change coming back
        }
        self.guard = Some(now_ms);
        Some(playing)
    }

    /// Live control went away: TRANSPORT must answer again before the
    /// Digitone leads (it may be another Digitone, or another build).
    pub fn lost(&mut self) {
        self.cmd.answered = false;
        self.state = None;
        self.hold = None;
    }

    /// The host's own transport plays or not (call often; a change starts
    /// the guard).
    pub fn set_host(&mut self, playing: bool, now_ms: u32) {
        if playing != self.host {
            self.host = playing;
            self.guard = Some(now_ms);
        }
    }

    /// The host's clock just sent a MIDI Stop, which leaves the Digitone
    /// paused: `true` when TRANSPORT STOP is to follow (`STOP_FOLLOW_MS`
    /// later) so it ends stopped: the network leads, the Digitone has
    /// TRANSPORT, live control up.
    pub fn stop_follows(&self, live: bool) -> bool {
        live && self.peers && self.cmd.ok && self.cmd.answered
    }

    /// The start / stop light: `true` full (playing). The Digitone's
    /// transport while it leads and is known, else the host's.
    pub fn lit(&self, live: bool) -> bool {
        match self.state {
            Some(s) if self.dn2_leads(live) => s == TR_PLAYING,
            _ => self.host,
        }
    }
}

#[cfg(test)]
mod tests;
