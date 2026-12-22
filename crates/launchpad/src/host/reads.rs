//! Live control asked for and kept, and the reads the pages need, with
//! their pacing. Nothing waits on a timer for what the Launchpad did or
//! the Digitone pushed: a track or page switch reads at once (then every
//! `STEP_URGENT_MS`, `STEP_URGENT_TRIES` times, until the pages are in, so
//! a Digitone that never answers is not asked many times a second); a
//! step or loop write is read back `STEP_AFTER_WRITE_MS` later; a pushed
//! note on a step the page shows empty reads at once, at most every
//! `STEP_STALE_MS`; `STEP_READ_MS` is only the slow fallback.

use super::Host;
use crate::live::types::{CHG_MIX, CHG_STEPS, PATTERN_READ, STEPS_FALLBACK_MS};
use crate::mixer::READ_MS as MIXER_READ_MS;
use crate::patterns::Req;
use crate::surface::{FOLLOW_MS, Mode};

/// The Digitone's scale, every second, where the pads show it.
pub const SCALE_POLL_MS: u32 = 1000;
/// The step pages right after a track or page switch, until they are in.
pub const STEP_URGENT_MS: u32 = 60;
pub const STEP_URGENT_TRIES: u8 = 6;
/// A pushed note on a step the page shows empty reads again at most this
/// often.
pub const STEP_STALE_MS: u32 = 100;
/// The slow fallback: a step mode's pages this often.
pub const STEP_READ_MS: u32 = 1000;
/// A Record hold's scan of the track's pages (the clear waits for it).
pub const RH_SCAN_MS: u32 = 400;
/// The Session page's requests in one pass.
pub const SESSION_REQS_MAX: usize = 5;

/// When each read last went, and what is due.
#[allow(
    clippy::struct_field_names,
    reason = "each field is the time of one read, named after it"
)]
#[derive(Debug, Clone, Default)]
pub(super) struct Pacing {
    /// A step or loop write is read back then.
    pub(super) kick_at: Option<u32>,
    /// A GRID SET is read back (once) then, for that track.
    pub(super) grid_at: Option<(u32, u8)>,
    read_ms: u32,
    page_ms: u32,
    scale_ms: u32,
    mixer_ms: u32,
    stale_ms: u32,
    /// The step modes' last page seen by the pass.
    seen_pages_ms: u32,
    /// Urgent page reads since a page last came.
    urgent_tries: u8,
    was_urgent: bool,
    /// The mixer counter moved: read MIXER when the surface needs it.
    chg_mix: bool,
    /// The mixer (or the masks) was wanted at the last pass.
    mixer_was: bool,
}

/// `true` once `at` has come.
fn due(now_ms: u32, at: u32) -> bool {
    now_ms.wrapping_sub(at) < u32::MAX / 2
}

impl Pacing {
    /// Ms to the next timed read-back (`u32::MAX`: none).
    pub(super) fn next_wake_ms(&self, now_ms: u32) -> u32 {
        let until = |at: u32| {
            if due(now_ms, at) {
                0
            } else {
                at.wrapping_sub(now_ms)
            }
        };
        let kick = self.kick_at.map_or(u32::MAX, until);
        let grid = self.grid_at.map_or(u32::MAX, |(at, _)| until(at));
        kick.min(grid)
    }
}

impl Host {
    /// Live control's own: asked for and kept, the first requests of a
    /// connection. `true` while live.
    pub(super) fn pump_live(&mut self, now_ms: u32) -> bool {
        let poll = self.live.poll(now_ms);
        self.send(poll);
        let live = self.live.is_live();
        self.sync_live();
        if live && !self.was_live {
            let select = self.live.track(now_ms, self.surface.track());
            self.send(select);
        }
        if live {
            // once a connection: PLAY and GRID SPEED known before the first press
            let play = self.live.probe_play(now_ms);
            self.send(play);
            let grid = self.live.probe_grid(now_ms, self.surface.track());
            self.send(grid);
        }
        self.surface.tick(now_ms);
        self.was_live = live;
        self.surface.set_transport(self.facts.playing);
        live
    }

