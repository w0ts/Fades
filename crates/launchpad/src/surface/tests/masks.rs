//! Mute, Solo and the grid speed on the Digitone; a refused chord.

use super::*;
use crate::live::types::{Mixer as MixerAnswer, StepOp};
use crate::step::{COLOR_MUTED, COLOR_TRACK_CURRENT as STEP_TRACK_CURRENT, Kind};

fn mixer_with(mute: u32, solo: u32) -> MixerAnswer {
    MixerAnswer {
        mute,
        solo,
        ..MixerAnswer::default()
    }
}

fn mute_act(s: &mut Surface, x: u8, y: u8) -> (ActKind, u8, u8, u8) {
    let a = act(s, pad(x, y, 127)).unwrap();
    acts(s, pad(x, y, 0));
    (a.kind, a.op, a.note, a.step)
}

#[test]
fn the_buttons_and_their_colours() {
    assert_eq!((SIDE_GRID, SIDE_MUTE, SIDE_SOLO), (2, 5, 6));
    assert_eq!(
        (COLOR_MUTE, COLOR_MUTE_DIM, COLOR_SOLO, COLOR_SOLO_DIM),
        (13, 15, 45, 47)
    );
    assert_eq!((COLOR_GRID, COLOR_GRID_DIM), (48, 51));
    assert_eq!((COLOR_MUTED_PAD, COLOR_MUTED_CURRENT), (7, 6));
}

#[test]
fn mute_and_solo_wait_for_the_masks() {
    let mut s = fresh();
    s.tick(1000);
    msg(&mut s);
    s.set_grid_ok(false);
    assert_eq!(side_colour(&s, SIDE_GRID), 0);
    empty(&acts(&mut s, side(SIDE_GRID, 127)));
    assert_eq!(msg(&mut s), "");
    s.set_grid_ok(true);
    assert_eq!(side_colour(&s, SIDE_GRID), COLOR_GRID_DIM);
    assert!(s.masks_wanted());
    assert_eq!(side_colour(&s, SIDE_MUTE), COLOR_MUTE_DIM);
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO_DIM);
    empty(&acts(&mut s, side(SIDE_MUTE, 127)));
    assert!(s.mute_on);
    empty(&acts(&mut s, pad(1, 1, 127)));
    assert_eq!(msg(&mut s), "DN2 NOT READY");
    acts(&mut s, pad(1, 1, 0));
    acts(&mut s, side(SIDE_MUTE, 0));
    assert!(!s.mute_on);
    s.tick(4000);
    empty(&acts(&mut s, side(SIDE_SOLO, 127)));
    assert_eq!(msg(&mut s), "DN2 NOT READY");
}

/// Live at 4 s, track 3 muted.
fn masks_known() -> Surface {
    let mut s = fresh();
    s.tick(4000);
    s.on_mixer(&mixer_with(0x4, 0));
    msg(&mut s);
    s
}

#[test]
fn mute_held_in_note_mode_mutes_track_pads() {
    let mut s = masks_known();
    empty(&acts(&mut s, side(SIDE_MUTE, 127)));
    assert_eq!(side_colour(&s, SIDE_MUTE), COLOR_MUTE);
    assert_eq!(colour(&s, 0, 1), COLOR_TRACK_CURRENT);
    assert_eq!(colour(&s, 1, 1), COLOR_TRACK_IDLE);
    assert_eq!(colour(&s, 2, 1), COLOR_MUTED_PAD);
    assert_eq!(
        (colour(&s, 0, 0), colour(&s, 7, 0)),
        (COLOR_TRACK_IDLE, COLOR_TRACK_IDLE)
    );
    assert_eq!(mute_act(&mut s, 1, 1), (ActKind::Mute, 0, 0x06, 0));
    assert_eq!(msg(&mut s), "MUTE TRACK 2");
    assert_eq!(colour(&s, 1, 1), COLOR_MUTED_PAD);
    assert_eq!(mute_act(&mut s, 1, 1).2, 0x04);
    assert_eq!(msg(&mut s), "UNMUTE TRACK 2");
    assert_eq!(colour(&s, 1, 1), COLOR_TRACK_IDLE);
    assert_eq!(mute_act(&mut s, 0, 0), (ActKind::Mute, 0, 0x04, 0x01));
    assert_eq!(msg(&mut s), "MUTE TRACK 9");
    assert_eq!(act(&mut s, pad(3, 4, 127)).unwrap().kind, ActKind::NoteOn);
    acts(&mut s, pad(3, 4, 0));
    acts(&mut s, side(SIDE_MUTE, 0));
    assert!(!s.mute_on);
    assert_ne!(colour(&s, 0, 0), COLOR_MUTED_PAD);
    assert_eq!(act(&mut s, pad(1, 1, 127)).unwrap().kind, ActKind::NoteOn);
}

