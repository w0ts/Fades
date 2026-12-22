//! The live-control client: its state, LIVE ON and the keep-alive. Pure:
//! the time is passed in, every request comes back as the bytes to send.
//!
//! The LIVE ON bits are one set per Digitone, shared by every host on its
//! port. This client's own bit is the note push (`NOTES`); its LIVE ON
//! always carries the other bits the last LIVE STATUS showed, so it never
//! takes another host's away. Before it knows them it asks LIVE STATUS
//! first.

use fades_dn2::wishes::frame::encode;

use super::seq;
use super::types::{
    ASK_MS, CMD_LIVE, Chain, Grid, IDLE_ASK_MS, KEEPALIVE_MS, Mixer, Page, Pattern, Patterns,
    REASK_MS, STATUS_FAST_MS, Scale, State, Status, StepNotes,
};

/// LIVE's subs.
pub(super) const SUB_STATUS: u8 = 0;
pub(super) const SUB_ON: u8 = 1;
pub(super) const SUB_OFF: u8 = 2;
pub(super) const SUB_ERASE: u8 = 3;
/// This client's LIVE ON bit: the note push.
pub const NOTES: u8 = 0x01;
/// A LIVE STATUS this old (or none) is asked again before a LIVE ON, so
/// the other hosts' bits it carries are current.
pub const STATUS_FRESH_MS: u32 = KEEPALIVE_MS;

/// What the client knows of the commands that came with the step tools
/// (chord ops 3 / 4 of STEP, STEP NOTES, STEP MUTE, GRID SPEED).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lpcmd {
    /// None of them answered yet.
    #[default]
    Unknown,
    /// One of them answered 0: this Digitone has them all.
    Yes,
    /// A refusal while unknown: a build without them.
    No,
}

/// What the client knows of the multi-track cue (CUE SET with several
/// bits): no protocol number announces it, so the answers tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CueMulti {
    /// No cue of several tracks sent or reported yet.
    #[default]
    Unknown,
    /// Several bits taken (or reported): several tracks may be cued.
    Yes,
    /// Several bits refused while unknown: a build that cues one track at
    /// a time.
    No,
}

/// What a message from the Digitone was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// Not a frame of this client (another channel, another host's reply,
    /// a damaged message).
    Ignored,
    /// A reply: the state may have changed, `take_*` may have news.
    Reply,
    /// The notes the sequencer played.
    Push(Vec<super::types::Note>),
}

/// The Digitone II's live control, from the Launchpad's side.
#[derive(Debug, Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is one command that the Digitone may refuse for good"
)]
pub struct Live {
    pub(super) state: State,
    /// The last request's number (0: none yet).
    pub(super) seq: u16,
    /// Requests sent since the start.
    pub(super) requests: u32,
    /// No request goes until `restart` (`end` was called).
    pub(super) ended: bool,

    // ---- LIVE ON, the lease, the re-asks ----
    /// A live request has been sent, at `sent_ms`.
    pub(super) asked: bool,
    pub(super) sent_ms: u32,
    /// The last LIVE STATUS asked by the keep-alive.
    pub(super) status_ms: u32,
    /// A LIVE ON has been sent (at `on_ms`, number `on_seq`).
    pub(super) on_sent: bool,
    pub(super) on_ms: u32,
    pub(super) on_seq: u16,
    /// "Not live" answers since live control last stayed up (the back-off).
    pub(super) relive: u8,
    /// The STATUS sent to learn the other hosts' bits before a LIVE ON.
    pub(super) ask_seq: Option<u16>,
    /// LIVE ON goes at the next poll (a status came that needs it).
    pub(super) on_due: bool,
    /// A LIVE STATUS came since the last poll; `status_at`: the poll that
    /// saw it.
    pub(super) status_seen: bool,
    pub(super) status_at: Option<u32>,
    /// The other hosts' LIVE ON bits, as the last LIVE STATUS showed them.
    pub(super) others: u8,

    // ---- the last LIVE STATUS ----
    pub(super) st: Status,
    pub(super) live7_fresh: bool,
    pub(super) p11_base: bool,
    pub(super) p11_chg: u32,
    pub(super) p11_edit: u8,
    pub(super) p11_mix: u8,
    pub(super) p11_loop: u8,
    pub(super) p11_pat: u8,
    pub(super) p12_base: bool,
    pub(super) p12_fad: u8,

    // ---- the active track ----
    pub(super) read_ok: bool,
    pub(super) read_seq: u16,
    pub(super) select_seq: u16,
    pub(super) has_read: bool,
    pub(super) has_select: bool,
    pub(super) active: Option<u8>,

