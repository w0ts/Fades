//! The requests other than LIVE ON and the keep-alive. Each goes only while
//! live and while the Digitone has not refused that command; arguments it
//! would refuse are not sent (`None`). Any request keeps the lease.

use super::client::{CueMulti, Live, SUB_ERASE};
use super::types::{
    BANK_PLAYING, BANKS, CHAIN_CLEAR, CHAIN_MAX, CHAIN_MIN, CHAIN_READ, CHAIN_SET, CMD_CHAIN,
    CMD_CUE_SET, CMD_GRID, CMD_LENGTH, CMD_LIVE, CMD_LOOP, CMD_MESSAGE, CMD_MIXER, CMD_MIXER_SET,
    CMD_MUTE_SET, CMD_PATTERN, CMD_PATTERNS, CMD_PLAY, CMD_RECORD, CMD_SCALE, CMD_SCALE_SET,
    CMD_STEP, CMD_STEP_MUTE, CMD_STEP_NOTES, CMD_STEPS, CMD_TRACK, CMD_TRANSPORT, CUE_BRIGHT,
    LENGTH_ALL, MSG_MAX, MixParam, PAGE_STEPS, PATTERN_JUMP, PATTERN_READ, PATTERNS, PlayOp,
    ROOT_UNCHANGED, SCALES, STEPS_MAX, StepOp, TR_PAUSE, TR_READ,
};

/// The active track (255 in a track byte).
const ACTIVE: u8 = 255;
/// The highest track and step number.
const LAST_TRACK: u8 = 15;
const LAST_STEP: u8 = 127;
/// `STEPS_MAX` as a byte (128 fits).
const STEPS_MAX_U8: u8 = 128;

fn valid_track_or_active(track: u8) -> bool {
    track <= LAST_TRACK || track == ACTIVE
}

/// The u16 as two big-endian bytes.
fn be(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}

/// One STEP write: `op` on `step` (0..127) of `track` (0..15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepEdit {
    pub track: u8,
    pub step: u8,
    pub op: StepOp,
    pub note: u8,
    /// 1..127, or 255: the track's.
    pub vel: u8,
    /// 0..127, or 255: the track's.
    pub len: u8,
}

impl StepEdit {
    #[must_use]
    pub const fn new(track: u8, step: u8, op: StepOp, note: u8, vel: u8, len: u8) -> Self {
        Self {
            track,
            step,
            op,
            note,
            vel,
            len,
        }
    }
}

impl Live {
    /// TRACK: select the Digitone's active track (0..15).
    pub fn track(&mut self, now_ms: u32, track: u8) -> Option<Vec<u8>> {
        let msg = self.send_live(now_ms, track <= LAST_TRACK, CMD_TRACK, &[track])?;
        self.select_seq = self.seq; // a read sent before this may answer the old track
        self.has_select = true;
        Some(msg)
    }

    /// The TRACK read (no argument) has not been refused.
    #[must_use]
    pub fn can_read_track(&self) -> bool {
        self.is_live() && self.read_ok
    }

    /// TRACK with no argument: the Digitone's active track (`take_active`).
    pub fn track_read(&mut self, now_ms: u32) -> Option<Vec<u8>> {
        let msg = self.send_live(now_ms, self.read_ok, CMD_TRACK, &[])?;
        self.read_seq = self.seq;
        self.has_read = true;
        Some(msg)
    }

    /// PLAY: `track` 0..15 or 255 (the active one).
    pub fn play(
        &mut self,
        now_ms: u32,
        track: u8,
        op: PlayOp,
        note: u8,
        vel: u8,
    ) -> Option<Vec<u8>> {
        let ok = self.play_ok && valid_track_or_active(track);
        self.send_live(now_ms, ok, CMD_PLAY, &[track, op as u8, note, vel])
    }

