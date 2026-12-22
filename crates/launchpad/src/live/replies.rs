//! What comes back: the note push, and the replies to this client's
//! requests. A refused command (status 2 from a build without it) is
//! latched off until `restart`; a single refusal (a full queue, a bad
//! moment) is counted and changes nothing else; 4 and 7 are live control's
//! own (the state).

use fades_dn2::wishes::frame::{Reply, decode_reply};

use super::client::{CueMulti, Input, Live, Lpcmd};
use super::seq;
use super::types::{
    CMD_CHAIN, CMD_CUE_SET, CMD_GRID, CMD_LENGTH, CMD_LIVE, CMD_LOOP, CMD_MESSAGE, CMD_MIXER,
    CMD_MIXER_SET, CMD_MUTE_SET, CMD_PATTERN, CMD_PATTERNS, CMD_PLAY, CMD_PUSH, CMD_RECORD,
    CMD_SCALE, CMD_SCALE_SET, CMD_STEP, CMD_STEP_MUTE, CMD_STEP_NOTES, CMD_STEPS, CMD_TRACK,
    CMD_TRANSPORT, CUE_BRIGHT, Grid, NOTES_MAX, Note, State, TR_PAUSED,
};

pub(super) const ST_OK: u8 = 0;
pub(super) const ST_NOT_UNDERSTOOD: u8 = 2;
const ST_NOT_LIVE: u8 = 4;
pub(super) const ST_BUSY: u8 = 5;
const ST_RECORD_BUSY: u8 = 6;
const ST_REMOTE_OFF: u8 = 7;
/// From this protocol SCALE SET and the mixer writes exist: their status 2
/// is one write refused, not a build without them.
pub(super) const SCALE_PROTO_ROOT: u8 = 5;
/// The push: u8 n, u16 lost, then n notes of 6 bytes.
const PUSH_HEAD: usize = 3;
const NOTE_BYTES: usize = 6;

/// The commands whose replies this client reads.
const OURS: [u8; 22] = [
    CMD_LIVE,
    CMD_TRACK,
    CMD_PLAY,
    CMD_STEPS,
    CMD_STEP,
    CMD_MESSAGE,
    CMD_MIXER,
    CMD_SCALE,
    CMD_SCALE_SET,
    CMD_MIXER_SET,
    CMD_MUTE_SET,
    CMD_CUE_SET,
    CMD_RECORD,
    CMD_PATTERNS,
    CMD_PATTERN,
    CMD_TRANSPORT,
    CMD_CHAIN,
    CMD_LOOP,
    CMD_LENGTH,
    CMD_STEP_NOTES,
    CMD_STEP_MUTE,
    CMD_GRID,
];

/// The note push, unasked, with a sequence of its own (always taken).
fn push(r: &Reply) -> Input {
    let d = &r.data;
    if r.status != ST_OK || d.len() < PUSH_HEAD {
        return Input::Ignored;
    }
    let k = usize::from(d[0]);
    if k > NOTES_MAX || d.len() < PUSH_HEAD + k * NOTE_BYTES {
        return Input::Ignored;
    }
    let notes = d[PUSH_HEAD..PUSH_HEAD + k * NOTE_BYTES]
        .as_chunks::<NOTE_BYTES>()
        .0
        .iter()
        .map(|p| Note {
            track: p[0],
            step: p[1],
            note: p[2],
            vel: p[3],
            length: p[4],
            flags: p[5],
        })
        .collect();
    Input::Push(notes)
}

impl Live {
    /// A `SysEx` from the Digitone (`F0 .. F7`). Replies to other hosts'
    /// requests (numbers outside this client's range) are ignored.
    pub fn input(&mut self, msg: &[u8]) -> Input {
        let Some(r) = decode_reply(msg) else {
            return Input::Ignored;
        };
        if r.cmd == CMD_PUSH {
            return push(&r);
        }
        if !seq::ours(r.seq) || !OURS.contains(&r.cmd) {
            return Input::Ignored;
        }
        if !self.command_reply(&r) {
            self.state_reply(&r);
            if r.cmd == CMD_LIVE && r.status == ST_OK {
                self.take_status(r.seq, &r.data);
            }
        }
        Input::Reply
    }

    /// The command's own part; true when the reply is fully handled (live
    /// control's state is left as it is).
    fn command_reply(&mut self, r: &Reply) -> bool {
        match r.cmd {
            CMD_PLAY => self.latch(r, |l| l.play_ok = false),
            CMD_MESSAGE => self.latch(r, |l| l.msg_ok = false),
            CMD_LOOP | CMD_LENGTH => {
                self.loop_length_reply(r);
                true
            }
            CMD_TRANSPORT | CMD_CHAIN => self.sequencer_reply(r),
            CMD_PATTERNS | CMD_PATTERN => self.patterns_reply(r),
            CMD_RECORD => self.record_reply(r),
            CMD_MIXER_SET | CMD_MUTE_SET => self.mix_set_reply(r),
            CMD_CUE_SET => self.cue_set_reply(r),
            CMD_SCALE | CMD_SCALE_SET => self.scale_reply(r),
            CMD_MIXER => self.mixer_reply(r),
            CMD_GRID => self.grid_reply(r),
            CMD_STEP_MUTE => self.step_mute_reply(r),
            CMD_STEP_NOTES => self.step_notes_reply(r),
            CMD_STEPS | CMD_STEP => self.steps_reply(r),
            CMD_TRACK => self.track_reply(r),
            _ => false,
        }
    }

