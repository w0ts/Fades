//! Delete and Record (scenes 4 and 8), and Record held.

use super::*;
use crate::live::types::{Page, REC_ARMED, REC_RECORDING, StepOp};
use crate::surface::record::Stage;

fn rh_page(track: u8, page: u8, pages: u8, trigs: u16) -> Page {
    let mut p = Page {
        track,
        page,
        pages,
        length: pages * 16,
        ..Page::default()
    };
    for (i, st) in p.step.iter_mut().enumerate() {
        st.trig = u8::from((trigs >> i) & 1 != 0);
    }
    p
}

/// The pump every 20 ms from `from` to `until`: what it asked.
fn rh_run(s: &mut Surface, from: u32, until: u32) -> Vec<Act> {
    let mut all = Vec::new();
    for t in (from..=until).step_by(20) {
        s.tick(t);
        s.pump_acts(&mut all);
    }
    all
}

#[test]
fn the_delete_scene_button_is_held() {
    let mut s = fresh();
    assert_eq!(side_colour(&s, SIDE_DELETE), PINK_THIRD);
    assert_eq!(side_colour(&s, SIDE_RECORD), RED_THIRD);
    acts(&mut s, top(TOP_RIGHT, 127));
    assert_eq!(s.notes.track, 1);
    msg(&mut s);
    let a = act(&mut s, side(SIDE_DELETE, 127)).unwrap();
    assert_eq!((a.kind, a.track, a.vel), (ActKind::Erase, 1, 1));
    assert_eq!(msg(&mut s), TXT_DELETE);
    assert!(TXT_DELETE.len() <= 20);
    assert_eq!(side_colour(&s, SIDE_DELETE), PINK);
    empty(&acts(&mut s, side(SIDE_DELETE, 127)));
    acts(&mut s, top(TOP_RIGHT, 127));
    assert_eq!(s.notes.track, 2);
    let a = act(&mut s, side(SIDE_DELETE, 0)).unwrap();
    assert_eq!((a.kind, a.track, a.vel), (ActKind::Erase, 1, 0));
    assert_eq!(side_colour(&s, SIDE_DELETE), PINK_THIRD);
    empty(&acts(&mut s, side(SIDE_DELETE, 0)));
}

#[test]
fn delete_in_a_step_mode_in_the_mixer_and_without_live_control() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    let a = act(&mut s, side(SIDE_DELETE, 127)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::Erase, 1));
    acts(&mut s, top(TOP_CAPTURE, 127));
    let a = act(&mut s, side(SIDE_DELETE, 0)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::Erase, 0));
    empty(&acts(&mut s, side(SIDE_DELETE, 127)));
    assert_eq!(s.mix.view(), crate::mixer::View::Rev);

    let mut b = fresh_in(State::RemoteOff);
    msg(&mut b);
    empty(&acts(&mut b, side(SIDE_DELETE, 127)));
    assert!(b.erase.is_none());
    assert_ne!(msg(&mut b), "");
}

#[test]
fn delete_ends_when_the_launchpad_goes_away() {
    let mut s = fresh();
    assert_eq!(acts(&mut s, side(SIDE_DELETE, 127)).len(), 1);
    assert!(s.erase.is_some());
    let mut out = Vec::new();
    s.release_acts(&mut out);
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].kind, out[0].vel), (ActKind::Erase, 0));
    assert!(s.erase.is_none());
    out.clear();
    s.release_acts(&mut out);
    empty(&out);
}

