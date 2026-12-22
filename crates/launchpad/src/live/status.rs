//! LIVE STATUS: the counters (31 bytes), the record byte (protocol 6), the
//! sequencer part (protocol 7), the loop (9, 10), the change signals (11),
//! the mixer counter (12) and the cue (14); and the LIVE ON bits it shows.

use super::client::{CueMulti, Live, NOTES};
use super::seq;
use super::types::{
    CHG_MIX, CHG_STEPS, Live7, MIXER_FALLBACK_MS, MIXER_FALLBACK12_MS, State, TRACKS,
};

/// The counters' part: every status has it.
pub(super) const STATUS_BYTES: usize = 31;
/// Protocol 6: the record byte.
const RECORD_PROTO: u8 = 6;
const REC_BYTE: usize = 72;
/// Protocol 7: from byte 73, through the chain position (81), with the
/// counters (89).
const P7_BYTE: usize = 73;
const P7_BYTES: usize = 81;
const P7_COUNTERS_BYTES: usize = 89;
/// Protocol 9: the loop mask, the last byte of 117.
const LOOP_BYTE: usize = 116;
const LOOP_STATUS_BYTES: usize = 117;
/// Protocol 10: the loop in steps, 119 bytes.
const LOOP_START_BYTE: usize = 117;
const LOOP_LEN_BYTE: usize = 118;
const LOOP2_STATUS_BYTES: usize = 119;
/// Protocol 11: the change signals, 124 bytes.
const P11_STATUS_BYTES: usize = 124;
const EDIT_BYTE: usize = 119;
const ACTIVE_BYTE: usize = 120;
const MIXC_BYTE: usize = 121;
const LOOPC_BYTE: usize = 122;
const PAT_BYTE: usize = 123;
/// Protocol 12: the mixer counter, 125 bytes.
const P12_STATUS_BYTES: usize = 125;
const FAD_BYTE: usize = 124;
/// Protocol 14: the cue, 131 bytes.
const P14_STATUS_BYTES: usize = 131;
const CUE_ACTIVE_BYTE: usize = 125;
const CUE_MODE_BYTE: usize = 126;

pub(super) fn u16be(s: &[u8]) -> u16 {
    u16::from_be_bytes([s[0], s[1]])
}

pub(super) fn u32be(s: &[u8]) -> u32 {
    u32::from_be_bytes([s[0], s[1], s[2], s[3]])
}

impl Live {
    /// A LIVE answer with status 0 and its data: the status, then what its
    /// LIVE ON bits ask of this client.
    pub(super) fn take_status(&mut self, rseq: u16, s: &[u8]) {
        if s.len() < STATUS_BYTES {
            return;
        }
        self.read_counters(s);
        self.read_live7(s);
        if self.st.p7_valid != 0 && self.st.p7.p11_valid != 0 {
            let trk = self.st.p7.active_trk;
            // a status sent before the last select may carry the old track
            if usize::from(trk) < TRACKS
                && (!self.has_select || seq::is_after(rseq, self.select_seq))
            {
                self.active = Some(trk);
            }
        }
        self.status_seen = true;
        self.others = self.st.push & !NOTES;
        self.check_bits(rseq);
    }

    /// The bits: while live, a status (not older than the last LIVE ON)
    /// without any bit means live control is off; without this client's
    /// bit, another host took it away: LIVE ON again. While not live, the
    /// answer to the STATUS asked before a LIVE ON brings that LIVE ON.
    fn check_bits(&mut self, rseq: u16) {
        let push = self.st.push;
        if self.state == State::Live {
            if rseq != self.on_seq && !seq::is_after(rseq, self.on_seq) {
                return;
            }
            if push == 0 {
                self.state = State::Asking;
                self.asked = false;
                self.on_due = true;
            } else if push & NOTES == 0 {
                self.on_due = true;
            }
        } else if self.ask_seq == Some(rseq) {
            self.ask_seq = None;
            self.on_due = true;
        }
    }

    fn read_counters(&mut self, s: &[u8]) {
        let st = &mut self.st;
        st.valid = 1;
        st.proto = s[0];
        st.push = s[1];
        st.lease = s[2];
        st.made = u32be(&s[5..]);
        st.sent = u32be(&s[9..]);
        st.lost = u32be(&s[13..]);
        st.dropped = u32be(&s[17..]);
        st.msgs = u32be(&s[21..]);
        st.waited = u32be(&s[25..]);
        let rec = s[0] >= RECORD_PROTO && s.len() > REC_BYTE;
        st.rec_valid = u8::from(rec);
        st.rec_bits = if rec { s[REC_BYTE] } else { 0 };
    }