    /// Right after live control comes up: one PLAY "all notes off, every
    /// track" (silent), so PLAY's refusal is known before the first press.
    /// Once a connection.
    pub fn probe_play(&mut self, now_ms: u32) -> Option<Vec<u8>> {
        if self.play_probed {
            return None;
        }
        let msg = self.play(now_ms, ACTIVE, PlayOp::AllOff, 0, 0)?;
        self.play_probed = true;
        Some(msg)
    }

    /// STEPS: a page (0..7) of 16 steps of a track (0..15).
    pub fn steps_read(&mut self, now_ms: u32, track: u8, page: u8) -> Option<Vec<u8>> {
        let pages = STEPS_MAX / PAGE_STEPS;
        let ok = track <= LAST_TRACK && usize::from(page) < pages;
        self.send_live(now_ms, ok, CMD_STEPS, &[track, page])
    }

    /// STEP: `vel` 1..127 or 255 (the track's), `len` 0..127 or 255. The
    /// chord ops (`Add`, `Remove`) only while not refused.
    pub fn step_edit(&mut self, now_ms: u32, e: StepEdit) -> Option<Vec<u8>> {
        let chord = matches!(e.op, StepOp::Add | StepOp::Remove);
        let ok = e.track <= LAST_TRACK
            && e.step <= LAST_STEP
            && (!chord || self.chord_ok)
            && e.note <= 127
            && (e.vel == 255 || (1..=127).contains(&e.vel))
            && (e.len == 255 || e.len <= 127);
        let args = [e.track, e.step, e.op as u8, e.note, e.vel, e.len];
        let msg = self.send_live(now_ms, ok, CMD_STEP, &args)?;
        if chord {
            self.chord_seq = self.seq; // its refusal is the one that tells
        }
        Some(msg)
    }

    /// STEP NOTES: every note of a step.
    pub fn step_notes_read(&mut self, now_ms: u32, track: u8, step: u8) -> Option<Vec<u8>> {
        let ok = self.notes_ok && track <= LAST_TRACK && step <= LAST_STEP;
        self.send_live(now_ms, ok, CMD_STEP_NOTES, &[track, step])
    }

    /// STEP MUTE: `mute` 1 mutes the step's trig, 0 plays it again.
    pub fn step_mute(&mut self, now_ms: u32, track: u8, step: u8, mute: u8) -> Option<Vec<u8>> {
        let ok = self.mute_ok && track <= LAST_TRACK && step <= LAST_STEP && mute <= 1;
        let msg = self.send_live(now_ms, ok, CMD_STEP_MUTE, &[track, step, mute])?;
        self.mute_seq = self.seq;
        Some(msg)
    }

    /// GRID SPEED read: only a read's answer is taken (`take_grid`).
    pub fn grid_read(&mut self, now_ms: u32, track: u8) -> Option<Vec<u8>> {
        let ok = self.grid_ok && track <= LAST_TRACK;
        let msg = self.send_live(now_ms, ok, CMD_GRID, &[track])?;
        self.grid_read_seq = self.seq;
        self.grid_has_read = true;
        Some(msg)
    }

    /// GRID SPEED set: `grid` 0 1/4 .. 3 1/32. Its answer still shows the
    /// old value: read again a little later.
    pub fn grid_set(&mut self, now_ms: u32, track: u8, grid: u8) -> Option<Vec<u8>> {
        let ok = self.grid_ok && track <= LAST_TRACK && grid <= 3;
        self.send_live(now_ms, ok, CMD_GRID, &[track, grid])
    }

    /// The first GRID read of a connection: its refusal says the Digitone
    /// has none of the step-tool commands. Once a connection.
    pub fn probe_grid(&mut self, now_ms: u32, track: u8) -> Option<Vec<u8>> {
        if self.grid_probed {
            return None;
        }
        let msg = self.grid_read(now_ms, track)?;
        self.grid_probed = true;
        Some(msg)
    }

    /// SCALE of the active track (one short name follows the header).
    pub fn scale_read(&mut self, now_ms: u32) -> Option<Vec<u8>> {
        let last = u8::try_from(SCALES - 1).unwrap_or(u8::MAX);
        self.send_live(now_ms, self.scale_ok, CMD_SCALE, &[ACTIVE, last, 1])
    }

