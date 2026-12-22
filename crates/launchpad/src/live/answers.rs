//! The answers' data, read into the shared types, and the `take_*` that
//! give each answer once. A damaged answer (short, a value out of range) is
//! not taken.

use fades_dn2::wishes::frame::Reply;

use super::client::{CueMulti, Live, Lpcmd};
use super::replies::SCALE_PROTO_ROOT;
use super::status::{u16be, u32be};
use super::types::{
    CHAIN_MAX, CHORD_NOTES, Chain, Grid, MixTrack, Mixer, NO_PATTERN, PAGE_STEPS, PATTERNS, Page,
    Pattern, Patterns, SCALES, STEPS_MAX, Scale, Step, StepNotes, TRACKS,
};

/// SCALE's header: track, scale, per track, names, first, n.
const SCALE_HEAD: usize = 6;
/// MIXER: 10 bytes, then 16 tracks of 6.
const MIXER_HEAD: usize = 10;
const MIXER_TRACK_BYTES: usize = 6;
const MIXER_BYTES: usize = MIXER_HEAD + TRACKS * MIXER_TRACK_BYTES;
/// STEPS: 8 bytes, then 16 steps of 6; the loop mask after them, then the
/// loop in steps (107 bytes in all).
const STEPS_HEAD: usize = 8;
const STEPS_STEP_BYTES: usize = 6;
const STEPS_BYTES: usize = STEPS_HEAD + PAGE_STEPS * STEPS_STEP_BYTES;
const STEPS_LOOP_BYTES: usize = STEPS_BYTES + 3;
/// CHAIN: mode, u16 count, u16 position, first, k.
const CHAIN_HEAD: usize = 7;

impl Live {
    pub(super) fn take_scale_reply(&mut self, r: &Reply) {
        let d = &r.data;
        if d.len() < SCALE_HEAD || usize::from(d[1]) >= SCALES {
            return;
        }
        let rooted = self.st.valid != 0 && self.st.proto >= SCALE_PROTO_ROOT;
        let root = (rooted && d.len() >= SCALE_HEAD + 2 && d[SCALE_HEAD] < 12)
            .then(|| (d[SCALE_HEAD], d[SCALE_HEAD + 1]));
        self.sc = Scale {
            track: d[0],
            index: d[1],
            per_track: d[2],
            has_root: u8::from(root.is_some()),
            root: root.map_or(0, |r| r.0),
            key_mode: root.map_or(0, |r| r.1),
        };
        self.scale_fresh = true;
    }

    /// SCALE SET's answer: `u8 track, u8 scale, u8 root` (the per-track
    /// flag and key mode stay as the last read said).
    pub(super) fn take_scale_set_reply(&mut self, r: &Reply) {
        let d = &r.data;
        if d.len() < 3 || usize::from(d[1]) >= SCALES {
            return;
        }
        let s = &mut self.sc;
        s.track = d[0];
        s.index = d[1];
        s.has_root = u8::from(d[2] < 12);
        s.root = if d[2] < 12 { d[2] } else { 0 };
        self.scale_fresh = true;
    }

    pub(super) fn take_mixer_reply(&mut self, r: &Reply) {
        let d = &r.data;
        if d.len() < MIXER_BYTES || d[8] > 15 || usize::from(d[9]) != TRACKS {
            return;
        }
        let mut m = Mixer {
            mute: u32be(d),
            solo: u32be(&d[4..]),
            active: d[8],
            ..Mixer::default()
        };
        for (t, s) in m.t.iter_mut().zip(
            d[MIXER_HEAD..MIXER_BYTES]
                .as_chunks::<MIXER_TRACK_BYTES>()
                .0,
        ) {
            *t = MixTrack {
                vol: s[0],
                pan: s[1],
                del: s[2],
                rev: s[3],
                chr: s[4],
                level: s[5],
            };
        }
        self.mixer = Some(m);
    }