    /// Status 2 latches the command off (`off`); handled then.
    fn latch(&mut self, r: &Reply, off: impl FnOnce(&mut Self)) -> bool {
        if r.status == ST_NOT_UNDERSTOOD {
            off(self);
            return true;
        }
        false
    }

    /// Live control's state: 0 live, 7 REMOTE CONTROL off, 2 no live
    /// control, 4 the lease ran out (LIVE ON again, with the back-off).
    fn state_reply(&mut self, r: &Reply) {
        match r.status {
            ST_OK => {
                // a LIVE STATUS asked while not live says nothing of this
                // client's live control: only LIVE ON's answer brings it
                let asked_status =
                    r.cmd == CMD_LIVE && self.state != State::Live && r.seq != self.on_seq;
                if !asked_status {
                    self.state = State::Live;
                }
            }
            ST_REMOTE_OFF => self.state = State::RemoteOff,
            ST_NOT_UNDERSTOOD => self.state = State::NoLive,
            ST_NOT_LIVE => {
                self.state = State::Asking;
                self.asked = false;
                self.relive = self.relive.saturating_add(1);
            }
            _ => {}
        }
    }

    /// A refusal that only a build without the step-tool commands gives:
    /// while they are not known to be there, none of them is.
    fn lpcmd_absent(&mut self) {
        if self.lpcmd == Lpcmd::Yes {
            return;
        }
        self.lpcmd = Lpcmd::No;
        self.chord_ok = false;
        self.notes_ok = false;
        self.mute_ok = false;
        self.grid_ok = false;
    }

    fn grid_reply(&mut self, r: &Reply) -> bool {
        match r.status {
            ST_NOT_UNDERSTOOD => {
                self.step_refused += 1;
                if self.lpcmd == Lpcmd::Yes {
                    self.grid_refused += 1;
                } else {
                    self.lpcmd_absent();
                }
                true
            }
            ST_BUSY => {
                self.grid_busy += 1;
                true
            }
            ST_OK => {
                self.lpcmd = Lpcmd::Yes;
                let d = &r.data;
                // only a read's answer: a set's still shows the old value
                let read = self.grid_has_read && r.seq == self.grid_read_seq;
                if read && d.len() >= 4 && d[0] <= 15 && d[3] <= 1 {
                    self.grid = Some(Grid {
                        track: d[0],
                        grid: d[1],
                        speed: d[2],
                        mode: d[3],
                    });
                }
                false
            }
            _ => false,
        }
    }

    fn step_mute_reply(&mut self, r: &Reply) -> bool {
        match r.status {
            ST_NOT_UNDERSTOOD => {
                self.step_refused += 1;
                if self.lpcmd == Lpcmd::Yes {
                    self.mute_refused += 1;
                } else if r.seq == self.mute_seq {
                    self.mute_ok = false;
                }
                true
            }
            ST_BUSY => {
                self.step_busy += 1;
                true
            }
            ST_OK => {
                self.lpcmd = Lpcmd::Yes;
                false
            }
            _ => false,
        }
    }

    fn step_notes_reply(&mut self, r: &Reply) -> bool {
        match r.status {
            ST_NOT_UNDERSTOOD => {
                self.step_refused += 1;
                self.notes_ok = false;
                self.lpcmd_absent();
                true
            }
            ST_OK => {
                self.lpcmd = Lpcmd::Yes;
                self.take_step_notes_reply(r);
                false
            }
            _ => false,
        }
    }

    fn steps_reply(&mut self, r: &Reply) -> bool {
        let chord = r.cmd == CMD_STEP && r.seq == self.chord_seq;
        match r.status {
            ST_NOT_UNDERSTOOD => {
                self.step_refused += 1;
                if chord {
                    if self.lpcmd == Lpcmd::Yes {
                        self.chord_full += 1; // a full chord: that write only
                    } else {
                        self.chord_ok = false; // a build without the chord ops
                    }
                }
                true
            }
            ST_BUSY => {
                self.step_busy += 1;
                true
            }
            ST_OK => {
                if chord {
                    self.lpcmd = Lpcmd::Yes;
                }
                if r.cmd == CMD_STEPS {
                    self.take_steps_reply(r);
                }
                false
            }
            _ => false,
        }
    }

    fn track_reply(&mut self, r: &Reply) -> bool {
        let mine = self.has_read && r.seq == self.read_seq;
        if r.status == ST_NOT_UNDERSTOOD {
            if mine {
                self.read_ok = false;
            }
            return true;
        }
        if r.status == ST_OK && mine && r.data.first().is_some_and(|&t| t <= 15) {
            // the read must have been sent after the last select
            if !self.has_select || seq::is_after(self.read_seq, self.select_seq) {
                self.active = Some(r.data[0]);
            }
        }
        false
    }

