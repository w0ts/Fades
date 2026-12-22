//! The step modes through the surface.

use super::*;
use crate::live::types::{Note, Page, StepOp};
use crate::note::COLOR_IN_SCALE;
use crate::step::{COLOR_HEAD, COLOR_OFF, COLOR_ON, COLOR_PLAYHEAD, COLOR_SECTION, HEAD_MS, Kind};

/// Pages 0..2 of the current track, `pages` long; a trig every 4 steps.
pub(super) fn read_pages(s: &mut Surface, pages: u8, every4: bool) {
    let mut pg = Page {
        track: s.notes.track,
        pages,
        length: pages * 16,
        ..Page::default()
    };
    for p in 0..3 {
        pg.page = p;
        for (i, st) in pg.step.iter_mut().enumerate() {
            st.trig = u8::from(every4 && i % 4 == 0);
            st.note = 40 + byte(i);
        }
        s.on_page(&pg);
    }
}

fn played(track: u8, step: u8, note: u8) -> Note {
    Note {
        track,
        step,
        note,
        vel: 100,
        length: 8,
        flags: 0,
    }
}

fn step_act(a: Option<Act>) -> Option<(ActKind, u8, u8)> {
    a.map(|a| (a.kind, a.step, a.op))
}

const CLEAR: u8 = StepOp::Clear as u8;

#[test]
fn a_step_press_with_delete_held_clears_it() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    read_pages(&mut s, 4, true);
    let a = act(&mut s, side(SIDE_DELETE, 127)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::Erase, 1));
    assert_eq!(
        step_act(act(&mut s, pad(0, 7, 100))),
        Some((ActKind::Step, 0, CLEAR))
    );
    empty(&acts(&mut s, pad(1, 7, 100)));
    assert_eq!(colour(&s, 1, 7), COLOR_OFF);
    acts(&mut s, side(SIDE_DELETE, 0));
    empty(&acts(&mut s, pad(1, 7, 100)));
    let a = act(&mut s, pad(1, 7, 0)).unwrap();
    assert_eq!((a.kind, a.step), (ActKind::Step, 1));
    assert_ne!(a.op, CLEAR);
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, side(SIDE_DELETE, 127));
    assert_eq!(
        step_act(act(&mut s, pad(0, 6, 100))),
        Some((ActKind::Step, 8, CLEAR))
    );
}

#[test]
fn a_step_press_in_the_surface() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.step_wanted(), [0]);
    empty(&acts(&mut s, pad(1, 7, 100)));
    read_pages(&mut s, 4, true);
    assert_eq!(s.step_wanted(), [0, 1]);
    empty(&acts(&mut s, pad(1, 7, 100)));
    let a = act(&mut s, pad(1, 7, 0)).unwrap();
    assert_eq!(
        (a.kind, a.step, a.op, a.track),
        (ActKind::Step, 1, StepOp::Trig as u8, 0)
    );
    assert_eq!((colour(&s, 1, 7), colour(&s, 0, 7)), (COLOR_ON, COLOR_ON));
    assert_eq!(colour(&s, 2, 7), COLOR_OFF);
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(colour(&s, 0, 3), crate::step::COLOR_TRACK_CURRENT);
    acts(&mut s, top(TOP_NOTE, 127));
    assert_eq!(colour(&s, 7, 7), COLOR_MODE);
    s.tick(TAP_MS);
    acts(&mut s, top(TOP_NOTE, 0));
    assert_eq!(s.mode, Mode::Step);
    assert_eq!(s.step_wanted().len(), 2);

    let mut b = fresh_in(State::Asking);
    acts(&mut b, top(TOP_CUSTOM, 127));
    empty(&b.step_wanted());
    empty(&acts(&mut b, pad(1, 7, 100)));
    assert_eq!(msg(&mut b), "DN2 NOT READY");

    let mut c = fresh();
    acts(&mut c, top(TOP_NOTE, 127));
    empty(&c.step_wanted());
}