    /// A step mode: the pages of the current track.
    pub(super) fn pump_pages(&mut self, now_ms: u32, live: bool) {
        let urgent = self.surface.step_urgent();
        let chg = if live { self.live.take_changes() } else { 0 };
        let p = &mut self.pace;
        let pages_ms = self.surface.step_pages_ms();
        if pages_ms != p.seen_pages_ms {
            p.seen_pages_ms = pages_ms; // a page came: the urgent reads worked
            p.urgent_tries = 0;
        }
        p.chg_mix |= chg & CHG_MIX != 0;
        let since_page = now_ms.wrapping_sub(p.page_ms);
        let mut due_now = chg & CHG_STEPS != 0; // an edit on the Digitone: at once
        if live && self.surface.step_stale() && now_ms.wrapping_sub(p.stale_ms) >= STEP_STALE_MS {
            p.stale_ms = now_ms;
            due_now = true;
        }
        if p.kick_at.is_some_and(|at| due(now_ms, at)) {
            p.kick_at = None;
            due_now = true;
        }
        if urgent
            && p.urgent_tries < STEP_URGENT_TRIES
            && (!p.was_urgent || since_page >= STEP_URGENT_MS)
        {
            due_now = true;
        }
        if since_page >= self.live.fallback_ms(STEP_READ_MS, STEPS_FALLBACK_MS) {
            due_now = true;
        }
        if self.surface.record_hold_reads() && since_page >= RH_SCAN_MS {
            due_now = true;
        }
        p.was_urgent = urgent;
        if !(live && due_now) {
            return;
        }
        if urgent {
            p.urgent_tries = p.urgent_tries.saturating_add(1);
        }
        p.page_ms = now_ms;
        let track = self.surface.track();
        for page in self.surface.step_wanted() {
            let msg = self.live.steps_read(now_ms, track, page);
            self.send(msg);
        }
    }

    /// The track's division (read back after a press, once after a track
    /// switch) and the chord gesture's held step.
    pub(super) fn pump_grid(&mut self, now_ms: u32, live: bool) {
        if !live {
            return;
        }
        let msg = match self.pace.grid_at {
            Some((at, track)) if due(now_ms, at) => {
                self.pace.grid_at = None;
                self.live.grid_read(now_ms, track)
            }
            _ => self
                .surface
                .grid_due()
                .and_then(|t| self.live.grid_read(now_ms, t)),
        };
        self.send(msg);
        if let Some((track, step)) = self.surface.step_notes_due() {
            let msg = self.live.step_notes_read(now_ms, track, step);
            self.send(msg);
        }
    }

    /// FOLLOW, and the mixer (its page, or Mute and Solo's masks): on the
    /// Digitone's counters when it has them, else every `MIXER_READ_MS`.
    pub(super) fn pump_reads(&mut self, now_ms: u32) {
        let want = self.surface.mixer_wanted() || self.surface.masks_wanted();
        let p = &mut self.pace;
        if self.surface.following()
            && !self.live.proto11()
            && now_ms.wrapping_sub(p.read_ms) >= FOLLOW_MS
        {
            p.read_ms = now_ms;
            let msg = self.live.track_read(now_ms);
            self.send(msg);
        }
        let p = &mut self.pace;
        if want && !p.mixer_was {
            p.mixer_ms = now_ms.wrapping_sub(MIXER_READ_MS); // just opened: read at once
            p.chg_mix = true;
        }
        p.mixer_was = want;
        let slow = now_ms.wrapping_sub(p.mixer_ms) >= self.live.mixer_fallback_ms(MIXER_READ_MS);
        if want && (p.chg_mix || slow) {
            p.chg_mix = false;
            p.mixer_ms = now_ms;
            let msg = self.live.mixer_read(now_ms);
            self.send(msg);
        }
    }

    /// The Session page shown: its reads (the patterns' module paces
    /// them). The scale, once a second where the pads show it.
    pub(super) fn pump_session(&mut self, now_ms: u32) {
        for _ in 0..SESSION_REQS_MAX {
            let Some(r) = self.surface.session_due() else {
                break;
            };
            let msg = match r {
                Req::Bank(b) => self.live.patterns_read(now_ms, b),
                Req::ChainRead(first) => self.live.chain_read(now_ms, first),
                Req::CueRead => self.live.pattern(now_ms, 0, PATTERN_READ),
            };
            self.send(msg);
        }
        let shows_scale = matches!(self.surface.mode(), Mode::Note | Mode::Step);
        if shows_scale && now_ms.wrapping_sub(self.pace.scale_ms) >= SCALE_POLL_MS {
            self.pace.scale_ms = now_ms;
            let msg = self.live.scale_read(now_ms);
            self.send(msg);
        }
    }
}