    fn loop_length_reply(&mut self, r: &Reply) {
        let is_loop = r.cmd == CMD_LOOP;
        match r.status {
            ST_NOT_UNDERSTOOD if is_loop => self.loop_ok = false,
            ST_NOT_UNDERSTOOD => self.length_ok = false,
            ST_BUSY if is_loop => self.loop_busy += 1,
            ST_BUSY => self.length_busy += 1,
            ST_OK if r.data.len() >= 2 => {
                let echo = Some((r.data[0], r.data[1]));
                if is_loop {
                    self.loop_echo = echo;
                } else {
                    self.length_echo = echo;
                }
            }
            _ => {}
        }
    }

    fn sequencer_reply(&mut self, r: &Reply) -> bool {
        let chain = r.cmd == CMD_CHAIN;
        match r.status {
            ST_NOT_UNDERSTOOD => {
                if chain {
                    self.chain_ok = false;
                } else {
                    self.transport_ok = false;
                }
                true
            }
            ST_BUSY => {
                if chain {
                    self.chain_busy += 1;
                }
                true
            }
            ST_OK => {
                if chain {
                    self.take_chain_reply(r);
                } else if let Some(&s) = r.data.first().filter(|&&s| s <= TR_PAUSED) {
                    self.transport = Some(s);
                }
                false
            }
            _ => false,
        }
    }

    fn patterns_reply(&mut self, r: &Reply) -> bool {
        let bank = r.cmd == CMD_PATTERNS;
        match r.status {
            ST_NOT_UNDERSTOOD => {
                if bank {
                    self.patterns_ok = false;
                } else {
                    self.pattern_ok = false;
                }
                true
            }
            ST_OK => {
                if bank {
                    self.take_patterns_reply(r);
                } else {
                    self.take_pattern_reply(r);
                }
                false
            }
            _ => false,
        }
    }

    fn record_reply(&mut self, r: &Reply) -> bool {
        match r.status {
            ST_NOT_UNDERSTOOD => {
                self.record_ok = false;
                true
            }
            ST_RECORD_BUSY => {
                self.record_busy += 1; // GRID or STEP RECORDING is on
                true
            }
            _ => false,
        }
    }

    fn mix_set_reply(&mut self, r: &Reply) -> bool {
        if r.status != ST_NOT_UNDERSTOOD && r.status != ST_BUSY {
            return false;
        }
        let has_writes = self.st.valid != 0 && self.st.proto >= SCALE_PROTO_ROOT;
        if r.status == ST_NOT_UNDERSTOOD && !has_writes {
            self.mix_set_ok = false; // a build without the mixer writes
        } else {
            self.mix_set_refused += 1;
        }
        true
    }

    /// CUE SET's answer is the state after: `u8 cue mode on, u8 mode, u16
    /// mask, u8 A, u8 B`.
    fn cue_set_reply(&mut self, r: &Reply) -> bool {
        let d = &r.data;
        let cue = self.st.p7_valid != 0 && self.st.p7.p14_valid != 0;
        if r.status == ST_OK && d.len() >= 6 && d[1] <= CUE_BRIGHT && cue {
            let p = &mut self.st.p7;
            p.cue_active = d[0];
            p.cue_mode = d[1];
            p.cue_mask = u16::from_be_bytes([d[2], d[3]]);
            p.cue_vol = d[4];
            p.cue_bal = d[5];
            p.cue_ack = 1;
            if r.seq == self.cue_multi_seq || p.cue_mask.count_ones() > 1 {
                self.cue_multi = CueMulti::Yes; // several bits taken (or reported)
            }
            self.live7_fresh = true;
            return false;
        }
        if r.status == ST_NOT_UNDERSTOOD
            && r.seq == self.cue_multi_seq
            && self.cue_multi == CueMulti::Unknown
        {
            self.cue_multi = CueMulti::No; // a build that cues one track at a time
        }
        if r.status == ST_NOT_UNDERSTOOD || r.status == ST_BUSY {
            self.cue_set_refused += 1;
            return true;
        }
        false
    }

    fn scale_reply(&mut self, r: &Reply) -> bool {
        let read = r.cmd == CMD_SCALE;
        match r.status {
            ST_NOT_UNDERSTOOD => {
                if read {
                    self.scale_ok = false;
                } else if self.st.valid != 0 && self.st.proto >= SCALE_PROTO_ROOT {
                    self.scale_set_refused += 1; // a build that has it: that write only
                } else {
                    self.scale_set_ok = false;
                }
                true
            }
            ST_OK => {
                if read {
                    self.take_scale_reply(r);
                } else {
                    self.take_scale_set_reply(r);
                }
                false
            }
            _ => false,
        }
    }

    fn mixer_reply(&mut self, r: &Reply) -> bool {
        match r.status {
            ST_NOT_UNDERSTOOD => true,
            ST_OK => {
                self.take_mixer_reply(r);
                false
            }
            _ => false,
        }
    }
}
