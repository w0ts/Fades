//! What the mixer's pads and scene buttons show.

use crate::lpx::frame::Frame;

use super::views::{
    HOLD_COLOUR, cue_colour, mute_solo_colour, pan_lit, scene_colour, solo_cue_colour, steps,
    value, volume_lit,
};
use super::{
    COLUMNS, CUE_ROW, HOLD_STEP_MS, HOLD_STEPS, MUTE_SOLO_ROWS, Mixer, OVERVIEW_LAST_VALUE_ROW,
    OVERVIEW_MUTE_ROW, OVERVIEW_SOLO_ROW, PAD_ROWS, View, msc_group, mute_solo_track, row_from_top,
};

impl Mixer {
    /// The 64 pads' colours, a held fader pad in its hold colour at
    /// `now_ms`; dark before the Digitone's first answer.
    pub fn frame(&self, now_ms: u32, f: &mut Frame) {
        for x in 0..COLUMNS {
            for y in 0..PAD_ROWS {
                f.pad(usize::from(x), usize::from(y)).color = if self.have {
                    self.pad_colour(x, y, now_ms)
                } else {
                    0
                };
            }
        }
    }

    /// Scene button `idx`'s colour: a view button its fader's colour while
    /// its view is shown, its third otherwise; mute, solo and cue bright
    /// while their screen is shown; 0 for a button with no job.
    pub fn scene_colour(&self, idx: u8) -> u8 {
        if View::from_scene(idx) == Some(View::Solo) {
            return solo_cue_colour(self.view.is_mute_solo()); // its pads cue (never solo)
        }
        scene_colour(self.view, idx)
    }

    fn pad_colour(&self, x: u8, y: u8, now_ms: u32) -> u8 {
        if self.view.is_mute_solo() {
            return self.mute_solo_pad(x, y);
        }
        let track = self.bank * COLUMNS + x;
        if self.view == View::Overview {
            return self.overview_pad(track, y);
        }
        if let Some(h) = self.hold[usize::from(x)]
            && h.track == track
            && h.view == self.view
            && h.y == y
        {
            let step = now_ms.wrapping_sub(h.ms) / HOLD_STEP_MS;
            return HOLD_COLOUR[step.min(HOLD_STEPS - 1) as usize];
        }
        let Some(param) = self.view.param() else {
            return 0;
        };
        let v = value(self.m.t[usize::from(track)], param);
        let lit = if self.view == View::Pan {
            pan_lit(v, y)
        } else {
            volume_lit(steps(self.view), v, y)
        };
        if lit {
            self.view.colour()
        } else {
            self.view.colour_dim()
        }
    }

    fn mute_solo_pad(&self, x: u8, y: u8) -> u8 {
        if y >= MUTE_SOLO_ROWS {
            return 0;
        }
        let track = mute_solo_track(x, y);
        match msc_group(y) {
            0 => mute_solo_colour(self.muted_bit(track), false),
            1 => self.solo_pad(track),
            _ => cue_colour(self.cued(track)),
        }
    }

    fn overview_pad(&self, track: u8, y: u8) -> u8 {
        let r = row_from_top(y);
        if r <= OVERVIEW_LAST_VALUE_ROW {
            return View::from_scene(r).map_or(0, View::colour);
        }
        if y == CUE_ROW {
            return cue_colour(self.cued(track));
        }
        match r {
            OVERVIEW_MUTE_ROW => mute_solo_colour(self.muted_bit(track), false),
            OVERVIEW_SOLO_ROW => self.solo_pad(track),
            _ => 0,
        }
    }

    /// A solo pad: it cues, never solos. Purple with the Digitone's cue
    /// (full when cued), dark without it; a track soloed on the Digitone's
    /// own panel blue, read only, unless cued.
    fn solo_pad(&self, track: u8) -> u8 {
        if self.cue_unit && self.cued(track) {
            return solo_cue_colour(true);
        }
        if self.soloed_bit(track) {
            return mute_solo_colour(true, true);
        }
        if self.cue_unit {
            return solo_cue_colour(false);
        }
        0
    }

    fn muted_bit(&self, track: u8) -> bool {
        (self.m.mute >> track) & 1 != 0
    }

    fn soloed_bit(&self, track: u8) -> bool {
        (self.m.solo >> track) & 1 != 0
    }
}
