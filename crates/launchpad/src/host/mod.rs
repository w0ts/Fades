//! The whole link between one Launchpad and one Digitone II, for a host
//! that sends whole MIDI messages: live control asked for and kept, the
//! Launchpad's presses turned into live-control requests, the Digitone's
//! answers and note push into the surface, the reads each page needs with
//! their pacing, the messages to the Digitone's screen, and the
//! Launchpad's own link (`PadLink`). Pure: the host passes the time and
//! every message in, and sends what `pump` and `end` return.
//!
//! The transport: the Launchpad's start / stop does what the host's own
//! play button for the Digitone does (`Session`); nothing else starts or
//! stops it. The Digitone's own keys starting or stopping are not followed
//! here: the host's clock and tempo rules decide.
//!
//! Inputs queue their requests; call `pump` right after an input, and
//! again `next_wake_ms` later when nothing comes in.

mod acts;
mod answers;
mod pad;
mod reads;

#[cfg(test)]
mod tests;

pub use pad::{
    ACK_TRIES, ACK_WAIT_MS, ATTACH_WAIT_MS, LIGHTS_AGAIN_MS, LIGHTS_PER_PUMP, PadLink, PadPort,
    REFRESH_MS, SETTLE_MS,
};

use crate::act::Act;
use crate::live::Live;
use crate::lpx::Model;
use crate::prefs::Prefs;
use crate::surface::{Mode, Surface};

use reads::Pacing;

/// The host's wake at least this often while a step mode's playhead moves
/// (a sixteenth is 125 ms at 120 BPM).
pub const STEP_WAKE_MS: u32 = 30;
/// ... and otherwise (live control's keep-alive, the lights that fade).
pub const LIVE_WAKE_MS: u32 = 100;

/// What the host knows that the link needs on every pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facts {
    /// The host's Digitone deck plays.
    pub playing: bool,
    /// The master clock's position in sixteenths, when known.
    pub tick16: Option<u32>,
    /// Tempo peers on the network.
    pub peers: bool,
}

/// What the host's Digitone deck is asked to do, as its play button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Toggle,
    Start,
    Stop,
}

/// What to send now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Out {
    /// Whole `SysEx` messages to the Digitone.
    pub dn2: Vec<Vec<u8>>,
    /// Whole messages to the Launchpad, each to its port.
    pub pad: Vec<(PadPort, Vec<u8>)>,
    pub session: Option<Session>,
}

/// One Launchpad driving one Digitone II.
#[derive(Debug, Clone)]
pub struct Host {
    live: Live,
    surface: Surface,
    pad: PadLink,
    facts: Facts,
    pace: Pacing,
    /// Live control was on at the last pass (a change to on selects the
    /// current track).
    was_live: bool,
    /// `end` was called: nothing more goes out.
    ended: bool,
    /// Requests made since the last pass.
    dn2: Vec<Vec<u8>>,
    session: Option<Session>,
}

impl Host {
    /// A Launchpad of `model` that just appeared, with its remembered
    /// settings, and a Digitone not yet live.
    #[must_use]
    pub fn new(model: &'static Model, prefs: Prefs) -> Self {
        let mut surface = Surface::new();
        surface.apply_prefs(&prefs);
        surface.set_pads_velocity(model.velocity);
        Self {
            live: Live::new(),
            surface,
            pad: PadLink::new(model),
            facts: Facts::default(),
            pace: Pacing::default(),
            was_live: false,
            ended: false,
            dn2: Vec::new(),
            session: None,
        }
    }

    /// The settings to remember (the host saves them when they change).
    #[must_use]
    pub fn prefs(&self) -> Prefs {
        self.surface.prefs()
    }

    #[must_use]
    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    #[must_use]
    pub fn live(&self) -> &Live {
        &self.live
    }

    #[must_use]
    pub fn pad(&self) -> &PadLink {
        &self.pad
    }

    /// The host's deck, clock and peers, taken at the next pass.
    pub fn facts(&mut self, f: Facts) {
        self.facts = f;
    }