#[test]
fn the_loop_selector_in_the_surface() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, top(TOP_CUSTOM, 127));
    read_pages(&mut s, 4, false);
    empty(&acts(&mut s, pad(4, 3, 100)));
    empty(&acts(&mut s, pad(4, 2, 100)));
    acts(&mut s, pad(4, 3, 0));
    acts(&mut s, pad(4, 2, 0));
    s.set_loop_unit(true, 128, true);
    empty(&acts(&mut s, pad(5, 3, 100)));
    let a = act(&mut s, pad(7, 3, 100)).unwrap();
    assert_eq!(
        (a.kind, a.note, a.vel, a.len, a.op),
        (ActKind::Loop, 8, 24, 0, 0)
    );
    assert_eq!(s.step.loop_steps(), (8, 24));
    s.tick(5000);
    s.on_loop(16, 16);
    assert_eq!(s.step.loop_steps(), (16, 16));
    assert_eq!(colour(&s, 5, 3), 0);
    assert_eq!((colour(&s, 4, 1), colour(&s, 7, 0)), (0, 0));
    assert_eq!(
        (colour(&s, 6, 3), colour(&s, 7, 3)),
        (COLOR_SECTION, COLOR_SECTION)
    );
}

#[test]
fn a_drum_track_pad_changes_the_current_track() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, top(TOP_CUSTOM, 127));
    msg(&mut s);
    let out = acts(&mut s, pad(3, 0, 100));
    let kinds: Vec<ActKind> = out.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [ActKind::Select, ActKind::TrackOn]);
    assert_eq!(s.notes.track, 15);
    assert_eq!(msg(&mut s), "TRACK 16");
    assert!(s.hold_ms.is_some());
}

#[test]
fn a_note_held_in_a_step_mode_still_ends_after_the_mode_changes() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(act(&mut s, pad(1, 0, 100)).unwrap().kind, ActKind::NoteOn);
    s.tick(100);
    acts(&mut s, top(TOP_NOTE, 127));
    s.tick(150);
    acts(&mut s, top(TOP_NOTE, 0));
    assert_eq!(s.mode, Mode::Note);
    assert_eq!(act(&mut s, pad(1, 0, 0)).unwrap().kind, ActKind::NoteOff);
}

#[test]
fn the_playhead_comes_from_the_push() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    read_pages(&mut s, 4, true);
    s.tick(100);
    s.on_push(&[played(0, 4, 60), played(3, 5, 60)]);
    assert_eq!(colour(&s, 4, 7), COLOR_HEAD);
    assert_eq!(colour(&s, 5, 7), COLOR_OFF);
}

#[test]
fn the_playhead_and_the_flashes_reach_the_step_pads() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    read_pages(&mut s, 4, false);
    s.set_transport(true);
    s.set_beat(true, 2);
    assert_eq!(colour(&s, 2, 7), COLOR_PLAYHEAD);
    s.set_beat(false, 0);
    assert_eq!(colour(&s, 2, 7), COLOR_OFF);
    s.set_beat(true, 2);
    s.set_transport(false);
    assert_eq!(colour(&s, 2, 7), COLOR_OFF);
    s.tick(100);
    s.on_push(&[played(0, 3, 50)]);
    assert_eq!(colour(&s, 1, 0), crate::step::COLOR_TRACK_PLAYING);
    s.tick(100 + HEAD_MS);
    assert_eq!(colour(&s, 1, 0), COLOR_IN_SCALE);
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.step_kind, Kind::Drum);
    s.tick(1000);
    s.on_push(&[played(0, 3, 50)]);
    assert_eq!(colour(&s, 0, 3), crate::step::COLOR_TRACK_PLAYING);
    s.tick(1000 + HEAD_MS);
    assert_eq!(colour(&s, 0, 3), crate::step::COLOR_TRACK_CURRENT);
}

#[test]
fn release_acts_in_a_step_mode_end_the_keyboards_note() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, pad(1, 0, 100));
    let mut out = Vec::new();
    s.release_acts(&mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, ActKind::NoteOff);
}