    pub(super) fn take_steps_reply(&mut self, r: &Reply) {
        let d = &r.data;
        if d.len() < STEPS_BYTES || d[0] > 15 || usize::from(d[1]) >= STEPS_MAX / PAGE_STEPS {
            return;
        }
        let looped = d.len() >= STEPS_LOOP_BYTES;
        let mut p = Page {
            track: d[0],
            page: d[1],
            pages: d[2],
            length: d[3],
            loop_mask: d.get(STEPS_BYTES).copied().unwrap_or(0), // an old build sends none
            loop_start: if looped { d[STEPS_BYTES + 1] } else { 0 },
            loop_len: if looped { d[STEPS_BYTES + 2] } else { 0 },
            ..Page::default()
        };
        for (st, s) in p
            .step
            .iter_mut()
            .zip(d[STEPS_HEAD..STEPS_BYTES].as_chunks::<STEPS_STEP_BYTES>().0)
        {
            // the u16 flags, big-endian: bit 0 the trig, bit 2 its mute
            *st = Step {
                trig: s[1] & 1,
                note: s[2],
                vel: s[3],
                len: s[4],
                notes: s[5],
                muted: (s[1] >> 2) & 1,
                ..Step::default()
            };
        }
        self.page = Some(p);
    }

    /// STEP NOTES: track, step, n, then n x {note, vel, len}.
    pub(super) fn take_step_notes_reply(&mut self, r: &Reply) {
        let d = &r.data;
        if d.len() < 3 || d[0] > 15 || d[1] > 127 || usize::from(d[2]) > CHORD_NOTES {
            return;
        }
        let n = usize::from(d[2]);
        if d.len() < 3 + 3 * n {
            return;
        }
        let mut sn = StepNotes {
            track: d[0],
            step: d[1],
            n: d[2],
            ..StepNotes::default()
        };
        for (i, e) in d[3..3 + 3 * n].as_chunks::<3>().0.iter().enumerate() {
            sn.note[i] = e[0];
            sn.vel[i] = e[1];
            sn.len[i] = e[2];
        }
        self.step_notes = Some(sn);
    }

    /// PATTERNS: `u8 bank, u8 playing, u16 mask`.
    pub(super) fn take_patterns_reply(&mut self, r: &Reply) {
        let d = &r.data;
        if d.len() < 4 || usize::from(d[0]) >= super::types::BANKS || usize::from(d[1]) >= PATTERNS
        {
            return;
        }
        self.patterns = Some(Patterns {
            bank: d[0],
            playing: d[1],
            mask: u16be(&d[2..]),
        });
    }

    /// PATTERN: `u8 playing, u8 next`, then mode, running, armed.
    pub(super) fn take_pattern_reply(&mut self, r: &Reply) {
        let d = &r.data;
        let pattern = |p: u8| usize::from(p) < PATTERNS;
        if d.len() < 2 || !pattern(d[0]) || !(pattern(d[1]) || d[1] == NO_PATTERN) {
            return;
        }
        let at = |i: usize| d.get(i).copied().unwrap_or(0);
        self.pattern = Some(Pattern {
            playing: d[0],
            next: d[1],
            mode: at(2),
            running: at(3),
            armed: at(4),
        });
    }

    /// CHAIN: `u8 mode, u16 count, u16 position, u8 first, u8 k`, k
    /// patterns.
    pub(super) fn take_chain_reply(&mut self, r: &Reply) {
        let d = &r.data;
        if d.len() < CHAIN_HEAD {
            return;
        }
        let k = usize::from(d[6]);
        if d.len() < CHAIN_HEAD + k || k > CHAIN_MAX {
            return;
        }
        let mut c = Chain {
            mode: d[0],
            count: u16be(&d[1..]),
            pos: u16be(&d[3..]),
            first: d[5],
            k: d[6],
            ..Chain::default()
        };
        for &p in &d[CHAIN_HEAD..CHAIN_HEAD + k] {
            if usize::from(p) < PATTERNS {
                c.member[usize::from(p >> 3)] |= 1 << (p & 7);
            }
        }
        self.chain = Some(c);
    }

    // ---- the takes: each answer once ----

