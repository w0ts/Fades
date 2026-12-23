//! Note mode's pads: the keyboard and the track pads; the end of what the
//! pads hold.

use super::{Held, PADS, Surface, TRACK_ROWS, TrackPads};
use crate::act::{Act, ActKind, tracks_off};
use crate::lpx::frame::Ev;

/// The tracks the arrows and track pads reach.
pub(super) const TRACKS: u8 = 16;

/// The track a pad of the two bottom rows stands for, as the Digitone's
/// trig keys lie: tracks 1..8 in the upper row, 9..16 in the lower.
pub(super) fn track_of_pad(row: u8, col: u8) -> u8 {
    (TRACK_ROWS - 1 - row.min(TRACK_ROWS - 1)) * 8 + col
}

/// A track past the Digitone's last.
pub(super) fn no_track(t: u8) -> bool {
    t >= TRACKS
}

impl Surface {
    /// The rows the track pads take from the bottom of the keyboard.
    pub(super) fn note_shift(&self) -> u8 {
        if self.track_pads == TrackPads::Off {
            0
        } else {
            TRACK_ROWS
        }
    }

    /// Another pad that is down holds the same note on the same track.
    fn held_elsewhere(&self, pad: usize, h: Held) -> bool {
        self.held
            .iter()
            .enumerate()
            .any(|(i, o)| i != pad && *o == Some(h))
    }

    /// A keyboard pad: its note starts, or ends (unless another pad still
    /// holds it).
    pub(super) fn pad_event(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let i = usize::from(ev.row) * 8 + usize::from(ev.col);
        if ev.value == 0 {
            let Some(was) = self.held[i].take() else {
                return;
            };
            if !self.held_elsewhere(i, was) {
                out.push(Act::new(ActKind::NoteOff, was.track, was.note));
            }
            return;
        }
        let shift = self.note_shift();
        if self.held[i].is_some() || ev.row < shift {
            return;
        }
        let Some(note) = self.notes.pad(self.scale, ev.col, ev.row - shift).note else {
            return;
        };
        if !self.can_play {
            self.say_why_not();
            return;
        }
        let track = self.notes.track;
        self.held[i] = Some(Held { note, track });
        let mut a = Act::new(ActKind::NoteOn, track, note);
        a.vel = ev.value;
        out.push(a);
    }

    /// A track pad of the bottom rows: TRIGGER plays the track's own
    /// note, SELECT makes it the current track; SPLIT does the one on
    /// tracks 1-8, the other on 9-16.
    pub(super) fn track_pad_event(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let t = track_of_pad(ev.row, ev.col);
        if no_track(t) {
            return;
        }
        let bit = 1u16 << t;
        if !self.track_pads.triggers(t) && ev.value != 0 {
            let before = self.notes.track;
            self.note_used = true;
            self.notes.track = t;
            self.chose_track(before, true, out);
            return;
        }
        if ev.value == 0 {
            if self.track_held & bit != 0 {
                self.track_held &= !bit;
                out.push(Act::new(ActKind::TrackOff, t, 0));
            }
            return;
        }
        if self.track_held & bit != 0 {
            return;
        }
        if !self.can_play {
            self.say_why_not();
            return;
        }
        self.track_held |= bit;
        out.push(Act::new(ActKind::TrackOn, t, 0));
    }

    /// The Launchpad went away or the host stops: every note, track and
    /// erase the pads hold ends.
    pub fn release_acts(&mut self, out: &mut Vec<Act>) {
        for i in 0..PADS {
            let Some(was) = self.held[i] else {
                continue;
            };
            for h in &mut self.held[i..] {
                if *h == Some(was) {
                    *h = None;
                }
            }
            out.push(Act::new(ActKind::NoteOff, was.track, was.note));
        }
        tracks_off(&mut self.track_held, out);
        self.mute_on = false;
        self.cue_on = false;
        self.rh_cancel();
        if let Some(t) = self.erase.take() {
            out.push(Act::new(ActKind::Erase, t, 0));
        }
        self.step.release(out);
    }
}
