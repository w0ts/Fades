//! The Session page: a press cues its pattern; with it held, the others
//! build a chain, sent when it is let go. The Digitone's TRANSPORT, CHAIN
//! and protocol-7 status.

use super::{Mode, Surface};
use crate::act::{Act, ActKind};
use crate::live::types::{
    CHAIN_CLEAR, CHAIN_MAX, CHAIN_SET, Chain, Live7, PATTERN_CUE, Pattern, Patterns,
};
use crate::lpx::frame::Ev;
use crate::patterns::{self, OK_CHAIN, OK_CUE, OK_LIVE7, OK_READS, Press, Release, Req};

impl Surface {
    /// A pad of the Session page, pressed or let go.
    pub(super) fn session_pad(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let pad = ev.row * 8 + ev.col;
        if ev.value == 0 {
            self.session_release(pad, out);
            return;
        }
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        let p = self.sess.pattern_of_pad(ev.col, ev.row);
        let name = patterns::name(p);
        match self.sess.press(pad, p, self.now_ms) {
            Press::Added => {
                let n = self.sess.chain_list().len();
                self.say(&format!("CHAIN {n}: {name}"));
                return;
            }
            Press::Full => {
                self.say(&format!("CHAIN FULL ({CHAIN_MAX})"));
                return;
            }
            Press::Cue => {}
        }
        if !self.pat_cue_ok {
            self.say("PATTERN: DN2 TOO OLD");
            return;
        }
        self.sess.cue(p, self.now_ms);
        self.say(&format!("CUE {name}"));
        let mut a = Act::new(ActKind::Pattern, 0, p);
        a.vel = PATTERN_CUE;
        out.push(a);
    }

    /// The held pad let go: its chain goes (CHAIN SET), or the playing
    /// pattern held alone clears the chain.
    fn session_release(&mut self, pad: u8, out: &mut Vec<Act>) {
        let Some(k) = self.sess.release(pad, self.now_ms) else {
            return;
        };
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        if !self.chain_ok {
            self.say("CHAIN: DN2 TOO OLD");
            return;
        }
        let mut a = Act::new(ActKind::Chain, 0, 0);
        if k == Release::Clear {
            self.sess.chain_cleared();
            self.say("CHAIN CLEARED");
            a.vel = CHAIN_CLEAR;
        } else {
            let n = super::byte(self.sess.chain_list().len());
            self.sess.chain_sent();
            self.say(&format!("CHAIN OF {n}"));
            a.note = n;
            a.vel = CHAIN_SET;
        }
        out.push(a);
    }

    /// The Session page's next read (shown and live only).
    pub fn session_due(&mut self) -> Option<Req> {
        if self.mode != Mode::Session || !self.is_live() {
            return None;
        }
        let ok = [
            (self.pat_reads_ok, OK_READS),
            (self.pat_cue_ok, OK_CUE),
            (self.chain_ok, OK_CHAIN),
            (self.live7, OK_LIVE7),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .fold(0, |m, (_, bit)| m | bit);
        self.sess.due(self.now_ms, ok)
    }

    /// PATTERNS' answer: one bank.
    pub fn on_patterns(&mut self, p: &Patterns) {
        self.sess.on_patterns(p);
    }

    /// PATTERN's answer: the playing and next patterns.
    pub fn on_pattern(&mut self, p: &Pattern) {
        self.sess.on_next(p.playing, p.next, self.now_ms);
    }

    /// CHAIN's answer.
    pub fn on_chain(&mut self, c: &Chain) {
        self.sess.on_chain(c);
    }

    /// The chain a `Chain` act with vel `CHAIN_SET` sends.
    pub fn chain_list(&self) -> &[u8] {
        self.sess.chain_list()
    }

    /// The Digitone reads its patterns (PATTERNS) and cues one (PATTERN);
    /// losing PATTERN says so once.
    pub fn set_patterns(&mut self, reads_ok: bool, cue_ok: bool) {
        if self.pat_cue_ok && !cue_ok {
            self.sess.clear_cue();
            self.say("PATTERN: DN2 TOO OLD");
        }
        self.pat_cue_ok = cue_ok;
        self.pat_reads_ok = reads_ok;
    }

    /// Tempo peers on the network: the network leads the transport.
    pub fn set_peers(&mut self, peers: bool) {
        self.tr.set_peers(peers);
    }

    /// The Digitone leads the transport (start / stop sends TRANSPORT).
    pub fn dn2_leads(&self) -> bool {
        self.tr.dn2_leads(self.is_live())
    }

    /// The Digitone takes TRANSPORT and CHAIN. Silent: a refusal is said
    /// at the press.
    pub fn set_stage8(&mut self, transport_ok: bool, chain_ok: bool) {
        self.tr.set_command(transport_ok);
        self.chain_ok = chain_ok;
    }

    /// TRANSPORT's answer (`None`: none came). What the host's transport
    /// must do: `Some(true)` start, `Some(false)` stop.
    pub fn on_dn2_transport(&mut self, state: Option<u8>) -> Option<bool> {
        self.tr.on_dn2(state?, true, self.now_ms)
    }

    /// The protocol-7 status: the cue, the loop, the patterns, the chain
    /// and the transport. What the host's transport must do, as
    /// `on_dn2_transport`.
    pub fn on_live7(&mut self, s: &Live7) -> Option<bool> {
        self.live7 = true;
        if s.p14_valid != 0 {
            self.mix
                .set_cue_unit(s.cue_mode, s.cue_mask, self.now_ms, s.cue_ack != 0);
        } else {
            self.mix.cue_unit_off();
        }
        if s.loop_valid != 0 {
            self.on_loop(s.loop_start, s.loop_len);
        }
        self.sess.on_next(s.playing, s.next, self.now_ms);
        self.sess.on_chain_count(s.chain_count);
        self.tr.on_dn2(s.transport, false, self.now_ms)
    }
}
