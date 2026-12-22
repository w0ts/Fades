//! The chord gesture: a step held shows its notes on the keys, a key
//! toggles its note.

use super::{NONE, Rig, page_of};
use crate::act::ActKind;
use crate::live::types::{CHORD_NOTES, StepNotes, StepOp};
use crate::step::{
    Button, CHORD_MAX, COLOR_CHORD as PINK, COLOR_HEAD, COLOR_OFF, COLOR_ON, HOLD_TAP_MS, Kind,
    NOTES_AFTER_MS, Say,
};

const CLEAR: u8 = StepOp::Clear as u8;
const NOTE: u8 = StepOp::Note as u8;
const ADD: u8 = StepOp::Add as u8;
const REMOVE: u8 = StepOp::Remove as u8;

/// Step `i` of page 0 holds `notes` (`listed`: the page lists them all).
fn chord_rig(r: &mut Rig, i: usize, notes: &[u8], listed: bool) {
    let mut pg = page_of(0, 0, 4, false);
    let st = &mut pg.step[i];
    st.trig = u8::from(!notes.is_empty());
    st.notes = u8::try_from(notes.len()).expect("a few notes");
    st.listed = u8::from(listed);
    st.chord[..notes.len()].copy_from_slice(notes);
    if let Some(&n) = notes.first() {
        st.note = n;
    }
    r.now += 1000;
    r.on_page(&pg);
}

/// A melodic rig, silent keys, step `i` holding `notes`.
fn rig(i: usize, notes: &[u8], listed: bool) -> Rig {
    let mut r = Rig::new(Kind::Melodic);
    r.can_play = false;
    r.feed(0, 4, false);
    chord_rig(&mut r, i, notes, listed);
    r
}

fn notes_of_step(step: u8, notes: &[u8]) -> StepNotes {
    let mut sn = StepNotes {
        step,
        n: u8::try_from(notes.len()).expect("a few notes"),
        vel: [255; CHORD_NOTES],
        len: [255; CHORD_NOTES],
        ..StepNotes::default()
    };
    sn.note[..notes.len()].copy_from_slice(notes);
    sn
}

#[test]
fn a_held_step_lights_its_notes_on_the_keys() {
    let mut r = rig(2, &[48, 52, 55], true);
    assert!(
        [(0, 0), (2, 0), (0, 1)]
            .iter()
            .all(|&(x, y)| r.colour(x, y) != PINK)
    );
    assert_eq!(r.press(2, 7, 100), NONE, "nothing is written");
    assert!(r.s.hold.is_some());
    assert!(
        [(0, 0), (2, 0), (0, 1)]
            .iter()
            .all(|&(x, y)| r.colour(x, y) == PINK)
    );
    assert!(
        [(1, 0), (3, 0), (1, 1)]
            .iter()
            .all(|&(x, y)| r.colour(x, y) != PINK)
    );
    assert_eq!(r.colour(2, 7), COLOR_HEAD);
    let o = r.press(2, 7, 0);
    assert_eq!(
        (o.len(), o[0].op, o[0].step),
        (1, CLEAR, 2),
        "the plain press"
    );
    assert!(r.colour(0, 0) != PINK && r.s.hold.is_none());
}

#[test]
fn a_long_hold_with_no_key_changes_nothing() {
    let mut r = rig(2, &[48, 52, 55], true);
    assert_eq!(r.press(2, 7, 100), NONE);
    r.now += HOLD_TAP_MS - 1;
    let o = r.press(2, 7, 0);
    assert_eq!((o.len(), o[0].op), (1, CLEAR));
    assert_eq!(r.press(2, 7, 100), NONE);
    r.now += HOLD_TAP_MS;
    assert_eq!(r.press(2, 7, 0), NONE);
    assert!(r.s.hold.is_none());
    assert!(r.colour(0, 0) != PINK && r.colour(2, 0) != PINK);
}

#[test]
fn a_key_toggles_its_note_one_undo_flag_a_hold() {
    let mut r = rig(2, &[48, 52, 55], true);
    r.s.note = Some(60);
    r.press(2, 7, 100);
    let o = r.press(0, 0, 100);
    assert_eq!(
        (o.len(), o[0].op, o[0].note, o[0].step, o[0].len),
        (1, REMOVE, 48, 2, 1)
    );
    assert!(r.colour(0, 0) != PINK && r.colour(2, 0) == PINK);
    r.press(0, 0, 0);
    let o = r.press(1, 0, 100);
    assert_eq!((o.len(), o[0].op, o[0].note, o[0].len), (1, ADD, 50, 0));
    assert_eq!(r.colour(1, 0), PINK);
    r.press(1, 0, 0);
    assert_eq!(r.press(1, 0, 100)[0].op, REMOVE, "it toggles");
    assert_ne!(r.colour(1, 0), PINK);
    r.press(1, 0, 0);
    assert_eq!(r.s.note(), Some(60), "never the picked key");
    assert_eq!(
        r.press(2, 7, 0),
        NONE,
        "keys were pressed: nothing at the release"
    );
    assert_eq!(r.colour(2, 7), COLOR_ON);
}

