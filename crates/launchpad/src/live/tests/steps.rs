//! STEPS, STEP and the step tools (chord ops, STEP NOTES, STEP MUTE, GRID
//! SPEED), and how a Digitone without the step tools is told.

use super::super::types::{
    CMD_GRID, CMD_STEP, CMD_STEP_MUTE, CMD_STEP_NOTES, CMD_STEPS, State, StepOp,
};
use super::super::{Live, Lpcmd, StepEdit};
use super::{cmd_args, live, reply_to};

/// A STEPS answer: step i a note trig (0x0381) when `trigs[i]`, else 0x0300;
/// note 40 + i, vel 100, len 14.
fn steps_data(track: u8, page: u8, pages: u8, length: u8, trigs: &[bool; 16]) -> Vec<u8> {
    let mut d = vec![track, page, pages, length, 255, 0, track, 8];
    for (i, &t) in (0u8..).zip(trigs) {
        d.extend_from_slice(&[0x03, if t { 0x81 } else { 0 }, 40 + i, 100, 14, u8::from(t)]);
    }
    d
}

fn last(d: &Live) -> u16 {
    d.seq
}

#[test]
fn reading_a_page_of_steps() {
    let mut d = live(0);
    let trigs = [
        true, false, false, false, true, false, false, false, true, false, false, false, true,
        false, false, true,
    ];
    assert_eq!(
        cmd_args(&d.steps_read(10, 3, 1).unwrap()),
        [CMD_STEPS, 3, 1]
    );
    assert!(d.steps_read(10, 16, 0).is_none() && d.steps_read(10, 0, 8).is_none());
    assert!(d.steps_read(10, 0, 7).is_some());
    assert!(d.take_page().is_none());
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEPS, 0, &steps_data(3, 1, 4, 64, &trigs));
    let pg = d.take_page().unwrap();
    assert!(pg.track == 3 && pg.page == 1 && pg.pages == 4 && pg.length == 64);
    assert!(pg.step[0].trig == 1 && pg.step[1].trig == 0 && pg.step[4].trig == 1);
    assert!(pg.step[15].trig == 1 && pg.step[0].note == 40 && pg.step[15].note == 55);
    assert!(pg.step[2].vel == 100 && pg.step[2].len == 14);
    assert!(pg.step[0].notes == 1 && pg.step[1].notes == 0);
    assert!(d.take_page().is_none() && d.is_live());
}

#[test]
fn a_damaged_steps_answer_is_not_taken() {
    let mut d = live(0);
    let s = last(&d);
    let mut data = steps_data(3, 1, 4, 64, &[false; 16]);
    reply_to(&mut d, s, CMD_STEPS, 0, &data[..data.len() - 1]);
    assert!(d.take_page().is_none());
    data[0] = 16;
    reply_to(&mut d, s, CMD_STEPS, 0, &data);
    assert!(d.take_page().is_none());
    data[0] = 3;
    data[1] = 8;
    reply_to(&mut d, s, CMD_STEPS, 0, &data);
    assert!(d.take_page().is_none());
}

#[test]
fn the_loop_mask_and_the_loop_in_steps_trail_steps() {
    let mut d = live(0);
    let s = last(&d);
    let mut data = steps_data(2, 0, 8, 128, &[false; 16]);
    assert_eq!(data.len(), 104);
    reply_to(&mut d, s, CMD_STEPS, 0, &data); // an old build: none
    let pg = d.take_page().unwrap();
    assert!(pg.loop_mask == 0 && pg.loop_start == 0 && pg.loop_len == 0 && pg.pages == 8);
    data.push(0x06);
    reply_to(&mut d, s, CMD_STEPS, 0, &data); // the mask
    let pg = d.take_page().unwrap();
    assert!(pg.loop_mask == 0x06 && pg.loop_len == 0 && pg.step[15].note == 55);
    data.push(40);
    reply_to(&mut d, s, CMD_STEPS, 0, &data); // 106: no loop in steps yet
    assert_eq!(d.take_page().unwrap().loop_len, 0);
    data.push(24);
    reply_to(&mut d, s, CMD_STEPS, 0, &data); // 107: start 40, 24 steps
    let pg = d.take_page().unwrap();
    assert!(pg.loop_mask == 0x06 && pg.loop_start == 40 && pg.loop_len == 24);
    data.push(0);
    reply_to(&mut d, s, CMD_STEPS, 0, &data);
    assert_eq!(d.take_page().unwrap().loop_start, 40);
    data[104] = 0xF3;
    reply_to(&mut d, s, CMD_STEPS, 0, &data); // a full u8, as reported
    assert_eq!(d.take_page().unwrap().loop_mask, 0xF3);
}

