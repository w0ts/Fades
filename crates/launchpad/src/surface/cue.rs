//! Scene 7 as the Digitone's track cue: held, a track pad (Note mode's two
//! track rows, the drum step mode's 16 track pads) toggles that track's
//! cue; a tap alone still solos. Only with a Digitone that has the track
//! cue; otherwise scene 7 is Solo at the press, as before. The cue is the
//! mixer's one cue state, so the mixer's cue and solo pads show the same.

use super::Surface;
use crate::act::Act;

impl Surface {
    /// Scene 7 is the cue gesture (the Digitone has the track cue).
    pub(super) fn cue_gesture(&self) -> bool {
        self.mix.cue_unit()
    }

    /// Scene 7 pressed or let go outside the mixer and the Session page:
    /// held, the track pads cue; a tap with no track pad pressed in
    /// between solos the current track, at the release.
    pub(super) fn cue_button(&mut self, press: bool, out: &mut Vec<Act>) {
        if press {
            self.cue_on = true;
            self.cue_used = false;
            return;
        }
        let tap = self.cue_on && !self.cue_used;
        self.cue_on = false;
        if tap {
            self.mask_toggle(self.notes.track, true, out);
        }
    }

    /// Track `t`'s cue toggled (scene 7 held + its pad, or a mixer solo
    /// pad that cues): the whole new cue mask goes out; says what it did.
    pub(super) fn cue_toggle(&mut self, t: u8, out: &mut Vec<Act>) {
        self.cue_used = true;
        if !self.is_live() {
            self.say_why_not();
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

    /// Bit t: track t is cued, while scene 7 (cue) is held; else 0.
    pub(super) fn cue_shown(&self) -> u32 {
        if self.cue_on {
            u32::from(self.mix.cue_mask())
        } else {
            0
        }
    }
}