    // ---- what the Digitone refused for good (until `restart`) ----
    pub(super) play_ok: bool,
    pub(super) play_probed: bool,
    pub(super) msg_ok: bool,
    pub(super) scale_ok: bool,
    pub(super) scale_set_ok: bool,
    pub(super) mix_set_ok: bool,
    pub(super) record_ok: bool,
    pub(super) loop_ok: bool,
    pub(super) length_ok: bool,
    pub(super) patterns_ok: bool,
    pub(super) pattern_ok: bool,
    pub(super) transport_ok: bool,
    pub(super) transport_probed: bool,
    pub(super) chain_ok: bool,
    pub(super) chord_ok: bool,
    pub(super) notes_ok: bool,
    pub(super) mute_ok: bool,
    pub(super) grid_ok: bool,
    pub(super) grid_probed: bool,
    pub(super) lpcmd: Lpcmd,
    pub(super) chord_seq: u16,
    pub(super) mute_seq: u16,
    pub(super) grid_read_seq: u16,
    pub(super) grid_has_read: bool,

    // ---- counts of single refusals ----
    pub(super) step_busy: u32,
    pub(super) step_refused: u32,
    pub(super) chord_full: u32,
    pub(super) mute_refused: u32,
    pub(super) grid_busy: u32,
    pub(super) grid_refused: u32,
    pub(super) loop_busy: u32,
    pub(super) length_busy: u32,
    pub(super) chain_busy: u32,
    pub(super) record_busy: u32,
    pub(super) scale_set_refused: u32,
    pub(super) mix_set_refused: u32,
    pub(super) cue_set_refused: u32,
    pub(super) cue_multi: CueMulti,
    /// The last CUE SET of several bits (0: none in flight).
    pub(super) cue_multi_seq: u16,

    // ---- the last answers, until taken ----
    /// The last SCALE (or SCALE SET) answer; kept, a SCALE SET answer only
    /// changes part of it.
    pub(super) sc: Scale,
    pub(super) scale_fresh: bool,
    pub(super) mixer: Option<Mixer>,
    pub(super) page: Option<Page>,
    pub(super) grid: Option<Grid>,
    pub(super) step_notes: Option<StepNotes>,
    pub(super) patterns: Option<Patterns>,
    pub(super) pattern: Option<Pattern>,
    pub(super) chain: Option<Chain>,
    pub(super) transport: Option<u8>,
    pub(super) loop_echo: Option<(u8, u8)>,
    pub(super) length_echo: Option<(u8, u8)>,
}

impl Default for Live {
    fn default() -> Self {
        Self::new()
    }
}

