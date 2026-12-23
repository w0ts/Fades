//! The Digitone's readings, and the presses that write mute, solo and the
//! faders.

use crate::live::types::{self, TRACKS};

use super::views::{set_value, value};
use super::{
    COLUMNS, HOLD_MS, Held, MUTE_SOLO_ROWS, Mixer, OVERVIEW_MUTE_ROW, PAD_ROWS, View, Write,
    msc_group, row_from_top,
};

impl Mixer {
    /// The Digitone's MIXER answer. Within `HOLD_MS` of a press it is not
    /// taken (the fader would jump back and forth); the next one is. A
    /// sliding fader keeps showing the slide unless the reading left the
    /// path it travelled: then the slide ends.
    pub fn on_mixer(&mut self, m: &types::Mixer, now_ms: u32) {
        if self.have
            && self
                .held
                .is_some_and(|at| now_ms.wrapping_sub(at) < HOLD_MS)
        {
            return;
        }
        self.held = None;
        self.m = *m;
        self.have = true;
        self.masks = true;
        for slot in &mut self.slide {
            let Some(sl) = *slot else { continue };
            let Some(param) = sl.view.param() else {
                continue;
            };
            let track = &mut self.m.t[usize::from(sl.track)];
            let r = u16::from(value(*track, param));
            let lo = u16::from(sl.from.min(sl.sent));
            let hi = u16::from(sl.from.max(sl.sent));
            if r + 1 < lo || r > hi + 1 {
                *slot = None;
            } else {
                set_value(track, param, sl.sent);
            }
        }
    }

    /// The mute and solo masks alone (bit t = track t), from a unit that
    /// says them itself; no hold, the faders are not touched.
    pub fn set_masks(&mut self, mute: u32, solo: u32) {
        self.held = None;
        self.m.mute = mute;
        self.m.solo = solo;
        self.masks = true;
    }

    /// The track's mute as last known.
    pub fn muted(&self, track: u8) -> bool {
        self.masks && track < 32 && (self.m.mute >> track) & 1 != 0
    }

    /// The mute mask as last known (0 before the masks).
    pub fn mute_mask(&self) -> u32 {
        if self.masks { self.m.mute } else { 0 }
    }

    /// The track's solo as last known.
    pub fn soloed(&self, track: u8) -> bool {
        self.masks && track < 32 && (self.m.solo >> track) & 1 != 0
    }

    /// The solo mask as last known (0 before the masks): read only, the
    /// Digitone's own panel sets it.
    pub fn solo_mask(&self) -> u32 {
        if self.masks { self.m.solo } else { 0 }
    }

    /// One track's mute toggled from a button: the whole new mask, the
    /// local copy changed at once. `None` while the masks are not known
    /// (the whole mask would clobber the others) or past the last track.
    pub fn toggle(&mut self, track: u8, now_ms: u32) -> Option<Write> {
        if !self.masks || usize::from(track) >= TRACKS {
            return None;
        }
        let w = self.toggle_mute(track);
        self.held = Some(now_ms);
        Some(w)
    }

    /// A pad (x 0..7, y 0..7 from the bottom) pressed. Mute pads toggle
    /// their track: the write, the local copy changed at once. A fader pad
    /// is only held: `None`, the write comes at its release. `None` too
    /// before the Digitone's first answer, and for an overview pad that
    /// opens a view (`open`), a cue pad (`cue_press`) and a solo pad: it
    /// cues or does nothing (`solo_cue_press`), it never solos.
    pub fn press(&mut self, x: u8, y: u8, now_ms: u32) -> Option<Write> {
        if !self.have || x >= COLUMNS || y >= PAD_ROWS {
            return None;
        }
        let track = self.pad_track(x, y);
        let w = match self.view {
            View::Overview => {
                let r = row_from_top(y);
                if r != OVERVIEW_MUTE_ROW {
                    return None; // (the solo row: solo_cue_press)
                }
                self.toggle_mute(track)
            }
            v if v.is_mute_solo() => {
                if y >= MUTE_SOLO_ROWS || msc_group(y) != 0 {
                    return None;
                }
                self.toggle_mute(track)
            }
            view => {
                self.hold[usize::from(x)] = Some(Held {
                    y,
                    track,
                    view,
                    ms: now_ms,
                });
                return None;
            }
        };
        self.held = Some(now_ms);
        Some(w)
    }

    /// The mute of a track toggled: the whole new mask.
    fn toggle_mute(&mut self, track: u8) -> Write {
        self.m.mute ^= 1 << track;
        Write::Mask {
            mask: self.m.mute as u16,
        }
    }
}