#[test]
fn removing_the_last_note_clears_the_trig() {
    let mut r = rig(5, &[53], true);
    r.press(5, 7, 100);
    assert_eq!(r.colour(3, 0), PINK);
    let o = r.press(3, 0, 100);
    assert_eq!((o[0].op, o[0].note), (REMOVE, 53));
    assert_ne!(r.colour(3, 0), PINK);
    r.press(5, 7, 0);
    assert_eq!(r.colour(5, 7), COLOR_OFF);
    r.press(5, 7, 100);
    assert_ne!(r.colour(3, 0), PINK);
    let o = r.press(0, 1, 100);
    assert_eq!((o[0].op, o[0].note), (ADD, 55));
    assert_eq!(r.colour(0, 1), PINK);
    r.press(5, 7, 0);
    assert_eq!(r.colour(5, 7), COLOR_ON);
}

#[test]
fn notes_outside_the_keyboard_are_not_shown() {
    let mut r = rig(1, &[100, 52], true);
    r.press(1, 7, 100);
    let pink: Vec<(u8, u8)> = (0..4)
        .flat_map(|y| (0..4).map(move |x| (x, y)))
        .filter(|&(x, y)| r.colour(x, y) == PINK)
        .collect();
    assert_eq!(pink, [(2, 0)]);
}

#[test]
fn the_capacity_says_chord_full_and_the_key_still_sounds() {
    let mut r = rig(0, &[48, 50, 52, 53, 55, 57, 59, 60], true);
    r.can_play = true;
    assert_eq!(usize::from(CHORD_MAX), CHORD_NOTES);
    r.press(0, 7, 100);
    let o = r.press(3, 3, 100);
    assert_eq!(
        (o.len(), o[0].kind),
        (1, ActKind::NoteOn),
        "a ninth: it sounds only"
    );
    assert_eq!(r.s.take_say(), Say::ChordFull);
    assert_eq!(r.s.take_say(), Say::None);
    r.press(3, 3, 0);
    let o = r.press(1, 0, 100);
    assert_eq!(o.len(), 2);
    assert_eq!(
        (o[0].op, o[1].kind),
        (REMOVE, ActKind::NoteOn),
        "the write first"
    );
}

#[test]
fn notes_are_read_once_at_the_hold_and_after_each_key() {
    let mut r = rig(2, &[48], false);
    assert_eq!(r.s.take_notes_due(r.now + 5000), None, "nothing held");
    r.press(2, 7, 100);
    assert_eq!((r.colour(0, 0), r.colour(2, 0) == PINK), (PINK, false));
    assert_eq!(r.s.take_notes_due(r.now), Some(2));
    assert_eq!(r.s.take_notes_due(r.now + 5000), None, "not periodic");
    r.s.on_step_notes(0, &notes_of_step(2, &[48, 52, 55]));
    assert!(
        [(0, 0), (2, 0), (0, 1)]
            .iter()
            .all(|&(x, y)| r.colour(x, y) == PINK)
    );
    assert_ne!(r.colour(1, 0), PINK);
    let o = r.press(1, 0, 100);
    assert_eq!((o[0].op, o[0].note), (ADD, 50));
    assert_eq!(r.colour(1, 0), PINK);
    r.press(1, 0, 0);
    assert_eq!(r.s.take_notes_due(r.now + NOTES_AFTER_MS - 1), None);
    r.s.on_step_notes(0, &notes_of_step(2, &[48, 52, 55]));
    assert_eq!(
        r.colour(1, 0),
        PINK,
        "an answer older than the key: dropped"
    );
    assert_eq!(r.s.take_notes_due(r.now + NOTES_AFTER_MS), Some(2));
    r.s.on_step_notes(0, &notes_of_step(2, &[48, 52, 55, 50]));
    assert!(r.colour(1, 0) == PINK && r.colour(2, 0) == PINK);
    r.s.on_step_notes(0, &notes_of_step(5, &[48]));
    assert!(
        r.colour(0, 0) == PINK && r.colour(1, 0) == PINK,
        "another step's"
    );
    let mut other = notes_of_step(2, &[48]);
    other.track = 3;
    r.s.on_step_notes(0, &other);
    assert_eq!(r.colour(1, 0), PINK, "another track's");
    let o = r.press(2, 0, 100);
    assert_eq!((o[0].op, o[0].note), (REMOVE, 52));
    r.press(2, 0, 0);
    r.now += 10_000;
    let mut pg = page_of(0, 0, 4, false);
    pg.step[2].trig = 1;
    pg.step[2].notes = 3;
    pg.step[2].note = 48;
    r.on_page(&pg);
    assert!(
        [(0, 0), (1, 0), (0, 1)]
            .iter()
            .all(|&(x, y)| r.colour(x, y) == PINK)
    );
    assert_ne!(r.colour(2, 0), PINK, "the same count: the list stays");
    pg.step[2].notes = 2;
    r.on_page(&pg);
    assert_eq!(r.colour(0, 0), PINK);
    assert!(
        r.colour(1, 0) != PINK && r.colour(0, 1) != PINK,
        "another count: main note only"
    );
    assert_eq!(r.press(2, 7, 0), NONE);
    assert_eq!(r.s.take_notes_due(r.now + 10_000), None);
    r.press(2, 7, 100);
    assert_eq!(r.s.take_notes_due(r.now), Some(2));
    r.s.release(&mut Vec::new());
    r.press(2, 7, 100);
    r.s.release(&mut Vec::new());
    assert_eq!(r.s.take_notes_due(r.now + 10_000), None);
}

