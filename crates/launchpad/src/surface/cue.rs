//! Scene 7 as the Digitone's track cue: held, a track pad (Note mode's two
//! track rows, the drum step mode's 16 track pads) toggles that track's
//! cue; without the Digitone's cue it says CUE NOT READY and sends nothing.
//! A tap alone does nothing: solo is dropped from the Digitone's live
//! control (the User, 2026-12-22). The cue is the mixer's one cue state,
//! so the mixer's cue and solo pads show the same.

use super::Surface;
use crate::act::Act;

impl Surface {
    /// Scene 7 pressed or let go outside the mixer and the Session page:
    /// held, the track pads cue; let go, nothing more (no solo).
    pub(super) fn cue_button(&mut self, press: bool) {
        self.cue_on = press;
    }

    /// Track `t`'s cue toggled (scene 7 held + its pad, or a mixer solo
    /// pad that cues): the whole new cue mask goes out; says what it did.
    pub(super) fn cue_toggle(&mut self, t: u8, out: &mut Vec<Act>) {
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        if !self.mix.cue_unit() {
            self.say("CUE NOT READY"); // no protocol 14 status, or its cue stream lost
            return;
        }
        if let Some(w) = self.mix.cue_toggle(t, self.now_ms) {
            self.say_cue(t);
            out.push(w.act());
        }
    }

    /// `CUE TRACK 3` / `UNCUE TRACK 3`.
    pub(super) fn say_cue(&mut self, t: u8) {
        let un = if self.mix.cued(t) { "" } else { "UN" };
        self.say(&format!("{un}CUE TRACK {}", u32::from(t) + 1));
    }

    /// The Digitone takes a cue of several tracks (`ok`), or refused one:
    /// then one track at a time, said once.
    pub fn set_cue_multi(&mut self, ok: bool) {
        if !ok && !self.mix.cue_single() && self.mix.cue_unit() {
            self.say("ONE CUE AT A TIME");
        }
        self.mix.set_cue_single(!ok);
    }

    /// Bit t: track t is cued, while the Digitone reports its cue (held
    /// or not: the track pads show it); else 0.
    pub(super) fn cue_shown(&self) -> u32 {
        if self.mix.cue_unit() {
            u32::from(self.mix.cue_mask())
        } else {
            0
        }
    }
}