#[test]
fn steps_give_the_muted_bit() {
    let mut d = live(0);
    let _ = d.steps_read(10, 1, 0).unwrap();
    let mut data = vec![0u8; 8 + 16 * 6];
    data[0] = 1;
    data[2] = 1;
    data[3] = 16;
    for i in 0..16 {
        data[8 + i * 6] = 0x03;
        data[8 + i * 6 + 1] = match i {
            3 | 7 => 0x85,
            5 => 0x84,
            _ => 0x81,
        };
        data[8 + i * 6 + 2] = 60;
    }
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEPS, 0, &data);
    let pg = d.take_page().unwrap();
    assert!(pg.step[0].trig == 1 && pg.step[0].muted == 0);
    assert!(pg.step[3].trig == 1 && pg.step[3].muted == 1 && pg.step[7].muted == 1);
    assert!(pg.step[5].trig == 0 && pg.step[5].muted == 1);
}

#[test]
fn editing_a_step() {
    let mut d = live(0);
    let m = d
        .step_edit(10, StepEdit::new(2, 17, StepOp::Note, 60, 255, 255))
        .unwrap();
    assert_eq!(cmd_args(&m), [CMD_STEP, 2, 17, 2, 60, 255, 255]);
    let m = d
        .step_edit(11, StepEdit::new(0, 0, StepOp::Trig, 0, 255, 255))
        .unwrap();
    assert_eq!(cmd_args(&m)[3], 1);
    let m = d
        .step_edit(12, StepEdit::new(15, 127, StepOp::Clear, 0, 255, 255))
        .unwrap();
    assert_eq!(cmd_args(&m)[1..4], [15, 127, 0]);
    assert!(
        d.step_edit(13, StepEdit::new(16, 0, StepOp::Trig, 0, 255, 255))
            .is_none()
    );
    assert!(
        d.step_edit(13, StepEdit::new(0, 128, StepOp::Trig, 0, 255, 255))
            .is_none()
    );
    assert!(
        d.step_edit(13, StepEdit::new(0, 0, StepOp::Note, 128, 255, 255))
            .is_none()
    );
    assert!(
        d.step_edit(13, StepEdit::new(0, 0, StepOp::Note, 60, 0, 255))
            .is_none()
    ); // velocity 0
    assert!(
        d.step_edit(13, StepEdit::new(0, 0, StepOp::Note, 60, 128, 255))
            .is_none()
    );
    assert!(
        d.step_edit(13, StepEdit::new(0, 0, StepOp::Note, 60, 100, 128))
            .is_none()
    );
    assert!(
        d.step_edit(13, StepEdit::new(0, 0, StepOp::Note, 60, 100, 127))
            .is_some()
    );
}

#[test]
fn adding_a_chord_note_and_a_build_that_cannot() {
    let mut d = live(0);
    let m = d
        .step_edit(10, StepEdit::new(2, 17, StepOp::Add, 64, 255, 255))
        .unwrap();
    assert!(d.chord_ok() && cmd_args(&m)[..5] == [CMD_STEP, 2, 17, 3, 64]);
    assert_eq!(d.chord_seq, d.seq);
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 5, &[]); // queue full: that write only
    assert!(d.chord_ok() && d.step_busy() == 1);
    let _ = d.step_edit(11, StepEdit::new(2, 17, StepOp::Note, 60, 255, 255));
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 2, &[]); // an op 2 refused: not the chord's
    assert!(d.chord_ok() && d.step_refused == 1);
    let m = d
        .step_edit(12, StepEdit::new(2, 17, StepOp::Remove, 67, 255, 255))
        .unwrap();
    assert!(cmd_args(&m)[3] == 4 && d.chord_seq == d.seq);
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 2, &[]); // a build without the chord ops
    assert!(!d.chord_ok() && d.is_live() && d.step_refused == 2);
    assert!(
        d.step_edit(13, StepEdit::new(2, 17, StepOp::Add, 67, 255, 255))
            .is_none()
    );
    assert!(
        d.step_edit(13, StepEdit::new(2, 17, StepOp::Note, 67, 255, 255))
            .is_some()
    );
}