impl Live {
    /// Nothing asked yet; every command assumed there until refused.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: State::Down,
            seq: 0,
            requests: 0,
            ended: false,
            asked: false,
            sent_ms: 0,
            status_ms: 0,
            on_sent: false,
            on_ms: 0,
            on_seq: 0,
            relive: 0,
            ask_seq: None,
            on_due: false,
            status_seen: false,
            status_at: None,
            others: 0,
            st: Status::default(),
            live7_fresh: false,
            p11_base: false,
            p11_chg: 0,
            p11_edit: 0,
            p11_mix: 0,
            p11_loop: 0,
            p11_pat: 0,
            p12_base: false,
            p12_fad: 0,
            read_ok: true,
            read_seq: 0,
            select_seq: 0,
            has_read: false,
            has_select: false,
            active: None,
            play_ok: true,
            play_probed: false,
            msg_ok: true,
            scale_ok: true,
            scale_set_ok: true,
            mix_set_ok: true,
            record_ok: true,
            loop_ok: true,
            length_ok: true,
            patterns_ok: true,
            pattern_ok: true,
            transport_ok: true,
            transport_probed: false,
            chain_ok: true,
            chord_ok: true,
            notes_ok: true,
            mute_ok: true,
            grid_ok: true,
            grid_probed: false,
            lpcmd: Lpcmd::Unknown,
            chord_seq: 0,
            mute_seq: 0,
            grid_read_seq: 0,
            grid_has_read: false,
            step_busy: 0,
            step_refused: 0,
            chord_full: 0,
            mute_refused: 0,
            grid_busy: 0,
            grid_refused: 0,
            loop_busy: 0,
            length_busy: 0,
            chain_busy: 0,
            record_busy: 0,
            scale_set_refused: 0,
            mix_set_refused: 0,
            cue_set_refused: 0,
            cue_multi: CueMulti::Unknown,
            cue_multi_seq: 0,
            sc: Scale::default(),
            scale_fresh: false,
            mixer: None,
            page: None,
            grid: None,
            step_notes: None,
            patterns: None,
            pattern: None,
            chain: None,
            transport: None,
            loop_echo: None,
            length_echo: None,
        }
    }

    /// Live control afresh (a Launchpad or the Digitone came again): every
    /// refusal is forgotten, LIVE STATUS is asked first again.
    pub fn restart(&mut self) {
        *self = Self::new();
    }

    #[must_use]
    pub fn state(&self) -> State {
        self.state
    }

    #[must_use]
    pub fn is_live(&self) -> bool {
        self.state == State::Live
    }

    /// Live, and PLAY has not been refused.
    #[must_use]
    pub fn can_play(&self) -> bool {
        self.is_live() && self.play_ok
    }

    /// Requests sent since the start (the request-rate checks).
    #[must_use]
    pub fn requests(&self) -> u32 {
        self.requests
    }

    /// The Digitone's last LIVE STATUS.
    #[must_use]
    pub fn status(&self) -> &Status {
        &self.st
    }

    /// The request to send now: LIVE STATUS or LIVE ON while not live (LIVE
    /// ON every `ASK_MS`, every `IDLE_ASK_MS` after a 7 or a 2, sooner with
    /// the back-off after a lapse), a LIVE STATUS every `KEEPALIVE_MS` while
    /// live (every `STATUS_FAST_MS` from protocol 7), LIVE ON again when a
    /// status shows this client's bit gone.
    pub fn poll(&mut self, now_ms: u32) -> Option<Vec<u8>> {
        if self.ended {
            return None;
        }
        if self.status_seen {
            self.status_seen = false;
            self.status_at = Some(now_ms);
        }
        let since = now_ms.wrapping_sub(self.sent_ms);
        match self.state {
            State::Live => self.poll_live(now_ms, since),
            State::RemoteOff | State::NoLive => {
                if self.on_due {
                    return Some(self.send_on(now_ms));
                }
                if !self.asked || since >= IDLE_ASK_MS {
                    return Some(self.ask(now_ms));
                }
                None
            }
            State::Down | State::Asking => {
                if self.on_due {
                    self.state = State::Asking;
                    return Some(self.send_on(now_ms));
                }
                let due = if self.asked {
                    since >= ASK_MS
                } else {
                    !self.on_sent || now_ms.wrapping_sub(self.on_ms) >= self.reask_ms()
                };
                if !due {
                    return None;
                }
                self.state = State::Asking;
                Some(self.ask(now_ms))
            }
        }
    }

    fn poll_live(&mut self, now_ms: u32, since: u32) -> Option<Vec<u8>> {
        if self.relive != 0 && now_ms.wrapping_sub(self.on_ms) >= KEEPALIVE_MS {
            self.relive = 0; // it stayed live: the next lapse is asked again at once
        }
        if self.on_due {
            return Some(self.send_on(now_ms));
        }
        let fast = self.proto7() && now_ms.wrapping_sub(self.status_ms) >= STATUS_FAST_MS;
        if since >= KEEPALIVE_MS || fast {
            self.status_ms = now_ms;
            return Some(self.send(now_ms, CMD_LIVE, &[SUB_STATUS]));
        }
        None
    }

    /// Leaving: LIVE ON with the other hosts' bits while any are held, LIVE
    /// OFF when none are; nothing when not live (this client holds nothing
    /// then). No request goes after it until `restart`.
    pub fn end(&mut self) -> Option<Vec<u8>> {
        if self.ended {
            return None;
        }
        let held = self.is_live();
        let now = self.sent_ms;
        let msg = held.then(|| {
            let others = self.st.push & !NOTES;
            if others == 0 {
                self.send(now, CMD_LIVE, &[SUB_OFF])
            } else {
                self.send(now, CMD_LIVE, &[SUB_ON, others])
            }
        });
        self.ended = true;
        self.state = State::Down;
        self.on_due = false;
        msg
    }

    /// LIVE ON after a "not live" answer: at once the first time, then
    /// `REASK_MS` doubling up to `ASK_MS`, so a Digitone that answers "not
    /// live" to everything makes no loop. Only this retry waits.
    fn reask_ms(&self) -> u32 {
        let shift = if self.relive > 1 {
            u32::from(self.relive.min(7)) - 1
        } else {
            0
        };
        (REASK_MS << shift).min(ASK_MS)
    }

    /// The ask while not live: LIVE ON when a recent status told the other
    /// hosts' bits, else LIVE STATUS first (its answer brings LIVE ON).
    fn ask(&mut self, now_ms: u32) -> Vec<u8> {
        let fresh = self
            .status_at
            .is_some_and(|t| now_ms.wrapping_sub(t) < STATUS_FRESH_MS);
        if fresh {
            return self.send_on(now_ms);
        }
        let msg = self.send(now_ms, CMD_LIVE, &[SUB_STATUS]);
        self.ask_seq = Some(self.seq);
        msg
    }

    fn send_on(&mut self, now_ms: u32) -> Vec<u8> {
        self.on_due = false;
        self.ask_seq = None;
        let msg = self.send(now_ms, CMD_LIVE, &[SUB_ON, self.others | NOTES]);
        self.on_ms = now_ms;
        self.on_sent = true;
        self.on_seq = self.seq;
        msg
    }

    /// One request: the next number, the frame; it also keeps the lease.
    pub(super) fn send(&mut self, now_ms: u32, cmd: u8, args: &[u8]) -> Vec<u8> {
        self.seq = seq::next(self.seq);
        self.requests = self.requests.wrapping_add(1);
        self.asked = true;
        self.sent_ms = now_ms;
        encode(self.seq, cmd, args)
    }

    /// `send` while live (and `ok`), else nothing.
    pub(super) fn send_live(
        &mut self,
        now_ms: u32,
        ok: bool,
        cmd: u8,
        args: &[u8],
    ) -> Option<Vec<u8>> {
        (self.is_live() && ok).then(|| self.send(now_ms, cmd, args))
    }
}
