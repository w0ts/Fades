//! The step rows: toggles, Delete, Mute, the picked key, the layout.

use super::{NONE, Rig};
use crate::act::ActKind;
use crate::live::types::StepOp;
use crate::step::{Button, COLOR_MUTED, COLOR_OFF, COLOR_ON, Kind};

const CLEAR: u8 = StepOp::Clear as u8;
const TRIG: u8 = StepOp::Trig as u8;
const NOTE: u8 = StepOp::Note as u8;

#[test]
fn a_step_does_nothing_until_its_page_is_read() {
    let mut r = Rig::new(Kind::Melodic);
    assert_eq!(r.tap(0, 7), NONE);
    assert_eq!(r.colour(0, 7), 0);
    r.feed(0, 4, true);
    assert_eq!(r.tap(0, 7).len(), 1);
}

#[test]
fn a_step_press_with_delete_held_clears_the_step() {
    for kind in [Kind::Melodic, Kind::Drum] {
        let mut r = Rig::new(kind);
        r.feed(0, 4, true);
        r.held = Button::Delete;
        if kind == Kind::Melodic {
            r.s.note = Some(60);
        }
        assert_eq!(r.press(1, 7, 100), NONE, "nothing to clear");
        assert_eq!(r.colour(1, 7), COLOR_OFF);
        let o = r.press(0, 7, 100);
        assert_eq!(o.len(), 1);
        assert_eq!(
            (o[0].kind, o[0].op, o[0].step, o[0].track),
            (ActKind::Step, CLEAR, 0, 0)
        );
        assert_eq!(r.colour(0, 7), COLOR_OFF, "shown at once");
        assert_eq!(r.press(0, 7, 0), NONE);
        assert_eq!(r.press(0, 7, 100), NONE, "cleared already");
        r.held = Button::None;
        let o = if kind == Kind::Melodic {
            r.tap(1, 7)
        } else {
            r.press(1, 7, 100)
        };
        assert_eq!(o.len(), 1);
        assert_ne!(o[0].op, CLEAR, "Delete let go: a press sets again");
    }
}

#[test]
fn a_step_press_toggles_the_trig() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, true);
    let o = r.press(1, 7, 100);
    assert_eq!(o.len(), 1);
    let a = o[0];
    assert_eq!(
        (a.kind, a.track, a.step, a.op, a.vel, a.len),
        (ActKind::Step, 0, 1, TRIG, 255, 255)
    );
    assert_eq!(r.colour(1, 7), COLOR_ON);
    assert_eq!(r.press(1, 7, 0), NONE);
    let o = r.press(1, 7, 100);
    assert_eq!((o[0].op, o[0].step), (CLEAR, 1));
    assert_eq!(r.colour(1, 7), COLOR_OFF);
    let o = r.press(0, 7, 100);
    assert_eq!((o[0].op, o[0].step), (CLEAR, 0));
}

#[test]
fn the_step_pads_are_the_digitones_layout() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, false);
    r.feed(1, 4, false);
    for (x, y, step) in [(7, 7, 7), (0, 6, 8), (7, 6, 15), (0, 5, 16), (7, 4, 31)] {
        let o = r.press(x, y, 100);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].step, step);
    }
}

#[test]
fn a_melodic_step_with_a_key_picked() {
    let mut r = Rig::new(Kind::Melodic);
    r.can_play = false;
    r.feed(0, 4, true);
    assert_eq!(r.press(0, 0, 100), NONE);
    assert_eq!(
        r.s.note(),
        Some(48),
        "the bottom left key: C, picked, silent"
    );
    assert_eq!(r.press(0, 0, 0), NONE);
    let o = r.tap(1, 7);
    assert_eq!((o.len(), o[0].op, o[0].note, o[0].step), (1, NOTE, 48, 1));
    assert_eq!(r.tap(1, 7)[0].op, CLEAR, "the same note again: off");
    let o = r.tap(0, 7);
    assert_eq!(
        (o[0].op, o[0].note, o[0].step),
        (NOTE, 48, 0),
        "another note: replaced"
    );
    assert_eq!(r.tap(0, 7)[0].op, CLEAR);
    r.press(1, 0, 100);
    assert_eq!(r.s.note(), Some(50));
    let o = r.tap(2, 7);
    assert_eq!((o[0].op, o[0].note), (NOTE, 50));
}

#[test]
fn mute_held_a_step_pad_mutes_the_step_when_the_unit_can() {
    let mut r = Rig::new(Kind::Melodic);
    r.feed(0, 4, true);
    r.held = Button::Mute;
    let o = r.press(4, 7, 100);
    assert_eq!(o.len(), 1);
    assert_eq!(
        (o[0].kind, o[0].track, o[0].step, o[0].op),
        (ActKind::StepMute, 0, 4, 1)
    );
    assert!(r.s.hold.is_none(), "no chord hold with Mute");
    assert_eq!(r.colour(4, 7), COLOR_MUTED);
    r.press(4, 7, 0);
    let o = r.press(4, 7, 100);
    assert_eq!((o[0].kind, o[0].step, o[0].op), (ActKind::StepMute, 4, 0));
    assert_eq!(r.colour(4, 7), COLOR_ON);
    r.press(4, 7, 0);
    assert_eq!(r.press(1, 7, 100), NONE, "no trig: nothing to mute");
    assert_eq!(r.colour(1, 7), COLOR_OFF);
    r.press(1, 7, 0);
    r.unit.step_mute = false;
    assert_eq!(r.press(4, 7, 100), NONE);
    assert_eq!(r.colour(4, 7), COLOR_ON);
}

#[test]
fn pads_off_the_grid_and_no_page_pad_hold() {
    let mut r = Rig::new(Kind::Drum);
    assert_eq!(r.press(8, 0, 100), NONE);
    assert_eq!(r.press(0, 8, 100), NONE);
    assert_eq!(r.press(4, 3, 0), NONE);
    assert_eq!(r.s.first_page, 0);
}

#[test]
fn release_ends_what_is_held() {
    let mut r = Rig::new(Kind::Melodic);
    r.press(1, 0, 100);
    r.press(2, 0, 100);
    assert!(r.s.holds_any());
    let mut out = Vec::new();
    r.s.release(&mut out);
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|a| a.kind == ActKind::NoteOff));
    out.clear();
    r.s.release(&mut out);
    assert_eq!(out, NONE);
    assert!(!r.s.holds_any());
    let mut r = Rig::new(Kind::Drum);
    r.press(1, 3, 100);
    r.s.release(&mut out);
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].kind, out[0].track), (ActKind::TrackOff, 1));
}