#[test]
fn a_full_chord_is_a_refusal_not_a_missing_build() {
    let mut d = live(0);
    let _ = d
        .step_edit(10, StepEdit::new(2, 17, StepOp::Add, 64, 255, 255))
        .unwrap();
    assert_eq!(d.lpcmd(), Lpcmd::Unknown);
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 0, &[]);
    assert!(d.lpcmd() == Lpcmd::Yes && d.chord_ok() && d.chord_full() == 0);
    let m = d
        .step_edit(11, StepEdit::new(2, 17, StepOp::Add, 67, 255, 255))
        .unwrap();
    assert_eq!(cmd_args(&m)[3..5], [3, 67]);
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 2, &[]);
    assert!(d.chord_ok() && d.chord_full() == 1 && d.step_refused == 1 && d.is_live());
    let _ = d
        .step_edit(12, StepEdit::new(2, 17, StepOp::Add, 68, 255, 255))
        .unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 2, &[]);
    assert!(d.chord_ok() && d.chord_full() == 2);
    let _ = d.step_edit(13, StepEdit::new(2, 17, StepOp::Note, 60, 255, 255));
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 2, &[]);
    assert!(d.chord_ok() && d.chord_full() == 2 && d.step_refused == 3);
}

#[test]
fn step_notes_read_and_answer() {
    let mut d = live(0);
    assert_eq!(
        cmd_args(&d.step_notes_read(10, 4, 33).unwrap()),
        [CMD_STEP_NOTES, 4, 33]
    );
    assert!(d.step_notes_read(11, 16, 0).is_none() && d.step_notes_read(11, 0, 128).is_none());
    assert!(d.take_step_notes().is_none());
    let s = last(&d);
    let three = [4, 33, 3, 60, 100, 14, 64, 255, 255, 67, 90, 20];
    reply_to(&mut d, s, CMD_STEP_NOTES, 0, &three);
    assert_eq!(d.lpcmd(), Lpcmd::Yes);
    let sn = d.take_step_notes().unwrap();
    assert!(d.take_step_notes().is_none());
    assert!(sn.track == 4 && sn.step == 33 && sn.n == 3);
    assert!(sn.note[0] == 60 && sn.vel[0] == 100 && sn.len[0] == 14);
    assert!(sn.note[1] == 64 && sn.vel[1] == 255 && sn.len[1] == 255);
    assert!(sn.note[2] == 67 && sn.len[2] == 20);
    reply_to(&mut d, s, CMD_STEP_NOTES, 0, &[4, 33, 0]); // no trig
    let sn = d.take_step_notes().unwrap();
    assert!(sn.n == 0 && sn.note[0] == 0);
    let mut full = vec![4, 33, 8];
    for i in 0..8 {
        full.extend_from_slice(&[50 + i, 100, 14]);
    }
    reply_to(&mut d, s, CMD_STEP_NOTES, 0, &full);
    let sn = d.take_step_notes().unwrap();
    assert!(sn.n == 8 && sn.note[7] == 57);
    reply_to(&mut d, s, CMD_STEP_NOTES, 0, &full[..3 + 3 * 7]); // short for its count
    assert!(d.take_step_notes().is_none());
    full[2] = 9;
    reply_to(&mut d, s, CMD_STEP_NOTES, 0, &full); // 9 notes: not a chord
    assert!(d.take_step_notes().is_none() && d.notes_ok() && d.is_live());
    reply_to(&mut d, s, CMD_STEP_NOTES, 7, &[]); // REMOTE CONTROL off: the state's
    assert!(d.notes_ok() && d.state() == State::RemoteOff);
}

