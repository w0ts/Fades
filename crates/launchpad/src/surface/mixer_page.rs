//! The mixer page's pads, Mute (scene 6) and the grid speed (scene 3).
//! Solo is never written: scene 7 is the cue (`super::cue`), the mixer's
//! solo pads cue or do nothing; a solo set on the Digitone's own panel is
//! said once (SOLO ON THE DN2) and shown blue on those pads.

use super::{GRID_16, GRID_NAMES, Mode, Surface, byte};
use crate::act::{Act, ActKind};
use crate::live::types;
use crate::lpx::frame::Ev;
use crate::mixer::SoloPad;

impl Surface {
    /// A pad of the mixer: mute writes at the press, a solo pad cues; a fader pad
    /// is held and its release starts the slow fader. An overview row
    /// opens its view. Without live control it says why, without the
    /// Digitone's mixer writes MIXER READ ONLY.
    pub(super) fn mixer_pad(&mut self, ev: Ev, out: &mut Vec<Act>) {
        if ev.value == 0 {
            if !self.is_live() || !self.mix_writes {
                return;
            }
            if let Some(w) = self.mix.release(ev.col, ev.row, self.now_ms) {
                out.push(w.act());
            }
            return;
        }
        if self.mix.open(ev.row) {
            self.say(self.mix.view().name());
            return;
        }
        if let Some(w) = self.mix.cue_press(ev.col, ev.row, self.now_ms) {
            let t = self.mix.pad_track(ev.col, ev.row);
            let un = if self.mix.cued(t) { "" } else { "UN" };
            self.say(&format!("{un}CUE TRACK {}", u32::from(t) + 1));
            out.push(w.act());
            return;
        }
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        match self.mix.solo_cue_press(ev.col, ev.row, self.now_ms) {
            Some(SoloPad::Cue(w)) => {
                self.say_cue(self.mix.pad_track(ev.col, ev.row)); // a solo pad cues
                out.push(w.act());
                return;
            }
            Some(SoloPad::NotReady) => {
                self.say("CUE NOT READY"); // never a solo
                return;
            }
            None => {}
        }
        if !self.mix_writes {
            if self.why_due() {
                self.say("MIXER READ ONLY");
            }
            return;
        }
        if let Some(w) = self.mix.press(ev.col, ev.row, self.now_ms) {
            out.push(w.act());
        }
    }

    /// Track `t`'s mute toggled: the whole new mask goes out; says what it
    /// did. Without the masks the Digitone last said nothing is written
    /// (the whole mask would clobber the other tracks').
    pub(super) fn mask_toggle(&mut self, t: u8, out: &mut Vec<Act>) {
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        if !self.mix_writes {
            if self.why_due() {
                self.say("MIXER READ ONLY");
            }
            return;
        }
        let Some(w) = self.mix.toggle(t, self.now_ms) else {
            if self.why_due() {
                self.say("DN2 NOT READY");
            }
            return;
        };
        let un = if self.mix.muted(t) { "" } else { "UN" };
        self.say(&format!("{un}MUTE TRACK {}", u32::from(t) + 1));
        out.push(w.act());
    }

    /// Grid speed: the current track's division to the next of 1/4 1/8
    /// 1/16 1/32, round; one that is none of them goes to 1/16.
    pub(super) fn grid_button(&mut self, out: &mut Vec<Act>) {
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        let next = match self.grid.value {
            v if usize::from(v) < GRID_NAMES.len() => (v + 1) % byte(GRID_NAMES.len()),
            _ => GRID_16,
        };
        self.grid.value = next;
        self.grid.track = self.notes.track;
        self.grid.flash = Some(self.now_ms);
        let name = GRID_NAMES[usize::from(next)];
        let all = if self.grid.all { " ALL" } else { "" };
        self.say(&format!("GRID {name}{all}"));
        out.push(Act::new(ActKind::Grid, self.notes.track, next));
    }

    /// The mute and solo masks, from a unit that says them itself (no
    /// MIXER read is then needed for Mute and Solo).
    pub fn set_masks(&mut self, mute: u32, solo: u32) {
        self.masks_own = true;
        self.mix.set_masks(mute, solo);
    }

    /// The current track's division (`GRID_4` .. `GRID_32`; anything else
    /// is `GRID_OTHER`).
    pub fn set_grid(&mut self, grid: u8) {
        self.grid.value = if usize::from(grid) < GRID_NAMES.len() {
            grid
        } else {
            super::GRID_OTHER
        };
    }

    /// The Digitone has GRID SPEED: else scene 3 is dark and does nothing.
    pub fn set_grid_ok(&mut self, ok: bool) {
        self.grid.ok = ok;
    }

    /// GRID SPEED's answer for `track`; `mode` 0: one speed for the whole
    /// pattern. An answer for a track the pads have left is dropped.
    pub fn on_grid(&mut self, track: u8, grid: u8, mode: u8) {
        if track != self.notes.track {
            return;
        }
        self.set_grid(grid);
        self.grid.all = mode == 0;
        self.grid.have = true;
        self.grid.track = track;
        self.grid.req = track;
    }

    /// The track whose division to read now: once after a track change,
    /// while the speed is per track.
    pub fn grid_due(&mut self) -> Option<u8> {
        let g = &self.grid;
        let t = self.notes.track;
        if !g.ok || !g.have || g.all || !self.is_live() || t == g.track || t == g.req {
            return None;
        }
        self.grid.req = t;
        Some(t)
    }

    /// The masks are to be read (MIXER) for Mute and Solo: Note and the
    /// step modes, live, from a unit that does not say them itself.
    pub fn masks_wanted(&self) -> bool {
        !self.masks_own && self.is_live() && matches!(self.mode, Mode::Note | Mode::Step)
    }

    /// The mixer page shows, live: MIXER is to be read.
    pub fn mixer_wanted(&self) -> bool {
        self.mode == Mode::Mixer && self.is_live()
    }

    /// The Digitone's MIXER answer. A solo bit that was not there (set on
    /// the Digitone's own panel: the Launchpad never solos it) is said
    /// once, SOLO ON THE DN2.
    pub fn on_mixer(&mut self, m: &types::Mixer) {
        self.mix.on_mixer(m, self.now_ms);
        let solo = self.mix.solo_mask();
        if solo & !self.solo_seen != 0 {
            self.say("SOLO ON THE DN2");
        }
        self.solo_seen = solo;
    }

    /// The Digitone takes mixer writes (else MIXER READ ONLY).
    pub fn set_mixer_writes(&mut self, ok: bool) {
        self.mix_writes = ok;
    }
}
