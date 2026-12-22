//! The 64 pads' lights.

use super::{
    BLOCK, COLOR_CHORD, COLOR_CUED, COLOR_HEAD, COLOR_MUTED, COLOR_MUTED_CURRENT, COLOR_OFF,
    COLOR_ON, COLOR_PAGE_LOOP, COLOR_PAGE_ON, COLOR_PAGE_PLAY, COLOR_PLAYHEAD, COLOR_PLAYHEAD_NOTE,
    COLOR_SECTION, COLOR_TRACK_CURRENT, COLOR_TRACK_IDLE, COLOR_TRACK_PLAYING, Ctx, HEAD_MS, Kind,
    LOOP_PAD_X, QUAD, REFUSE_MS, STALE_MS, STEP_ROWS_FROM, Steps, byte,
};
use crate::act::played;
use crate::live::types::PAGE_STEPS;
use crate::lpx::frame::Frame;
use crate::note::color;

impl Steps {
    /// The 64 pads of the mode (`Frame::pad`); the other lights are left.
    pub fn frame(&self, c: &Ctx, f: &mut Frame) {
        for y in 0..8 {
            for x in 0..8 {
                let col = if y >= STEP_ROWS_FROM {
                    self.step_colour(c, (7 - y) * 8 + x)
                } else if x < QUAD {
                    self.quadrant_colour(c, x, y)
                } else {
                    self.loop_colour(c, (QUAD - 1 - y) * QUAD + (x - LOOP_PAD_X))
                };
                f.pad(x, y).color = col;
            }
        }
    }

    fn step_colour(&self, c: &Ctx, k: usize) -> u8 {
        let step = self.view() + k;
        let page = step / PAGE_STEPS;
        if !self.shown(step) || page >= usize::from(self.pages_known) {
            return 0;
        }
        let Some(p) = self.pg[page % super::SLOTS]
            .as_ref()
            .filter(|p| usize::from(p.page) == page)
        else {
            return 0;
        };
        if p.track != c.notes.track && c.now_ms.wrapping_sub(self.pages_ms) >= STALE_MS {
            return 0;
        }
        let st = &p.step[step % PAGE_STEPS];
        if self.hold.is_some_and(|h| h.k == k) {
            return COLOR_HEAD;
        }
        if let Some(ph) = self.playhead(c.now_ms) {
            if step == ph {
                return if st.trig != 0 && st.muted == 0 {
                    COLOR_PLAYHEAD_NOTE
                } else {
                    COLOR_PLAYHEAD
                };
            }
        } else if self.head.is_some_and(|h| {
            h.track == c.notes.track
                && usize::from(h.step) == step
                && c.now_ms.wrapping_sub(h.ms) < HEAD_MS
        }) {
            return COLOR_HEAD;
        }
        match (st.trig != 0, st.muted != 0) {
            (false, _) => COLOR_OFF,
            (true, true) => COLOR_MUTED,
            (true, false) => COLOR_ON,
        }
    }

    fn quadrant_colour(&self, c: &Ctx, x: usize, y: usize) -> u8 {
        if self.kind == Kind::Drum {
            self.track_colour(c, byte((QUAD - 1 - y) * QUAD + x))
        } else {
            self.key_colour(c, y * QUAD + x)
        }
    }

    /// A drum track pad: muted, down or playing, current, idle.
    fn track_colour(&self, c: &Ctx, track: u8) -> u8 {
        let current = track == c.notes.track;
        if (c.cue >> track) & 1 != 0 {
            COLOR_CUED
        } else if (c.mute >> track) & 1 != 0 {
            if current {
                COLOR_MUTED_CURRENT
            } else {
                COLOR_MUTED
            }
        } else if self.track_held & (1 << track) != 0 || played(c.recent, c.now_ms, track, None) {
            COLOR_TRACK_PLAYING
        } else if current {
            COLOR_TRACK_CURRENT
        } else {
            COLOR_TRACK_IDLE
        }
    }

    /// A melodic key: in the held step's chord, down or playing, picked,
    /// else its place in the scale.
    fn key_colour(&self, c: &Ctx, key: usize) -> u8 {
        let pad = c.notes.key(c.scale, byte(key));
        let Some(note) = pad.note else {
            return 0;
        };
        if self.chord_lit(c, note) {
            COLOR_CHORD
        } else if self.key_note[key].is_some()
            || played(c.recent, c.now_ms, c.notes.track, Some(note))
        {
            COLOR_TRACK_PLAYING
        } else if self.note == Some(note) {
            COLOR_HEAD
        } else {
            color(&pad, false)
        }
    }

    /// A loop pad: WHITE for a block of the active section, every other
    /// dark; a refused range flashes RED. Paged view: the pages in the view
    /// GREEN, the others green at a third, the block with the playhead PURPLE.
    fn loop_colour(&self, c: &Ctx, i: usize) -> u8 {
        if i >= self.reach_blocks(c) {
            return 0;
        }
        if self
            .refuse
            .is_some_and(|r| (i == r.a || i == r.b) && c.now_ms.wrapping_sub(r.ms) < REFUSE_MS)
        {
            return COLOR_TRACK_PLAYING;
        }
        if i >= self.clip_blocks() {
            return 0;
        }
        let len = self.pattern_len();
        let (lo, n) = self.loop_range(len);
        let first = i * BLOCK;
        let inside = first < lo + n && first + BLOCK > lo;
        if !self.paged {
            return if inside { COLOR_SECTION } else { 0 };
        }
        if self.loop_is_set(len) && !inside {
            return 0;
        }
        if self.playhead(c.now_ms).is_some_and(|ph| ph / BLOCK == i) {
            return COLOR_PAGE_PLAY;
        }
        let fp = usize::from(self.first_page);
        if i / 2 == fp || i / 2 == fp + 1 {
            COLOR_PAGE_ON
        } else {
            COLOR_PAGE_LOOP
        }
    }
}