#[test]
fn solo_is_a_tap_on_the_current_track() {
    let mut s = masks_known();
    let a = act(&mut s, side(SIDE_SOLO, 127)).unwrap();
    assert_eq!((a.kind, a.op, a.note, a.step), (ActKind::Mute, 1, 0x01, 0));
    assert_eq!(msg(&mut s), "SOLO TRACK 1");
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO);
    empty(&acts(&mut s, side(SIDE_SOLO, 0)));
    let a = act(&mut s, side(SIDE_SOLO, 127)).unwrap();
    assert_eq!((a.op, a.note), (1, 0));
    assert_eq!(msg(&mut s), "UNSOLO TRACK 1");
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO_DIM);
    acts(&mut s, side(SIDE_SOLO, 0));
    s.notes.track = 4;
    assert_eq!(act(&mut s, side(SIDE_SOLO, 127)).unwrap().note, 0x10);
    assert_eq!(msg(&mut s), "SOLO TRACK 5");
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO);
    s.notes.track = 0;
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO_DIM);
    acts(&mut s, side(SIDE_SOLO, 0));
    s.set_mixer_writes(false);
    s.tick(9000);
    empty(&acts(&mut s, side(SIDE_SOLO, 127)));
    assert_eq!(msg(&mut s), "MIXER READ ONLY");
}

#[test]
fn mute_in_the_drum_step_mode_and_step_mutes() {
    let mut s = masks_known();
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.step_kind, Kind::Drum);
    assert_eq!(colour(&s, 0, 3), STEP_TRACK_CURRENT);
    assert_eq!(colour(&s, 2, 3), COLOR_MUTED);
    acts(&mut s, side(SIDE_MUTE, 127));
    assert_eq!(mute_act(&mut s, 1, 3), (ActKind::Mute, 0, 0x06, 0));
    assert_eq!(s.notes.track, 0);
    assert_eq!(msg(&mut s), "MUTE TRACK 2");
    assert_eq!(colour(&s, 1, 3), COLOR_MUTED);
    assert_eq!(mute_act(&mut s, 1, 3).2, 0x04);
    s.notes.track = 2;
    assert_eq!(colour(&s, 2, 3), COLOR_MUTED_CURRENT);
    s.notes.track = 0;
    super::steps::read_pages(&mut s, 1, true);
    s.tick(12000);
    s.set_step_mute(false);
    empty(&acts(&mut s, pad(0, 7, 127)));
    assert_eq!(msg(&mut s), "NO STEP MUTE");
    acts(&mut s, pad(0, 7, 0));
    s.set_step_mute(true);
    s.tick(13000);
    let a = act(&mut s, pad(0, 7, 127)).unwrap();
    assert_eq!(
        (a.kind, a.track, a.step, a.op),
        (ActKind::StepMute, 0, 0, 1)
    );
    assert_eq!(msg(&mut s), "");
    acts(&mut s, pad(0, 7, 0));
    let a = act(&mut s, pad(0, 7, 127)).unwrap();
    assert_eq!((a.kind, a.step, a.op), (ActKind::StepMute, 0, 0));
    acts(&mut s, pad(0, 7, 0));
    empty(&acts(&mut s, pad(1, 7, 127)));
    assert_eq!(msg(&mut s), "");
    acts(&mut s, pad(1, 7, 0));
    acts(&mut s, side(SIDE_MUTE, 0));
    let a = act(&mut s, pad(0, 7, 127)).unwrap();
    assert_eq!((a.kind, a.op), (ActKind::Step, StepOp::Clear as u8));
}