#[test]
fn step_notes_refused_by_an_older_build() {
    let mut d = live(0);
    let _ = d.step_notes_read(10, 0, 0).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_NOTES, 2, &[]);
    assert!(!d.notes_ok() && !d.chord_ok() && d.lpcmd() == Lpcmd::No);
    assert!(d.is_live() && d.can_play() && d.step_refused == 1);
    assert!(d.step_notes_read(11, 0, 0).is_none());
    assert!(
        d.step_edit(12, StepEdit::new(0, 0, StepOp::Add, 60, 255, 255))
            .is_none()
    );
    assert!(
        d.step_edit(13, StepEdit::new(0, 0, StepOp::Note, 60, 255, 255))
            .is_some()
    );
    let mut d = live(0); // a Digitone that showed it has them: that request's
    let _ = d
        .step_edit(10, StepEdit::new(0, 0, StepOp::Add, 60, 255, 255))
        .unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 0, &[]);
    let _ = d.step_notes_read(11, 0, 0).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_NOTES, 2, &[]);
    assert!(d.chord_ok() && d.lpcmd() == Lpcmd::Yes && !d.notes_ok() && d.is_live());
}

#[test]
fn step_mute_request_and_its_refusals() {
    let mut d = live(0);
    let m = d.step_mute(10, 2, 17, 1).unwrap();
    assert!(cmd_args(&m) == [CMD_STEP_MUTE, 2, 17, 1] && d.mute_seq == d.seq);
    assert!(d.step_mute(11, 16, 0, 1).is_none() && d.step_mute(11, 0, 128, 1).is_none());
    assert!(d.step_mute(11, 0, 0, 2).is_none());
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_MUTE, 0, &[2, 17, 1, 0]);
    assert!(d.lpcmd() == Lpcmd::Yes && d.mute_ok() && d.step_refused == 0);
    let _ = d.step_mute(12, 2, 18, 1).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_MUTE, 2, &[]); // no trig: that write only
    assert!(d.mute_ok() && d.mute_refused == 1 && d.step_refused == 1 && d.is_live());
    let _ = d.step_mute(13, 2, 18, 0).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_MUTE, 5, &[]);
    assert!(d.mute_ok() && d.step_busy() == 1);

    let mut d = live(0); // not known to have them: "no STEP MUTE" for good
    let _ = d.step_mute(10, 2, 17, 1).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_MUTE, 2, &[]);
    assert!(!d.mute_ok() && d.mute_refused == 0 && d.lpcmd() == Lpcmd::Unknown);
    assert!(d.is_live() && d.can_play() && d.step_mute(11, 2, 17, 1).is_none());
    assert!(
        d.step_edit(12, StepEdit::new(2, 17, StepOp::Note, 60, 255, 255))
            .is_some()
            && d.chord_ok()
    );

    let mut d = live(0); // a refused STEP NOTES probe takes it too
    let _ = d.step_notes_read(10, 0, 0).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_NOTES, 2, &[]);
    assert!(!d.mute_ok() && d.step_mute(11, 2, 17, 1).is_none());

    let mut d = live(0);
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP_MUTE, 4, &[]); // not live: live control's
    assert!(d.mute_ok() && !d.is_live());
}

