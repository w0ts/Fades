//! A held melodic step: its chord, its notes read, its mute.

use super::steps::read_pages;
use super::*;
use crate::live::types::{StepNotes, StepOp};
use crate::step::{CHORD_MAX, COLOR_CHORD, COLOR_MUTED, COLOR_ON, NOTES_AFTER_MS};

/// Melodic step at 1 s, three pages read, the Digitone without PLAY.
fn melodic() -> Surface {
    let mut s = fresh();
    s.tick(1000);
    press_release(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.mode, Mode::Step);
    read_pages(&mut s, 3, true);
    s.set_live(State::Live, false, true);
    msg(&mut s);
    s
}

fn one(s: &mut Surface, x: u8, y: u8, v: u8) -> Option<Act> {
    let out = acts(s, pad(x, y, v));
    assert!(out.len() <= 1);
    out.first().copied()
}

#[test]
fn the_chord_gesture_in_the_melodic_step_mode() {
    let mut s = melodic();
    assert!(one(&mut s, 1, 7, 127).is_none());
    let a = one(&mut s, 0, 0, 127).unwrap();
    assert_eq!(
        (a.kind, a.op, a.step, a.len),
        (ActKind::Step, StepOp::Add as u8, 1, 1)
    );
    assert_eq!(s.step.note(), None);
    assert_eq!(colour(&s, 0, 0), COLOR_CHORD);
    one(&mut s, 0, 0, 0);
    for i in 1..CHORD_MAX {
        let a = one(&mut s, i % 4, i / 4, 127).unwrap();
        assert_eq!((a.op, a.len), (StepOp::Add as u8, 0));
    }
    assert_eq!(msg(&mut s), "");
    assert!(one(&mut s, 0, 3, 127).is_none());
    assert_eq!(msg(&mut s), "CHORD FULL");
    assert_eq!(one(&mut s, 0, 0, 127).unwrap().op, StepOp::Remove as u8);
    one(&mut s, 1, 7, 0);
    assert!(one(&mut s, 0, 3, 127).is_none());
    assert_eq!(msg(&mut s), "");
    assert!(s.step.note().is_some());
    one(&mut s, 0, 3, 0);
    s.set_chord_add(false);
    one(&mut s, 2, 7, 127);
    let a = one(&mut s, 0, 0, 127).unwrap();
    assert_eq!((a.op, a.step), (StepOp::Note as u8, 2));
}

#[test]
fn the_held_steps_notes_are_asked_for_once_and_only_when_the_digitone_can() {
    let mut s = melodic();
    assert_eq!(s.step_notes_due(), None);
    one(&mut s, 1, 7, 127);
    assert_eq!(s.step_notes_due(), None);
    one(&mut s, 1, 7, 0);
    s.set_step_notes(true);
    one(&mut s, 1, 7, 127);
    assert_eq!(s.step_notes_due(), Some((0, 1)));
    assert_eq!(s.step_notes_due(), None);
    let mut sn = StepNotes {
        track: 0,
        step: 1,
        n: 2,
        ..StepNotes::default()
    };
    sn.note[..2].copy_from_slice(&[41, 45]);
    sn.vel[..2].fill(255);
    sn.len[..2].fill(255);
    s.on_step_notes(&sn);
    assert_eq!(one(&mut s, 0, 0, 127).unwrap().kind, ActKind::Step);
    s.tick(1000 + NOTES_AFTER_MS - 1);
    assert_eq!(s.step_notes_due(), None);
    s.tick(1000 + NOTES_AFTER_MS);
    assert_eq!(s.step_notes_due(), Some((0, 1)));
    assert_eq!(s.step_notes_due(), None);
    one(&mut s, 0, 0, 0);
    one(&mut s, 1, 7, 0);
    let mut reads = (2000..62_000)
        .filter(|&t| {
            s.tick(t);
            s.step_notes_due().is_some()
        })
        .count();
    assert_eq!(reads, 0);
    s.tick(62_000);
    one(&mut s, 3, 7, 127);
    reads += (62_000..122_000)
        .filter(|&t| {
            s.tick(t);
            s.step_notes_due().is_some()
        })
        .count();
    assert_eq!(reads, 1);
    one(&mut s, 3, 7, 0);
    s.set_chord_add(false);
    one(&mut s, 2, 7, 127);
    assert_eq!(s.step_notes_due(), None);
}

#[test]
fn mute_held_in_the_melodic_step_mode_mutes_steps() {
    let mut s = fresh();
    s.set_masks(0, 0);
    s.tick(1000);
    press_release(&mut s, top(TOP_CUSTOM, 127));
    read_pages(&mut s, 3, true);
    acts(&mut s, side(SIDE_MUTE, 127));
    assert!(one(&mut s, 0, 1, 127).is_none());
    assert_eq!(s.step.note(), None);
    one(&mut s, 0, 1, 0);
    msg(&mut s);
    assert_eq!(colour(&s, 0, 7), COLOR_ON);
    let a = one(&mut s, 0, 7, 127).unwrap();
    assert_eq!(
        (a.kind, a.track, a.step, a.op),
        (ActKind::StepMute, 0, 0, 1)
    );
    assert_eq!(msg(&mut s), "");
    assert_eq!(colour(&s, 0, 7), COLOR_MUTED);
    one(&mut s, 0, 7, 0);
    let a = one(&mut s, 0, 7, 127).unwrap();
    assert_eq!((a.kind, a.op), (ActKind::StepMute, 0));
    assert_eq!(colour(&s, 0, 7), COLOR_ON);
    one(&mut s, 0, 7, 0);
    assert!(one(&mut s, 1, 7, 127).is_none());
    one(&mut s, 1, 7, 0);
    acts(&mut s, side(SIDE_MUTE, 0));
    assert!(one(&mut s, 0, 7, 127).is_none());
    let a = one(&mut s, 0, 7, 0).unwrap();
    assert_eq!((a.kind, a.op), (ActKind::Step, StepOp::Clear as u8));
}
