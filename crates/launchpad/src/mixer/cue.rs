//! The track cue: a tap pair on a cue pad toggles a track's cue; local,
//! until the Digitone says it has its own. Several tracks may be cued (a
//! Digitone that refuses several: one at a time). With the Digitone's cue
//! the solo pads cue too, at one press; without it they do nothing. They
//! never solo: solo is dropped from the Digitone's live control (the User,
//! 2026-12-22: the pads fell back to solo while its cue was lost, were
//! pressed as cue, and the soloed tracks silenced all the others).

use crate::live::types::{CUE_DIM, CUE_OFF, TRACKS};

use super::{
    COLUMNS, CUE_HOLD_MS, CUE_ROW, CUE_TAP_MS, CueWidth, MUTE_SOLO_ROWS, Mixer, OVERVIEW_SOLO_ROW,
    PAD_ROWS, SoloPad, View, Write, msc_group, row_from_top,
};

impl Mixer {
    /// A cue pad (the overview's bottom row, or the two cue rows of the
    /// mute / solo / cue screen) pressed. The same pad pressed again
    /// within `CUE_TAP_MS` of its last press toggles that track's cue: the
    /// whole new cue mask. The first tap is only remembered: `None`;
    /// `None` too for any other pad.
    pub fn cue_press(&mut self, x: u8, y: u8, now_ms: u32) -> Option<Write> {
        let overview_row = self.view == View::Overview && y == CUE_ROW;
        let screen_row = self.view.is_mute_solo() && y < MUTE_SOLO_ROWS && msc_group(y) == 2;
        if x >= COLUMNS || !(overview_row || screen_row) {
            return None;
        }
        let track = self.pad_track(x, y);
        match self.cue_tap {
            Some((t, at)) if t == track && now_ms.wrapping_sub(at) < CUE_TAP_MS => {}
            _ => {
                self.cue_tap = Some((track, now_ms));
                return None;
            }
        }
        self.cue_tap = None; // a third tap starts afresh
        self.cue_toggle(track, now_ms)
    }

    /// Track `track`'s cue toggled (a cue pad's tap pair, a solo pad that
    /// cues, scene 7 held + a track pad): the whole new cue mask. Several
    /// tracks may be cued; a Digitone that cues one at a time gets the
    /// track alone (or nothing, when it was the cued one). The mode stays
    /// the Digitone's while tracks are added. `None` past the last track.
    pub fn cue_toggle(&mut self, track: u8, now_ms: u32) -> Option<Write> {
        if usize::from(track) >= TRACKS {
            return None;
        }
        if self.cue_unit && self.cue_width == CueWidth::One {
            self.cue = if self.cued(track) { 0 } else { 1 << track };
        } else {
            self.cue ^= 1 << track;
        }
        let mode = match (self.cue != 0, self.cue_unit) {
            (false, _) => CUE_OFF,
            (true, true) if self.cue_mode != CUE_OFF => self.cue_mode,
            (true, _) => CUE_DIM,
        };
        if self.cue_unit {
            self.cue_mode = mode;
            self.cue_held = Some(now_ms);
        }
        Some(Write::Cue {
            mask: self.cue,
            mode,
        })
    }

    /// A solo pad (the overview's solo row, the mute / solo / cue screen's
    /// solo rows) pressed: with the Digitone's track cue one press toggles
    /// that track's cue (`SoloPad::Cue`); without it nothing is written
    /// (`SoloPad::NotReady`). Never a solo. `None` for any other pad.
    pub fn solo_cue_press(&mut self, x: u8, y: u8, now_ms: u32) -> Option<SoloPad> {
        let overview_row =
            self.view == View::Overview && y < PAD_ROWS && row_from_top(y) == OVERVIEW_SOLO_ROW;
        let screen_row = self.view.is_mute_solo() && y < MUTE_SOLO_ROWS && msc_group(y) == 1;
        if x >= COLUMNS || !(overview_row || screen_row) {
            return None;
        }
        if !self.cue_unit {
            return Some(SoloPad::NotReady);
        }
        self.cue_toggle(self.pad_track(x, y), now_ms)
            .map(SoloPad::Cue)
    }

    /// The Digitone refused a cue of several tracks (`single`): one track
    /// at a time from then on.
    pub fn set_cue_single(&mut self, single: bool) {
        self.cue_width = if single {
            CueWidth::One
        } else {
            CueWidth::Several
        };
    }

    /// The Digitone cues one track at a time.
    pub fn cue_single(&self) -> bool {
        self.cue_width == CueWidth::One
    }

    /// The Digitone has the track cue: the solo pads cue.
    pub fn cue_unit(&self) -> bool {
        self.cue_unit
    }

    /// The Digitone's track cue (a status, or CUE SET's answer: `ack`):
    /// mode 0 off, 1 dim, 2 bright, the cued tracks' bits. From then on the
    /// pads show the Digitone's, and the solo pads cue. A
    /// status within `CUE_HOLD_MS` of a press is older than the press: not
    /// taken.
    pub fn set_cue_unit(&mut self, mode: u8, mask: u16, now_ms: u32, ack: bool) {
        if !self.cue_unit {
            self.cue_unit = true;
            self.cue_held = None;
        }
        if !ack
            && self
                .cue_held
                .is_some_and(|at| now_ms.wrapping_sub(at) < CUE_HOLD_MS)
        {
            return;
        }
        self.cue_held = None;
        self.cue = mask;
        self.cue_mode = mode;
    }

    /// The Digitone has no track cue (an older build): local again.
    pub fn cue_unit_off(&mut self) {
        self.cue_unit = false;
    }

    /// The track's cue as last known.
    pub fn cued(&self, track: u8) -> bool {
        usize::from(track) < TRACKS && (self.cue >> track) & 1 != 0
    }

    /// The cued tracks (bit t = track t).
    pub fn cue_mask(&self) -> u16 {
        self.cue
    }

    /// The Digitone's cue mode as last known (0 off, 1 dim, 2 bright).
    pub fn cue_mode(&self) -> u8 {
        self.cue_mode
    }
}
