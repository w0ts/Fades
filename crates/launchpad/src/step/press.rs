//! A pad pressed or let go: the step rows, the left quadrant (tracks or a
//! keyboard) and the loop pads; the release of everything held.

use super::{
    Button, Ctx, Kind, LEN_OWN, LOOP_PAD_X, Loops, QUAD, STEP_ROWS_FROM, Steps, VEL_OWN, byte,
};
use crate::act::{Act, ActKind, tracks_off};
use crate::live::types::StepOp;

/// A STEP act on `track`'s step `step`.
pub(super) fn step_act(track: u8, step: u8, op: StepOp, note: u8, len: u8) -> Act {
    let mut a = Act::new(ActKind::Step, track, note);
    a.vel = VEL_OWN;
    a.step = step;
    a.op = op as u8;
    a.len = len;
    a
}

/// The quadrant pads play while the transport is stopped.
fn auditions(c: &Ctx) -> bool {
    c.can_play && !c.transport_playing
}

impl Steps {
    /// A pad (x 0..7 left to right, y 0..7 from the bottom) pressed
    /// (`value` > 0) or let go: pushes the acts for the Digitone. A drum
    /// track pad changes `c.notes.track`.
    pub fn pad(&mut self, c: &mut Ctx, x: u8, y: u8, value: u8, out: &mut Vec<Act>) {
        if x > 7 || y > 7 {
            return;
        }
        self.paged = c.unit.loops == Loops::ViewOnly;
        let (x, y) = (usize::from(x), usize::from(y));
        if y >= STEP_ROWS_FROM {
            self.step_pad(c, (7 - y) * 8 + x, value, out);
        } else if x < QUAD {
            self.quadrant_pad(c, x, y, value, out);
        } else {
            self.loop_pad(c, (QUAD - 1 - y) * QUAD + (x - LOOP_PAD_X), value, out);
        }
    }

    fn step_pad(&mut self, c: &Ctx, k: usize, value: u8, out: &mut Vec<Act>) {
        if value == 0 {
            if self.hold.is_some_and(|h| h.k == k) {
                self.chord_end(c, out);
            }
            return;
        }
        self.chord_end(c, out);
        if c.held == Button::Mute {
            self.step_mute_press(c, k, out);
        } else if !self.chord_open(c, k) {
            self.step_press(c, k, out);
        }
    }

    fn quadrant_pad(&mut self, c: &mut Ctx, x: usize, y: usize, value: u8, out: &mut Vec<Act>) {
        let mut tracks = self.kind == Kind::Drum;
        if value == 0 && tracks && self.key_note[y * QUAD + x].is_some() {
            tracks = false;
        } else if value == 0 && !tracks && self.track_held != 0 {
            tracks = true;
        }
        if tracks {
            self.drum_pad(c, x, y, value, out);
        } else {
            self.key_pad(c, y * QUAD + x, value, out);
        }
    }

    /// The step pad `k` (0..31) pressed: the trig toggled, the picked
    /// key's note placed, or (Delete held) the step cleared.
    pub(super) fn step_press(&mut self, c: &Ctx, k: usize, out: &mut Vec<Act>) {
        let step = self.view() + k;
        if !self.shown(step) {
            return;
        }
        let track = c.notes.track;
        let picked = if self.kind == Kind::Melodic {
            self.note
        } else {
            None
        };
        let deleting = c.held == Button::Delete;
        let Some(st) = self.known_step_mut(step, track) else {
            return;
        };
        let (op, note) = if deleting {
            if st.trig == 0 {
                return;
            }
            (StepOp::Clear, 0)
        } else if let Some(n) = picked {
            if st.trig != 0 && st.note == n {
                (StepOp::Clear, 0)
            } else {
                (StepOp::Note, n)
            }
        } else if st.trig != 0 {
            (StepOp::Clear, 0)
        } else {
            (StepOp::Trig, 0)
        };
        st.trig = u8::from(op != StepOp::Clear);
        if op == StepOp::Note {
            st.note = note;
        }
        st.notes = match op {
            StepOp::Clear => 0,
            _ => st.notes.max(1),
        };
        out.push(step_act(track, byte(step), op, note, LEN_OWN));
        self.edit_ms = Some(c.now_ms);
    }

    /// Mute held + a step pad: the step's notes stay and it does not play,
    /// or plays again. A step with nothing in it has nothing to mute.
    fn step_mute_press(&mut self, c: &Ctx, k: usize, out: &mut Vec<Act>) {
        let step = self.view() + k;
        if !c.unit.step_mute || !self.shown(step) {
            return;
        }
        let track = c.notes.track;
        let Some(st) = self.known_step_mut(step, track) else {
            return;
        };
        if st.trig == 0 {
            return;
        }
        st.muted = u8::from(st.muted == 0);
        let mut a = Act::new(ActKind::StepMute, track, 0);
        a.step = byte(step);
        a.op = st.muted;
        out.push(a);
        self.edit_ms = Some(c.now_ms);
    }

    /// Drum: a track pad selects the track and plays it (stopped only).
    fn drum_pad(&mut self, c: &mut Ctx, x: usize, y: usize, value: u8, out: &mut Vec<Act>) {
        let t = byte((QUAD - 1 - y) * QUAD + x);
        let bit = 1u16 << t;
        if value == 0 {
            if self.track_held & bit != 0 {
                self.track_held &= !bit;
                out.push(Act::new(ActKind::TrackOff, t, 0));
            }
            return;
        }
        if self.track_held & bit != 0 {
            return;
        }
        if t != c.notes.track {
            c.notes.track = t;
            out.push(Act::new(ActKind::Select, t, 0));
        }
        if auditions(c) {
            self.track_held |= bit;
            out.push(Act::new(ActKind::TrackOn, t, 0));
        }
    }

    /// Melodic: a key picks the note a step press places (or, a step held,
    /// toggles a note of its chord) and plays it (stopped only).
    fn key_pad(&mut self, c: &Ctx, i: usize, value: u8, out: &mut Vec<Act>) {
        if value == 0 {
            if let Some(n) = self.key_note[i].take() {
                out.push(Act::new(ActKind::NoteOff, self.key_track[i], n));
            }
            return;
        }
        if self.key_note[i].is_some() {
            return;
        }
        let Some(note) = c.notes.key(c.scale, byte(i)).note else {
            return;
        };
        if self.hold.is_some() {
            self.chord_key(c, note, out);
        } else {
            self.note = Some(note);
        }
        if !auditions(c) {
            return;
        }
        self.key_note[i] = Some(note);
        self.key_track[i] = c.notes.track;
        let mut a = Act::new(ActKind::NoteOn, c.notes.track, note);
        a.vel = value;
        out.push(a);
    }

    /// The track a left quadrant pad stands for in the drum mode; `None`
    /// for a keyboard key or a pad outside the quadrant.
    pub fn pad_track(&self, x: u8, y: u8) -> Option<u8> {
        let q = byte(QUAD);
        (x < q && y < q && self.kind == Kind::Drum).then(|| (q - 1 - y) * q + x)
    }

    /// The pads held end (the Launchpad went away or the mode changed).
    pub fn release(&mut self, out: &mut Vec<Act>) {
        self.loop_down = 0;
        self.tap = None;
        self.hold = None;
        for (note, &track) in self.key_note.iter_mut().zip(&self.key_track) {
            if let Some(n) = note.take() {
                out.push(Act::new(ActKind::NoteOff, track, n));
            }
        }
        tracks_off(&mut self.track_held, out);
    }
}