    /// A whole message from the Launchpad: its answer to the mode
    /// messages, or a pad or a button.
    pub fn from_pad(&mut self, msg: &[u8], now_ms: u32) {
        if self.ended || self.pad.on_message(msg, now_ms) {
            return;
        }
        let Some(ev) = self.pad.model().decode(msg) else {
            return;
        };
        self.surface.tick(now_ms);
        let mut acts = Vec::new();
        self.surface.on_lpx(ev, &mut acts);
        self.run(&acts, now_ms);
        self.deliver_message(now_ms);
    }

    /// A whole message from the Digitone: a `SysEx` (an answer, the note
    /// push) or a single real-time byte (`F8`, `FA`, `FB`, `FC`).
    pub fn from_dn2(&mut self, msg: &[u8], now_ms: u32) {
        if self.ended {
            return;
        }
        match msg {
            [b] if *b >= 0xF8 => {
                self.surface.tick(now_ms);
                self.surface.on_dn2_rt(*b);
            }
            [0xF0, ..] => self.dn2_sysex(msg, now_ms),
            _ => {}
        }
    }

    /// A pass: live control, the reads, the slow acts, the messages and
    /// the lights.
    pub fn pump(&mut self, now_ms: u32) -> Out {
        if self.ended {
            return Out::default();
        }
        let live = self.pump_live(now_ms);
        self.surface
            .set_beat(self.facts.tick16.is_some(), self.facts.tick16.unwrap_or(0));
        self.pump_pages(now_ms, live);
        self.pump_grid(now_ms, live);
        self.pump_reads(now_ms);
        if live {
            self.pump_session(now_ms);
        }
        self.surface.tick(now_ms);
        self.deliver_message(now_ms);
        let mut slides = Vec::new();
        self.surface.pump_acts(&mut slides);
        self.run(&slides, now_ms);
        let want = self.surface.frame();
        let pad = self.pad.pump(now_ms, &want);
        Out {
            dn2: std::mem::take(&mut self.dn2),
            pad,
            session: self.session.take(),
        }
    }

    /// Ms the host may sleep before the next pass when nothing comes in.
    #[must_use]
    pub fn next_wake_ms(&self, now_ms: u32) -> u32 {
        if self.ended {
            return u32::MAX;
        }
        if !self.dn2.is_empty() || self.session.is_some() {
            return 0;
        }
        let stepping = self.surface.mode() == Mode::Step && self.facts.playing;
        let mut cap = if stepping { STEP_WAKE_MS } else { LIVE_WAKE_MS };
        let fade = self.surface.next_light_ms(now_ms);
        if fade > 0 {
            cap = cap.min(fade);
        }
        cap.min(self.pad.next_wake_ms(now_ms))
            .min(self.pace.next_wake_ms(now_ms))
    }

    /// Leaving: every note the pads hold ends, live control is let go
    /// (the other hosts' bits kept), the Launchpad goes dark and back to
    /// its own mode. Nothing goes out after it.
    pub fn end(&mut self, now_ms: u32) -> Out {
        if self.ended {
            return Out::default();
        }
        self.surface.tick(now_ms);
        let mut off = Vec::new();
        self.surface.release_acts(&mut off);
        self.run(&off, now_ms);
        self.dn2.extend(self.live.end());
        self.ended = true;
        Out {
            dn2: std::mem::take(&mut self.dn2),
            pad: self.pad.leave(),
            session: None,
        }
    }

    /// The acts, carried out in order.
    fn run(&mut self, acts: &[Act], now_ms: u32) {
        for a in acts {
            self.act(*a, now_ms);
        }
    }

    /// A request, when one was made.
    fn send(&mut self, msg: Option<Vec<u8>>) {
        self.dn2.extend(msg);
    }

    /// The surface's message, on the Digitone's screen (its own time).
    fn deliver_message(&mut self, now_ms: u32) {
        if let Some(m) = self.surface.take_message() {
            let msg = self.live.message(now_ms, &m, 0);
            self.send(msg);
        }
    }
}