#[test]
fn the_record_button() {
    let mut s = fresh();
    s.tick(1000);
    assert_eq!(side_colour(&s, SIDE_RECORD), RED_THIRD);
    msg(&mut s);
    let a = act(&mut s, side(SIDE_RECORD, 127)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::Record, 1));
    assert_eq!(msg(&mut s), "RECORD ON");
    assert_eq!(side_colour(&s, SIDE_RECORD), RED);
    empty(&acts(&mut s, side(SIDE_RECORD, 0)));
    s.set_record(true, Some(0), 0);
    assert_eq!(side_colour(&s, SIDE_RECORD), RED);
    s.tick(1000 + RECORD_HOLD_MS);
    s.set_record(true, Some(REC_ARMED), 0);
    assert_eq!(side_colour(&s, SIDE_RECORD), RED);
    s.set_record(true, Some(REC_RECORDING | REC_ARMED), 0);
    assert!(s.rec.on);
    s.set_record(true, Some(0), 0);
    assert!(!s.rec.on);
    s.set_record(true, Some(REC_ARMED), 0);
    assert!(s.rec.on);
    let a = act(&mut s, side(SIDE_RECORD, 127)).unwrap();
    assert_eq!(a.vel, 0);
    assert_eq!(msg(&mut s), "RECORD OFF");
    s.tick(5000);
    s.set_record(true, None, 0);
    assert!(!s.rec.on);
    acts(&mut s, side(SIDE_RECORD, 127));
    s.tick(9000);
    s.set_record(true, None, 0);
    assert!(s.rec.on);
    msg(&mut s);
    s.set_record(true, None, 1);
    assert!(!s.rec.on);
    assert_eq!(msg(&mut s), "GRID/STEP REC IS ON");
    s.set_record(true, None, 1);
    assert_eq!(msg(&mut s), "");
    s.set_record(true, None, 0);
    assert_eq!(msg(&mut s), "");
    s.set_record(false, None, 0);
    assert_eq!(msg(&mut s), "RECORD: DN2 TOO OLD");
    assert_eq!(side_colour(&s, SIDE_RECORD), 0);
    empty(&acts(&mut s, side(SIDE_RECORD, 127)));
    assert_eq!(msg(&mut s), "RECORD: DN2 TOO OLD");

    let mut b = fresh_in(State::RemoteOff);
    msg(&mut b);
    empty(&acts(&mut b, side(SIDE_RECORD, 127)));
    assert!(!b.rec.on);
    assert_ne!(msg(&mut b), "");

    let mut c = fresh();
    acts(&mut c, top(TOP_CUSTOM, 127));
    let a = act(&mut c, side(SIDE_RECORD, 127)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::Record, 1));
    acts(&mut c, top(TOP_CAPTURE, 127));
    empty(&acts(&mut c, side(SIDE_RECORD, 127)));
}

#[test]
fn record_held_a_tap_only_arms() {
    let mut s = fresh();
    s.tick(1000);
    let a = act(&mut s, side(SIDE_RECORD, 127)).unwrap();
    assert_eq!((a.kind, a.vel, s.rec.on), (ActKind::Record, 1, true));
    s.tick(1300);
    empty(&acts(&mut s, side(SIDE_RECORD, 0)));
    empty(&rh_run(&mut s, 1300, 6000));
    assert!(s.rec.on);
    assert_eq!(s.rh.stage, Stage::None);
    assert_eq!((RECHOLD_ARM_MS, RECHOLD_CLEAR_MS), (700, 1300));
}

#[test]
fn record_held_rings_then_clears() {
    let mut s = fresh();
    s.tick(1000);
    acts(&mut s, top(TOP_RIGHT, 127));
    assert_eq!(s.notes.track, 1);
    s.tick(1100);
    msg(&mut s);
    assert_eq!(act(&mut s, side(SIDE_RECORD, 127)).unwrap().vel, 1);
    assert!(s.rec.on);
    msg(&mut s);
    empty(&rh_run(&mut s, 1120, 1790));
    assert_eq!((s.rec.on, s.rh.stage), (true, Stage::Down));
    let all = rh_run(&mut s, 1800, 1800);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].kind, all[0].vel), (ActKind::Record, 0));
    assert_eq!((s.rec.on, s.rh.stage), (false, Stage::Ring));
    assert_eq!(msg(&mut s), "CLEAR T2 ........");
    assert_eq!(s.step_wanted(), [0]);
    s.on_page(&rh_page(1, 0, 4, 0x1111));
    assert_eq!(s.step_wanted(), [1, 2, 3]);
    s.on_page(&rh_page(1, 1, 4, 0x0001));
    s.on_page(&rh_page(0, 2, 4, 0xFFFF));
    s.on_page(&rh_page(1, 2, 4, 0));
    s.on_page(&rh_page(1, 3, 4, 0x8000));
    empty(&s.step_wanted());
    empty(&rh_run(&mut s, 1820, 2100));
    assert_eq!(msg(&mut s), "CLEAR T2 #.......");
    empty(&rh_run(&mut s, 2120, 2400));
    assert_eq!(msg(&mut s), "CLEAR T2 ###.....");
    empty(&rh_run(&mut s, 2120, 3090));
    assert_eq!(s.rh.stage, Stage::Ring);
    let mut all = rh_run(&mut s, 3100, 3100);
    assert_eq!(msg(&mut s), "T2 CLEARED");
    assert_eq!(s.rh.stage, Stage::Clearing);
    assert!((1..=RECHOLD_CHUNK).contains(&all.len()));
    all.extend(rh_run(&mut s, 3120, 4000));
    let clear = StepOp::Clear as u8;
    assert!(all.iter().all(|a| a.kind == ActKind::Step
        && a.op == clear
        && a.track == 1
        && a.vel == 255
        && a.len == 255));
    let steps: Vec<u8> = all.iter().map(|a| a.step).collect();
    assert_eq!(steps, [0, 4, 8, 12, 16, 63]);
    assert_eq!(s.rh.stage, Stage::Done);
    empty(&rh_run(&mut s, 4020, 5000));
    empty(&acts(&mut s, side(SIDE_RECORD, 0)));
    assert_eq!(s.rh.stage, Stage::None);
}

