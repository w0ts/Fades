//! What the Digitone says that is not one page's: live control, its
//! scale, its active track, whether it is there at all.

use super::{Dn2Scale, Mode, SCALES_PER_PAGE, Surface, byte, within};
use super::{FOLLOW_HOLD_MS, note_mode::TRACKS};
use crate::live::types::State;
use crate::scales;

impl Surface {
    /// Where live control stands; `play_ok` the Digitone takes PLAY,
    /// `read_ok` its active track can be read (FOLLOW).
    pub fn set_live(&mut self, state: State, play_ok: bool, read_ok: bool) {
        let was_live = self.is_live();
        let live = state == State::Live;
        self.live = state;
        if live && !was_live && self.mode == Mode::Session {
            self.sess.open();
        }
        if !live && was_live {
            self.sess.forget();
            self.tr.lost();
        }
        if !live {
            self.grid.have = false;
            self.grid.req = self.notes.track;
            self.dn2_scale = None;
        }
        self.play_ok = play_ok;
        self.push = live;
        self.can_play = live && play_ok;
        self.read_ok = read_ok;
    }

    /// The Digitone is there: without it everything is dark.
    pub fn set_dn2(&mut self, present: bool) {
        self.dn2_present = present;
    }

    /// The Digitone's scale (0..35) and root (0..11, `None` not said): a
    /// change is taken, no message (its own screen says it).
    pub fn on_dn2_scale(&mut self, idx: usize, root: Option<u8>) {
        let Some(s) = scales::get(idx) else {
            return;
        };
        let first = self.dn2_scale.is_none();
        let root = root.filter(|&r| r < 12);
        if first || self.dn2_scale.is_some_and(|d| d.idx != idx) {
            self.scale = s;
            self.scale_page = byte(idx / SCALES_PER_PAGE);
        }
        let old_root = self.dn2_scale.and_then(|d| d.root);
        if let Some(r) = root
            && (first || old_root != Some(r))
        {
            self.notes.key = r;
        }
        self.dn2_scale = Some(Dn2Scale { idx, root });
    }

    /// FOLLOW runs: the host reads the Digitone's active track.
    pub fn following(&self) -> bool {
        self.follow && self.is_live() && self.read_ok
    }

    /// The Digitone's active track: with FOLLOW on it becomes the current
    /// one, unless the Launchpad chose one a moment ago.
    pub fn on_active_track(&mut self, track: u8) {
        if !self.follow || track >= TRACKS || track == self.notes.track {
            return;
        }
        if within(self.now_ms, self.hold_ms, FOLLOW_HOLD_MS) {
            return;
        }
        self.notes.track = track;
        self.show_track();
    }
}