    /// The last SCALE or SCALE SET answer.
    pub fn take_scale(&mut self) -> Option<Scale> {
        std::mem::take(&mut self.scale_fresh).then_some(self.sc)
    }

    pub fn take_mixer(&mut self) -> Option<Mixer> {
        self.mixer.take()
    }

    pub fn take_page(&mut self) -> Option<Page> {
        self.page.take()
    }

    /// The answer to the last GRID read.
    pub fn take_grid(&mut self) -> Option<Grid> {
        self.grid.take()
    }

    pub fn take_step_notes(&mut self) -> Option<StepNotes> {
        self.step_notes.take()
    }

    pub fn take_patterns(&mut self) -> Option<Patterns> {
        self.patterns.take()
    }

    pub fn take_pattern(&mut self) -> Option<Pattern> {
        self.pattern.take()
    }

    pub fn take_chain(&mut self) -> Option<Chain> {
        self.chain.take()
    }

    /// TRANSPORT's last state (`TR_STOPPED`, `TR_PLAYING`, `TR_PAUSED`).
    pub fn take_transport(&mut self) -> Option<u8> {
        self.transport.take()
    }

    /// LOOP's echo: (start, len).
    pub fn take_loop(&mut self) -> Option<(u8, u8)> {
        self.loop_echo.take()
    }

    /// LENGTH's echo: (track, steps).
    pub fn take_length(&mut self) -> Option<(u8, u8)> {
        self.length_echo.take()
    }

    /// The Digitone's active track (a TRACK read sent after the last select,
    /// or a protocol-11 status), once.
    pub fn take_active(&mut self) -> Option<u8> {
        self.active.take()
    }

    // ---- what the Digitone has (for the pages) ----

    /// The chord ops (STEP 3 / 4) have not been refused.
    #[must_use]
    pub fn chord_ok(&self) -> bool {
        self.chord_ok
    }

    #[must_use]
    pub fn notes_ok(&self) -> bool {
        self.notes_ok
    }

    #[must_use]
    pub fn mute_ok(&self) -> bool {
        self.mute_ok
    }

    #[must_use]
    pub fn grid_ok(&self) -> bool {
        self.grid_ok
    }

    /// CUE SET may carry several tracks: not known to be refused.
    #[must_use]
    pub fn cue_multi_ok(&self) -> bool {
        self.cue_multi != CueMulti::No
    }

    #[must_use]
    pub fn mix_set_ok(&self) -> bool {
        self.mix_set_ok
    }

    #[must_use]
    pub fn patterns_ok(&self) -> bool {
        self.patterns_ok
    }

    #[must_use]
    pub fn pattern_ok(&self) -> bool {
        self.pattern_ok
    }

    #[must_use]
    pub fn loop_ok(&self) -> bool {
        self.loop_ok
    }

    #[must_use]
    pub fn length_ok(&self) -> bool {
        self.length_ok
    }

    /// PLAY has not been refused.
    #[must_use]
    pub fn play_ok(&self) -> bool {
        self.play_ok
    }

    /// RECORD has not been refused.
    #[must_use]
    pub fn record_ok(&self) -> bool {
        self.record_ok
    }

    /// RECORD arms refused because grid or step recording is on.
    #[must_use]
    pub fn record_busy(&self) -> u32 {
        self.record_busy
    }

    /// TRANSPORT has not been refused.
    #[must_use]
    pub fn transport_ok(&self) -> bool {
        self.transport_ok
    }

    /// CHAIN has not been refused.
    #[must_use]
    pub fn chain_ok(&self) -> bool {
        self.chain_ok
    }

    #[must_use]
    pub fn lpcmd(&self) -> Lpcmd {
        self.lpcmd
    }

    /// Chord adds refused as a full chord (a count that grew says so).
    #[must_use]
    pub fn chord_full(&self) -> u32 {
        self.chord_full
    }

    /// STEP / STEPS / STEP MUTE answered "queue full".
    #[must_use]
    pub fn step_busy(&self) -> u32 {
        self.step_busy
    }
}