#[test]
fn record_held_let_go_before_the_end_cancels() {
    let mut s = fresh();
    s.tick(1000);
    acts(&mut s, side(SIDE_RECORD, 127));
    assert_eq!(rh_run(&mut s, 1020, 1900).len(), 1);
    assert_eq!((s.rh.stage, s.rec.on), (Stage::Ring, false));
    empty(&rh_run(&mut s, 1920, 2500));
    empty(&acts(&mut s, side(SIDE_RECORD, 0)));
    assert_eq!(s.rh.stage, Stage::None);
    empty(&rh_run(&mut s, 2520, 8000));

    s.tick(9000);
    acts(&mut s, side(SIDE_RECORD, 127));
    assert_eq!(rh_run(&mut s, 9020, 9800).len(), 1);
    assert_eq!(s.rh.stage, Stage::Ring);
    acts(&mut s, top(TOP_RIGHT, 127));
    empty(&rh_run(&mut s, 9820, 12000));
    assert_eq!(s.rh.stage, Stage::Done);
    empty(&acts(&mut s, side(SIDE_RECORD, 0)));
    assert_eq!(s.rh.stage, Stage::None);

    s.tick(13000);
    s.rec.on = true;
    let a = act(&mut s, side(SIDE_RECORD, 127)).unwrap();
    assert_eq!((a.vel, s.rec.on), (0, false));
    let all = rh_run(&mut s, 13020, 13800);
    assert_eq!(all.len(), 1);
    assert_eq!(
        (all[0].kind, all[0].vel, s.rec.on),
        (ActKind::Record, 1, true)
    );
}

#[test]
fn record_held_writes_in_chunks_and_sends_refused_ones_again() {
    let mut s = fresh();
    s.tick(1000);
    acts(&mut s, side(SIDE_RECORD, 127));
    rh_run(&mut s, 1020, 1800);
    for p in 0..4 {
        s.on_page(&rh_page(0, p, 4, 0xFFFF));
    }
    let mut all = rh_run(&mut s, 1720, 3000);
    assert_eq!((all.len(), s.rh.stage), (6, Stage::Clearing));
    s.set_step_busy(2);
    let mut t = 3120;
    while t < 4600 && s.rh.stage == Stage::Clearing {
        s.tick(t);
        let mut c = Vec::new();
        s.pump_acts(&mut c);
        assert!(c.len() <= RECHOLD_CHUNK);
        all.extend(c);
        t += 20;
    }
    assert_eq!((all.len(), s.rh.stage), (66, Stage::Done));
    assert_eq!((all[6].step, all[7].step), (4, 5));
    assert_eq!((all[65].step, all[64].step), (63, 62));

    let mut b = fresh();
    b.tick(1000);
    acts(&mut b, side(SIDE_RECORD, 127));
    rh_run(&mut b, 1020, 1800);
    for p in 0..2 {
        b.on_page(&rh_page(0, p, 2, 0));
    }
    empty(&rh_run(&mut b, 1820, 4000));
    assert_eq!(b.rh.stage, Stage::Done);
    assert_eq!(msg(&mut b), "T1 CLEARED");

    let mut c = fresh();
    c.tick(1000);
    acts(&mut c, side(SIDE_RECORD, 127));
    assert_eq!(rh_run(&mut c, 1020, 9000).len(), 1);
    assert_eq!(c.rh.stage, Stage::Done);
}