#[test]
fn mute_held_into_the_mixer_or_away_lets_go() {
    let mut s = masks_known();
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, side(SIDE_MUTE, 127));
    acts(&mut s, top(TOP_CAPTURE, 127));
    assert!(s.mode == Mode::Mixer && s.mute_on);
    acts(&mut s, side(SIDE_MUTE, 0));
    assert!(!s.mute_on);
    empty(&acts(&mut s, side(SIDE_MUTE, 127)));
    assert!(!s.mute_on);
    acts(&mut s, side(SIDE_MUTE, 0));
    acts(&mut s, top(TOP_NOTE, 127));
    acts(&mut s, top(TOP_NOTE, 0));
    acts(&mut s, side(SIDE_MUTE, 127));
    assert!(s.mute_on);
    let mut out = Vec::new();
    s.release_acts(&mut out);
    assert!(!s.mute_on);
}

#[test]
fn grid_speed_for_all_tracks_or_one() {
    let mut s = fresh();
    s.tick(1000);
    msg(&mut s);
    assert_eq!(s.grid_due(), None);
    let a = act(&mut s, side(SIDE_GRID, 127)).unwrap();
    assert_eq!((a.kind, a.track, a.note), (ActKind::Grid, 0, GRID_16));
    assert_eq!(msg(&mut s), "GRID 1/16");
    acts(&mut s, side(SIDE_GRID, 0));
    s.on_grid(0, GRID_8, 0);
    assert!(s.grid.value == GRID_8 && s.grid.all && s.grid.have);
    assert_eq!(act(&mut s, side(SIDE_GRID, 127)).unwrap().note, GRID_16);
    assert_eq!(msg(&mut s), "GRID 1/16 ALL");
    acts(&mut s, side(SIDE_GRID, 0));
    s.notes.track = 3;
    assert_eq!(s.grid_due(), None);
    s.on_grid(3, GRID_32, 1);
    assert!(s.grid.value == GRID_32 && !s.grid.all && s.grid.track == 3);
    let a = act(&mut s, side(SIDE_GRID, 127)).unwrap();
    assert_eq!((a.track, a.note), (3, GRID_4));
    assert_eq!(msg(&mut s), "GRID 1/4");
    acts(&mut s, side(SIDE_GRID, 0));
    s.on_grid(0, 0, 1);
    assert_eq!((s.grid.value, s.grid.track), (GRID_4, 3));
    assert_eq!(s.grid_due(), None);
    s.notes.track = 6;
    assert_eq!(s.grid_due(), Some(6));
    assert_eq!(s.grid_due(), None);
    s.on_grid(6, GRID_OTHER, 1);
    assert_eq!(s.grid.value, GRID_OTHER);
    assert_eq!(s.grid_due(), None);
    let a = act(&mut s, side(SIDE_GRID, 127)).unwrap();
    assert_eq!((a.track, a.note), (6, GRID_16));
    assert_eq!(msg(&mut s), "GRID 1/16");
    acts(&mut s, side(SIDE_GRID, 0));
    s.set_live(State::NoLive, false, false);
    s.notes.track = 8;
    assert_eq!(s.grid_due(), None);
    assert!(!s.grid.have);
    s.set_live(State::Live, true, true);
    assert_eq!(s.grid_due(), None);
    s.on_grid(8, 2, 1);
    let reads = (2000..62_000)
        .filter(|&t| {
            s.tick(t);
            s.grid_due().is_some()
        })
        .count();
    assert_eq!(reads, 0);
}

#[test]
fn a_division_the_pads_do_not_know_is_other() {
    let mut s = fresh();
    s.set_grid(77);
    assert_eq!(s.grid.value, GRID_OTHER);
    s.set_grid(GRID_32);
    assert_eq!(s.grid.value, GRID_32);
}

#[test]
fn a_chord_refused_as_full_says_chord_full_once_per_refusal() {
    let mut s = fresh();
    s.tick(1000);
    msg(&mut s);
    s.set_chord_refused(0);
    assert_eq!(msg(&mut s), "");
    s.set_chord_refused(1);
    assert_eq!(msg(&mut s), "CHORD FULL");
    s.set_chord_refused(1);
    assert_eq!(msg(&mut s), "");
    s.set_chord_refused(2);
    assert_eq!(msg(&mut s), "CHORD FULL");
    s.set_chord_refused(0);
    assert_eq!(msg(&mut s), "");
    s.set_chord_refused(1);
    assert_eq!(msg(&mut s), "CHORD FULL");
}