    /// The protocol-7 bytes after protocol 6's 73.
    fn read_live7(&mut self, s: &[u8]) {
        let n = s.len();
        let valid = self.st.proto >= 7 && n >= P7_BYTES;
        self.st.p7_valid = u8::from(valid);
        if !valid {
            return;
        }
        let p = &mut self.st.p7;
        let q = &s[P7_BYTE..];
        p.transport = q[0];
        p.playing = q[1];
        p.next = q[2];
        p.mode = q[3];
        p.chain_count = u16be(&q[4..]);
        p.chain_pos = u16be(&q[6..]);
        let counters = n >= P7_COUNTERS_BYTES;
        p.counters = u8::from(counters);
        p.applied = if counters { u32be(&q[8..]) } else { 0 };
        p.refused = if counters { u32be(&q[12..]) } else { 0 };
        let looped = n >= LOOP_STATUS_BYTES;
        p.loop_valid = u8::from(looped);
        p.loop_mask = if looped { s[LOOP_BYTE] } else { 0 };
        let loop2 = n >= LOOP2_STATUS_BYTES;
        p.loop_start = if loop2 { s[LOOP_START_BYTE] } else { 0 };
        p.loop_len = if loop2 { s[LOOP_LEN_BYTE] } else { 0 };
        self.take_p11(s);
        self.live7_fresh = true;
    }

    /// Protocol 11: a counter that differs from the last status's is a
    /// change; the first status is the baseline.
    fn take_p11(&mut self, s: &[u8]) {
        let n = s.len();
        let valid = self.st.proto >= 11 && n >= P11_STATUS_BYTES;
        let p = &mut self.st.p7;
        p.p11_valid = u8::from(valid);
        if !valid {
            self.p11_base = false;
            p.p12_valid = 0;
            p.p14_valid = 0;
            return;
        }
        p.edit = s[EDIT_BYTE];
        p.active_trk = s[ACTIVE_BYTE];
        p.mix = s[MIXC_BYTE];
        p.loopc = s[LOOPC_BYTE];
        p.pat = s[PAT_BYTE];
        if self.p11_base {
            if p.edit != self.p11_edit || p.pat != self.p11_pat || p.loopc != self.p11_loop {
                self.p11_chg |= CHG_STEPS;
            }
            if p.mix != self.p11_mix {
                self.p11_chg |= CHG_MIX;
            }
        }
        self.p11_edit = p.edit;
        self.p11_pat = p.pat;
        self.p11_loop = p.loopc;
        self.p11_mix = p.mix;
        self.p11_base = true;
        self.take_p12(s);
    }

    /// Protocol 12: the mixer counter; protocol 14: the cue.
    fn take_p12(&mut self, s: &[u8]) {
        let n = s.len();
        let proto = self.st.proto;
        let p = &mut self.st.p7;
        let valid = proto >= 12 && n >= P12_STATUS_BYTES;
        p.p12_valid = u8::from(valid);
        if !valid {
            self.p12_base = false;
            p.p14_valid = 0;
            return;
        }
        p.fad = s[FAD_BYTE];
        if self.p12_base && p.fad != self.p12_fad {
            self.p11_chg |= CHG_MIX;
        }
        self.p12_fad = p.fad;
        self.p12_base = true;
        let cue = proto >= 14 && n >= P14_STATUS_BYTES;
        p.p14_valid = u8::from(cue);
        if cue {
            p.cue_active = s[CUE_ACTIVE_BYTE];
            p.cue_mode = s[CUE_MODE_BYTE];
            p.cue_mask = u16be(&s[CUE_MODE_BYTE + 1..]);
            p.cue_vol = s[CUE_MODE_BYTE + 3];
            p.cue_bal = s[CUE_MODE_BYTE + 4];
            p.cue_ack = 0;
            if p.cue_mask.count_ones() > 1 {
                self.cue_multi = CueMulti::Yes; // several tracks cued on the panel
            }
        }
    }

    pub(super) fn proto7(&self) -> bool {
        self.st.valid != 0 && self.st.proto >= 7
    }

    /// The last LIVE STATUS is protocol 11 with the change signals.
    #[must_use]
    pub fn proto11(&self) -> bool {
        self.st.valid != 0 && self.st.p7_valid != 0 && self.st.p7.p11_valid != 0
    }

    /// ... protocol 12 with the mixer counter.
    #[must_use]
    pub fn proto12(&self) -> bool {
        self.proto11() && self.st.p7.p12_valid != 0
    }

    /// ... protocol 14 with the cue.
    #[must_use]
    pub fn proto14(&self) -> bool {
        self.proto12() && self.st.p7.p14_valid != 0
    }

    /// A poll's slow period: `old_ms` without the change signals, `p11_ms`
    /// with them.
    #[must_use]
    pub fn fallback_ms(&self, old_ms: u32, p11_ms: u32) -> u32 {
        if self.proto11() { p11_ms } else { old_ms }
    }

    /// The MIXER poll's slow period: `old_ms`, `MIXER_FALLBACK_MS` on
    /// protocol 11, `MIXER_FALLBACK12_MS` on 12.
    #[must_use]
    pub fn mixer_fallback_ms(&self, old_ms: u32) -> u32 {
        if self.proto12() {
            MIXER_FALLBACK12_MS
        } else if self.proto11() {
            MIXER_FALLBACK_MS
        } else {
            old_ms
        }
    }

    /// The changes (`CHG_*`) the statuses showed since the last call.
    pub fn take_changes(&mut self) -> u32 {
        std::mem::take(&mut self.p11_chg)
    }

    /// The protocol-7 part of the last LIVE STATUS (or CUE SET's answer),
    /// once.
    pub fn take_live7(&mut self) -> Option<Live7> {
        std::mem::take(&mut self.live7_fresh).then_some(self.st.p7)
    }
}
