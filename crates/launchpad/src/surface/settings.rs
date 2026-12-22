//! The remembered settings (`crate::prefs`) taken from and given to the
//! surface.

use super::Surface;
use crate::prefs::Prefs;

impl Surface {
    /// The settings to remember now.
    pub fn prefs(&self) -> Prefs {
        Prefs {
            layout: self.notes.layout,
            horizontal: self.notes.horizontal,
            absolute: self.notes.absolute,
            octave: self.notes.octave,
            track_pads: self.track_pads,
            step_kind: self.step_kind,
            mix_view: self.mix.view(),
            follow: self.follow,
            fixed_vel: self.fixed_vel,
        }
    }

    /// Remembered settings put back. The layout first (it sets its own
    /// orientation and pulls the octave under its top), then the stored
    /// orientation; an octave past the layout's last changes nothing.
    pub fn apply_prefs(&mut self, p: &Prefs) {
        self.notes.set_layout(p.layout);
        self.notes.horizontal = p.horizontal;
        self.notes.absolute = p.absolute;
        self.notes.set_octave(p.octave);
        self.track_pads = p.track_pads;
        self.step_kind = p.step_kind;
        self.step.kind = p.step_kind;
        match p.mix_view.scene() {
            Some(i) => {
                self.mix.scene(i);
            }
            None => self.mix.overview(),
        }
        self.follow = p.follow;
        self.fixed_vel = p.fixed_vel;
    }
}