    /// SCALE SET of the active track: `scale` 0..35, `root` 0..11 or
    /// `ROOT_UNCHANGED`.
    pub fn scale_set(&mut self, now_ms: u32, scale: u8, root: u8) -> Option<Vec<u8>> {
        let ok = self.scale_set_ok
            && usize::from(scale) < SCALES
            && (root < 12 || root == ROOT_UNCHANGED);
        self.send_live(now_ms, ok, CMD_SCALE_SET, &[ACTIVE, scale, root])
    }

    /// MIXER: every track's values and the mute / solo masks.
    pub fn mixer_read(&mut self, now_ms: u32) -> Option<Vec<u8>> {
        self.send_live(now_ms, true, CMD_MIXER, &[])
    }

    /// MIXER SET: one value (0..127) of a track (0..15 or 255).
    pub fn mixer_set(
        &mut self,
        now_ms: u32,
        track: u8,
        param: MixParam,
        value: u8,
    ) -> Option<Vec<u8>> {
        let ok = self.mix_set_ok && valid_track_or_active(track) && value <= 127;
        self.send_live(now_ms, ok, CMD_MIXER_SET, &[track, param as u8, value])
    }

    /// MUTE SET: `which` 0 the mute mask (bit t: track t + 1), the whole
    /// mask. `which` 1, the solo mask, is never sent: solo is dropped from
    /// the Digitone's live control, which refuses it (status 2). A refused
    /// MUTE SET is counted once and never sent again by itself.
    pub fn mute_set(&mut self, now_ms: u32, which: u8, mask: u16) -> Option<Vec<u8>> {
        let [hi, lo] = be(mask);
        let ok = self.mix_set_ok && which == 0;
        self.send_live(now_ms, ok, CMD_MUTE_SET, &[which, hi, lo])
    }

    /// CUE SET (protocol 14 only): `mode` 0..2, `mask` the cued tracks
    /// (several bits with the multi-track cue; never again once this
    /// Digitone refused several). One request a call, no retry.
    pub fn cue_set(&mut self, now_ms: u32, mode: u8, mask: u16) -> Option<Vec<u8>> {
        let [hi, lo] = be(mask);
        let several = mask.count_ones() > 1;
        let ok =
            self.proto14() && mode <= CUE_BRIGHT && !(several && self.cue_multi == CueMulti::No);
        let sent = self.send_live(now_ms, ok, CMD_CUE_SET, &[mode, hi, lo]);
        if sent.is_some() {
            self.cue_multi_seq = if several { self.seq } else { 0 };
        }
        sent
    }

    /// LIVE ERASE: bit t of `tracks` erases track t as it plays; 0 all off.
    pub fn erase(&mut self, now_ms: u32, tracks: u16) -> Option<Vec<u8>> {
        let [hi, lo] = be(tracks);
        self.send_live(now_ms, true, CMD_LIVE, &[SUB_ERASE, hi, lo])
    }

    /// RECORD: `on` 0 / 1, 255 reads.
    pub fn record(&mut self, now_ms: u32, on: u8) -> Option<Vec<u8>> {
        let ok = self.record_ok && (on <= 1 || on == 255);
        self.send_live(now_ms, ok, CMD_RECORD, &[on])
    }

    /// LOOP: `len` steps from `start` (`len` 0 clears the loop).
    pub fn loop_steps(&mut self, now_ms: u32, start: u8, len: u8) -> Option<Vec<u8>> {
        let ok = self.loop_ok
            && start < STEPS_MAX_U8
            && len <= STEPS_MAX_U8
            && (len == 0 || u16::from(start) + u16::from(len) <= u16::from(STEPS_MAX_U8));
        self.send_live(now_ms, ok, CMD_LOOP, &[start, len])
    }