#[test]
fn a_key_sounds_while_held_and_while_the_transport_runs_it_only_writes() {
    let mut r = Rig::new(Kind::Melodic);
    r.feed(0, 4, false);
    r.press(4, 7, 100);
    let o = r.press(0, 0, 100);
    assert_eq!(o.len(), 2);
    assert_eq!((o[0].kind, o[0].op), (ActKind::Step, ADD));
    assert_eq!((o[1].kind, o[1].note), (ActKind::NoteOn, 48));
    let o = r.press(0, 0, 0);
    assert_eq!((o.len(), o[0].kind), (1, ActKind::NoteOff));
    r.transport_playing = true;
    let o = r.press(1, 0, 100);
    assert_eq!((o.len(), o[0].op), (1, ADD));
}

#[test]
fn another_step_pressed_makes_the_first_a_plain_press() {
    let mut r = Rig::new(Kind::Melodic);
    r.can_play = false;
    r.feed(0, 4, true);
    assert_eq!(r.press(0, 7, 100), NONE);
    let o = r.press(1, 7, 100);
    assert_eq!((o.len(), o[0].step, o[0].op), (1, 0, CLEAR));
    assert_eq!(r.s.hold.map(|h| h.step), Some(1));
    assert_eq!(
        r.press(0, 7, 0),
        NONE,
        "the late release is not the held one's"
    );
    assert!(r.s.hold.is_some());
    let o = r.press(1, 7, 0);
    assert_eq!((o.len(), o[0].step), (1, 1));
    r.s.release(&mut Vec::new());
    assert!(r.s.hold.is_none());
}

#[test]
fn only_the_melodic_mode_and_not_with_delete() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, false);
    assert_eq!(r.press(0, 7, 100).len(), 1, "drum: a toggle at the press");
    assert!(r.s.hold.is_none());
    let mut r = Rig::new(Kind::Melodic);
    r.feed(0, 4, true);
    r.held = Button::Delete;
    assert_eq!(r.press(0, 7, 100).len(), 1, "Delete held: at once");
    assert!(r.s.hold.is_none());
}

#[test]
fn a_unit_that_cannot_add_sets_or_clears_the_one_note() {
    let mut r = rig(1, &[48], false);
    r.unit.chord_add = false;
    r.press(1, 7, 100);
    assert_eq!(r.colour(0, 0), PINK);
    let o = r.press(2, 0, 100);
    assert_eq!((o.len(), o[0].op, o[0].note, o[0].len), (1, NOTE, 52, 255));
    assert!(r.colour(2, 0) == PINK && r.colour(0, 0) != PINK);
    r.press(2, 0, 0);
    let o = r.press(2, 0, 100);
    assert_eq!(o[0].op, CLEAR);
    assert_ne!(r.colour(2, 0), PINK);
    r.press(1, 7, 0);
    chord_rig(&mut r, 3, &[48, 52], false);
    r.press(3, 7, 100);
    assert_eq!(r.press(0, 0, 100), NONE);
    assert_eq!(r.s.take_say(), Say::NoChordEdit);
    assert_eq!(r.press(1, 0, 100), NONE);
}