#[test]
fn grid_speed_read_set_and_the_probe() {
    let mut d = live(0);
    let m = d.probe_grid(10, 3).unwrap();
    assert!(cmd_args(&m) == [CMD_GRID, 3] && d.grid_probed);
    assert!(d.probe_grid(11, 3).is_none()); // once a connection
    assert!(d.grid_read(12, 16).is_none() && d.grid_set(12, 16, 0).is_none());
    assert!(d.grid_set(12, 0, 4).is_none());
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 0, &[3, 1, 4, 0]);
    let g = d.take_grid().unwrap();
    assert!(d.lpcmd() == Lpcmd::Yes && g.track == 3 && g.grid == 1 && g.speed == 4 && g.mode == 0);
    assert!(d.take_grid().is_none());
    assert_eq!(cmd_args(&d.grid_set(13, 3, 2).unwrap()), [CMD_GRID, 3, 2]);
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 0, &[3, 1, 4, 0]); // a set's answer: the old value
    assert!(d.take_grid().is_none());
    let _ = d.grid_read(14, 3).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 0, &[3, 3, 0, 1]);
    let g = d.take_grid().unwrap();
    assert!(g.grid == 3 && g.speed == 0 && g.mode == 1);
    let _ = d.grid_read(15, 3).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 0, &[3, 255, 3, 1]);
    let g = d.take_grid().unwrap();
    assert!(g.grid == 255 && g.speed == 3);
    let _ = d.grid_read(16, 3).unwrap();
    let s = last(&d);
    reply_to(
        &mut d,
        super::super::seq::next(s),
        CMD_GRID,
        0,
        &[3, 255, 3, 1],
    );
    reply_to(&mut d, s, CMD_GRID, 0, &[3, 255, 3]); // short
    reply_to(&mut d, s, CMD_GRID, 0, &[3, 1, 4, 2]); // a mode that is neither
    assert!(d.take_grid().is_none() && d.is_live());
    let _ = d.grid_set(17, 3, 0).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 5, &[]);
    assert!(d.grid_busy == 1 && d.grid_ok() && d.is_live());
    let _ = d.grid_set(18, 3, 0).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 2, &[]); // a Digitone that has it: that request's
    assert!(d.grid_ok() && d.grid_refused == 1 && d.lpcmd() == Lpcmd::Yes && d.is_live());
    reply_to(&mut d, s, CMD_GRID, 7, &[]);
    assert!(d.grid_ok() && d.state() == State::RemoteOff);
}

#[test]
fn grid_speed_refused_by_an_older_build_takes_the_step_tools_with_it() {
    let mut d = live(0);
    let _ = d.probe_grid(10, 0).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 2, &[]);
    assert!(d.lpcmd() == Lpcmd::No && !d.grid_ok() && !d.chord_ok());
    assert!(!d.notes_ok() && !d.mute_ok() && d.is_live() && d.can_play());
    assert!(d.grid_read(11, 0).is_none() && d.grid_set(11, 0, 1).is_none());
    assert!(d.step_notes_read(11, 0, 0).is_none() && d.step_mute(11, 0, 0, 1).is_none());
    assert!(
        d.step_edit(11, StepEdit::new(0, 0, StepOp::Add, 60, 255, 255))
            .is_none()
    );
    assert!(
        d.step_edit(11, StepEdit::new(0, 0, StepOp::Note, 60, 255, 255))
            .is_some()
    );
    assert!(d.steps_read(11, 0, 0).is_some());
    let mut d = live(0); // a set refused before any probe answer: the same
    let _ = d.grid_set(10, 0, 1).unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_GRID, 2, &[]);
    assert!(d.lpcmd() == Lpcmd::No && !d.grid_ok() && !d.chord_ok());
    assert!(!d.mute_ok() && !d.notes_ok());
}

#[test]
fn steps_need_live_control() {
    let mut d = Live::new();
    assert!(d.steps_read(0, 0, 0).is_none());
    assert!(
        d.step_edit(0, StepEdit::new(0, 0, StepOp::Trig, 0, 255, 255))
            .is_none()
    );
}

#[test]
fn a_refused_or_full_step_request_changes_nothing_else() {
    let mut d = live(0);
    let _ = d
        .step_edit(10, StepEdit::new(0, 0, StepOp::Trig, 0, 255, 255))
        .unwrap();
    let s = last(&d);
    reply_to(&mut d, s, CMD_STEP, 5, &[]);
    assert!(d.step_busy() == 1 && d.is_live());
    reply_to(&mut d, s, CMD_STEP, 2, &[]);
    assert!(d.step_refused == 1 && d.is_live() && d.can_play());
    reply_to(&mut d, s, CMD_STEPS, 2, &[]);
    assert!(d.step_refused == 2 && d.is_live());
    reply_to(&mut d, s, CMD_STEP, 4, &[]); // live control ended: the state's
    assert!(!d.is_live());
}
