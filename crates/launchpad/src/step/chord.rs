//! The chord gesture: a melodic step pad HELD writes nothing; the keys of
//! the notes the step holds light, and a key toggles its note. Let go with
//! no key pressed (and soon), the step was a plain press.

use super::{
    Button, CHORD_MAX, Ctx, HOLD_TAP_MS, Hold, Kind, LEN_OWN, NOTES_AFTER_MS, Say, Steps, byte,
    press::step_act, reached,
};
use crate::act::Act;
use crate::live::types::{CHORD_NOTES, PAGE_STEPS, Step, StepNotes, StepOp};

/// The step's notes as far as the unit says: a listed step all of them,
/// else only its main note.
fn notes_of(st: &Step) -> &[u8] {
    if st.trig == 0 {
        &[]
    } else if st.listed != 0 {
        &st.chord[..usize::from(st.notes).min(CHORD_NOTES)]
    } else {
        std::slice::from_ref(&st.note)
    }
}

fn chord_has(st: &Step, note: u8) -> bool {
    notes_of(st).contains(&note)
}

/// A key's note toggled in the step's chord (shown at once): the op to
/// send, or what to say when the step cannot take it.
fn edit_chord(st: &mut Step, note: u8, chord_add: bool) -> Result<StepOp, Say> {
    let has = chord_has(st, note);
    if !chord_add {
        if st.trig != 0 && st.notes > 1 {
            return Err(Say::NoChordEdit);
        }
        if has {
            st.trig = 0;
            st.notes = 0;
            return Ok(StepOp::Clear);
        }
        st.trig = 1;
        st.notes = 1;
        st.note = note;
        return Ok(StepOp::Note);
    }
    if has {
        let n = usize::from(st.notes).min(CHORD_NOTES);
        if st.listed != 0
            && let Some(i) = st.chord[..n].iter().position(|&x| x == note)
        {
            st.chord.copy_within(i + 1..n, i);
        }
        st.notes = st.notes.saturating_sub(1);
        if st.notes == 0 {
            st.trig = 0;
        } else if st.listed != 0 {
            st.note = st.chord[0];
        }
        return Ok(StepOp::Remove);
    }
    if st.trig != 0 && st.notes >= CHORD_MAX {
        return Err(Say::ChordFull);
    }
    if st.trig == 0 {
        st.notes = 0;
    }
    if st.listed != 0 && usize::from(st.notes) < CHORD_NOTES {
        st.chord[usize::from(st.notes)] = note;
    }
    st.notes += 1;
    if st.notes == 1 {
        st.note = note;
    }
    st.trig = 1;
    Ok(StepOp::Add)
}

impl Steps {
    /// Step pad `k` pressed in the melodic mode: the hold opens (its notes
    /// are read once now). False when it does not apply.
    pub(super) fn chord_open(&mut self, c: &Ctx, k: usize) -> bool {
        let step = self.view() + k;
        if c.held != Button::None
            || self.kind != Kind::Melodic
            || !self.shown(step)
            || self.known_page(step / PAGE_STEPS, c.notes.track).is_none()
        {
            return false;
        }
        self.hold = Some(Hold {
            k,
            step: byte(step),
            ms: c.now_ms,
            keys: 0,
            notes_at: Some(c.now_ms),
        });
        true
    }

    /// The step held let go (or another pressed, or the pads went): with
    /// no key pressed in the hold and let go soon, the plain press.
    pub(super) fn chord_end(&mut self, c: &Ctx, out: &mut Vec<Act>) {
        let Some(h) = self.hold.take() else {
            return;
        };
        if h.keys == 0 && c.now_ms.wrapping_sub(h.ms) < HOLD_TAP_MS {
            self.step_press(c, h.k, out);
        }
    }

    /// `note` is one of the notes of the step held (its key lights).
    pub(super) fn chord_lit(&self, c: &Ctx, note: u8) -> bool {
        self.hold.is_some_and(|h| {
            let step = usize::from(h.step);
            self.known_page(step / PAGE_STEPS, c.notes.track)
                .is_some_and(|p| chord_has(&p.step[step % PAGE_STEPS], note))
        })
    }

    /// A key (its note) pressed while a step is held: the note joins the
    /// step's chord, or leaves it when it is there. The key's own sound is
    /// the caller's.
    pub(super) fn chord_key(&mut self, c: &Ctx, note: u8, out: &mut Vec<Act>) {
        let Some(h) = self.hold else {
            return;
        };
        let track = c.notes.track;
        let Some(st) = self.known_step_mut(usize::from(h.step), track) else {
            return;
        };
        let op = match edit_chord(st, note, c.unit.chord_add) {
            Ok(op) => op,
            Err(say) => {
                self.say = say;
                return;
            }
        };
        // A chord op's len: 1 for the first of a hold (the unit opens one
        // undo level for it), 0 for the rest; the plain ops the track's.
        let len = match op {
            StepOp::Note | StepOp::Clear => LEN_OWN,
            _ => u8::from(h.keys == 0),
        };
        self.hold = Some(Hold {
            keys: h.keys.saturating_add(1),
            notes_at: Some(c.now_ms.wrapping_add(NOTES_AFTER_MS)),
            ..h
        });
        out.push(step_act(track, h.step, op, note, len));
        self.edit_ms = Some(c.now_ms);
    }

    /// The held step's notes are to be read now (STEP NOTES): its step,
    /// once (at the start of the hold and `NOTES_AFTER_MS` after each key).
    pub fn take_notes_due(&mut self, now_ms: u32) -> Option<u8> {
        let h = self.hold.as_mut()?;
        let at = h.notes_at?;
        if !reached(now_ms, at) {
            return None;
        }
        h.notes_at = None;
        Some(h.step)
    }

    /// The Digitone's STEP NOTES answer for `track` (the current one): all
    /// of the held step's notes. Dropped for another step, after the hold,
    /// or while a newer read is due.
    pub fn on_step_notes(&mut self, track: u8, sn: &StepNotes) {
        let Some(h) = self.hold else {
            return;
        };
        if h.notes_at.is_some() || sn.step != h.step || sn.track != track {
            return;
        }
        let Some(st) = self.known_step_mut(usize::from(sn.step), track) else {
            return;
        };
        let n = usize::from(sn.n).min(CHORD_NOTES);
        st.listed = 1;
        st.trig = u8::from(sn.n != 0);
        st.notes = byte(n);
        st.chord = [0; CHORD_NOTES];
        st.chord[..n].copy_from_slice(&sn.note[..n]);
        if n > 0 {
            st.note = sn.note[0];
            if sn.vel[0] != 255 {
                st.vel = sn.vel[0];
            }
            if sn.len[0] != 255 {
                st.len = sn.len[0];
            }
        }
    }
}
