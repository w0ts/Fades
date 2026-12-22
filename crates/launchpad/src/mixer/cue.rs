//! The track cue: a tap pair on a cue pad toggles a track's cue; local,
//! until the Digitone says it has its own (one track at a time).

use crate::live::types::TRACKS;

use super::{
    COLUMNS, CUE_HOLD_MS, CUE_ROW, CUE_TAP_MS, MUTE_SOLO_ROWS, Mixer, View, Write, msc_group,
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
        if self.cue_unit {
            self.cue = if self.cued(track) { 0 } else { 1 << track };
            self.cue_mode = u8::from(self.cue != 0);
            self.cue_held = Some(now_ms);
        } else {
            self.cue ^= 1 << track;
        }
        Some(Write::Cue {
            mask: self.cue,
            mode: u8::from(self.cue != 0),
        })
    }

    /// The Digitone's track cue (a status, or CUE SET's answer: `ack`):
    /// mode 0 off, 1 dim, 2 bright, the one cued track's bit. From then on
    /// a cue is one track at a time, and the pads show the Digitone's. A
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