    /// LENGTH: the pattern's (`LENGTH_ALL`) or a track's length, 1..128.
    pub fn length(&mut self, now_ms: u32, track: u8, steps: u8) -> Option<Vec<u8>> {
        let ok = self.length_ok
            && (track <= LAST_TRACK || track == LENGTH_ALL)
            && (1..=STEPS_MAX_U8).contains(&steps);
        self.send_live(now_ms, ok, CMD_LENGTH, &[track, steps])
    }

    /// PATTERNS: a bank 0..7 or `BANK_PLAYING`.
    pub fn patterns_read(&mut self, now_ms: u32, bank: u8) -> Option<Vec<u8>> {
        let ok = self.patterns_ok && (usize::from(bank) < BANKS || bank == BANK_PLAYING);
        self.send_live(now_ms, ok, CMD_PATTERNS, &[bank])
    }

    /// PATTERN: `pattern` 0..127, `how` cue, jump or read (a read sends 0).
    pub fn pattern(&mut self, now_ms: u32, pattern: u8, how: u8) -> Option<Vec<u8>> {
        let ok = self.pattern_ok
            && usize::from(pattern) < PATTERNS
            && (how <= PATTERN_JUMP || how == PATTERN_READ);
        let p = if how == PATTERN_READ { 0 } else { pattern };
        self.send_live(now_ms, ok, CMD_PATTERN, &[p, how])
    }

    /// TRANSPORT: `op` stop, play, pause or read.
    pub fn transport(&mut self, now_ms: u32, op: u8) -> Option<Vec<u8>> {
        let ok = self.transport_ok && (op <= TR_PAUSE || op == TR_READ);
        self.send_live(now_ms, ok, CMD_TRANSPORT, &[op])
    }

    /// One TRANSPORT read right after live control comes up. Once a
    /// connection.
    pub fn probe_transport(&mut self, now_ms: u32) -> Option<Vec<u8>> {
        if self.transport_probed {
            return None;
        }
        let msg = self.transport(now_ms, TR_READ)?;
        self.transport_probed = true;
        Some(msg)
    }

    /// CHAIN SET: 2..64 patterns, each 0..127.
    pub fn chain_set(&mut self, now_ms: u32, patterns: &[u8]) -> Option<Vec<u8>> {
        let ok = self.chain_ok
            && (CHAIN_MIN..=CHAIN_MAX).contains(&patterns.len())
            && patterns.iter().all(|&p| usize::from(p) < PATTERNS);
        let n = u8::try_from(patterns.len()).ok()?;
        let mut args = Vec::with_capacity(2 + patterns.len());
        args.extend_from_slice(&[CHAIN_SET, n]);
        args.extend_from_slice(patterns);
        self.send_live(now_ms, ok, CMD_CHAIN, &args)
    }

    pub fn chain_clear(&mut self, now_ms: u32) -> Option<Vec<u8>> {
        self.send_live(now_ms, self.chain_ok, CMD_CHAIN, &[CHAIN_CLEAR])
    }

    /// CHAIN READ from the chain's pattern `first` (0..63).
    pub fn chain_read(&mut self, now_ms: u32, first: u8) -> Option<Vec<u8>> {
        let ok = self.chain_ok && usize::from(first) < CHAIN_MAX;
        self.send_live(now_ms, ok, CMD_CHAIN, &[CHAIN_READ, first])
    }

    /// MESSAGE has not been refused.
    #[must_use]
    pub fn can_message(&self) -> bool {
        self.is_live() && self.msg_ok
    }

    /// MESSAGE: 1..20 printable ASCII characters (0x20..0x7e) shown
    /// `tenths` x 100 ms (0: the Digitone's default).
    pub fn message(&mut self, now_ms: u32, text: &str, tenths: u8) -> Option<Vec<u8>> {
        let ok = self.msg_ok
            && !text.is_empty()
            && text.len() <= MSG_MAX
            && text.bytes().all(|b| (0x20..=0x7E).contains(&b));
        let mut args = Vec::with_capacity(1 + text.len());
        args.push(tenths);
        args.extend_from_slice(text.as_bytes());
        self.send_live(now_ms, ok, CMD_MESSAGE, &args)
    }
}
