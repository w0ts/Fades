//! Scene 7 as the Digitone's track cue (held + a track pad), its tap
//! still Solo; the mixer's solo pads as cue pads.

use super::*;
use crate::live::types::{CUE_DIM, CUE_OFF, Live7, Mixer as MixerAnswer};
use crate::mixer::{COLOR_CUE as MIX_COLOR_CUE, COLOR_SOLO_CUE, COLOR_SOLO_NOCUE};
use crate::step::{COLOR_CUED, Kind};

/// Live at 4 s, the masks known, the Digitone's cue with `mask` cued.
fn with_cue(mask: u16) -> Surface {
    let mut s = fresh();
    s.tick(4000);
    s.on_mixer(&MixerAnswer::default());
    s.on_live7(&Live7 {
        p14_valid: 1,
        cue_mode: if mask == 0 { CUE_OFF } else { CUE_DIM },
        cue_mask: mask,
        ..Live7::default()
    });
    msg(&mut s);
    s
}

fn cue_of(a: Act) -> (u16, u8) {
    assert_eq!(a.kind, ActKind::Cue);
    (u16::from(a.note) | u16::from(a.step) << 8, a.vel)
}

#[test]
fn the_cue_colours_are_the_purple_pair() {
    assert_eq!((COLOR_CUE, COLOR_CUE_DIM), (48, 51));
    assert_eq!((COLOR_SOLO_CUE, COLOR_SOLO_NOCUE, COLOR_CUED), (48, 51, 48));
}

#[test]
fn scene_7_held_cues_note_mode_track_pads_and_a_tap_still_solos() {
    let mut s = with_cue(0);
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_CUE_DIM);
    empty(&acts(&mut s, side(SIDE_SOLO, 127)));
    assert!(s.cue_on);
    let a = act(&mut s, pad(2, 1, 127)).unwrap();
    assert_eq!(cue_of(a), (0x0004, CUE_DIM));
    assert_eq!(msg(&mut s), "CUE TRACK 3");
    acts(&mut s, pad(2, 1, 0));
    assert_eq!(colour(&s, 2, 1), COLOR_CUE);
    assert_eq!(cue_of(act(&mut s, pad(1, 0, 127)).unwrap()).0, 0x0204);
    assert_eq!(msg(&mut s), "CUE TRACK 10");
    acts(&mut s, pad(1, 0, 0));
    assert_eq!(cue_of(act(&mut s, pad(2, 1, 127)).unwrap()).0, 0x0200);
    assert_eq!(msg(&mut s), "UNCUE TRACK 3");
    acts(&mut s, pad(2, 1, 0));
    empty(&acts(&mut s, side(SIDE_SOLO, 0)));
    assert!(!s.cue_on, "a track pad was pressed: no solo");
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_CUE);
    assert_ne!(
        colour(&s, 1, 0),
        COLOR_CUE,
        "not held: the track pads are gone"
    );
    empty(&acts(&mut s, side(SIDE_SOLO, 127)));
    let a = act(&mut s, side(SIDE_SOLO, 0)).unwrap();
    assert_eq!((a.kind, a.op, a.note), (ActKind::Mute, 1, 0x01));
    assert_eq!(msg(&mut s), "SOLO TRACK 1");
}

#[test]
fn scene_7_held_cues_the_drum_step_modes_track_pads() {
    let mut s = with_cue(0x0001);
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.step_kind, Kind::Drum);
    acts(&mut s, side(SIDE_SOLO, 127));
    assert_eq!(colour(&s, 0, 3), COLOR_CUED);
    let a = act(&mut s, pad(1, 3, 127)).unwrap();
    assert_eq!(cue_of(a).0, 0x0003);
    assert_eq!(s.notes.track, 0, "the pad neither selects nor plays");
    assert_eq!(colour(&s, 1, 3), COLOR_CUED);
    acts(&mut s, pad(1, 3, 0));
    empty(&acts(&mut s, side(SIDE_SOLO, 0)));
    assert_ne!(colour(&s, 1, 3), COLOR_CUED);
}

#[test]
fn without_the_digitones_cue_scene_7_is_solo_at_the_press() {
    let mut s = fresh();
    s.tick(4000);
    s.on_mixer(&MixerAnswer::default());
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO_DIM);
    let a = act(&mut s, side(SIDE_SOLO, 127)).unwrap();
    assert_eq!((a.kind, a.op), (ActKind::Mute, 1));
    assert!(!s.cue_on);
}

#[test]
fn a_digitone_that_refuses_several_cues_one_track_at_a_time() {
    let mut s = with_cue(0x0001);
    s.set_cue_multi(false);
    assert_eq!(msg(&mut s), "ONE CUE AT A TIME");
    s.set_cue_multi(false);
    assert_eq!(msg(&mut s), "", "said once");
    acts(&mut s, side(SIDE_SOLO, 127));
    assert_eq!(cue_of(act(&mut s, pad(3, 1, 127)).unwrap()).0, 0x0008);
}

#[test]
fn the_mixers_solo_pads_cue_with_the_digitones_cue() {
    let mut s = with_cue(0);
    acts(&mut s, top(TOP_CAPTURE, 127));
    assert_eq!(colour(&s, 1, 1), COLOR_SOLO_NOCUE);
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO_NOCUE);
    let a = act(&mut s, pad(1, 1, 127)).unwrap();
    assert_eq!(cue_of(a), (0x0002, CUE_DIM), "one press");
    assert_eq!(msg(&mut s), "CUE TRACK 2");
    acts(&mut s, pad(1, 1, 0));
    assert_eq!(colour(&s, 1, 1), COLOR_SOLO_CUE);
    assert_eq!(
        colour(&s, 1, 0),
        MIX_COLOR_CUE,
        "the pink cue row shows the same cue"
    );
    let a = act(&mut s, pad(2, 2, 127)).unwrap();
    assert_eq!(
        (a.kind, a.op),
        (ActKind::Mute, 0),
        "the mute row still mutes"
    );
    acts(&mut s, pad(2, 2, 0));
    acts(&mut s, side(SIDE_SOLO, 127));
    assert_eq!(side_colour(&s, SIDE_SOLO), COLOR_SOLO_CUE);
    assert_eq!(
        colour(&s, 0, 2),
        COLOR_SOLO_NOCUE,
        "the screen's solo 9-16 row"
    );
    assert_eq!(cue_of(act(&mut s, pad(0, 2, 127)).unwrap()).0, 0x0102);
    acts(&mut s, pad(0, 2, 0));
    assert_eq!(cue_of(act(&mut s, pad(1, 3, 127)).unwrap()).0, 0x0100);
    assert_eq!(msg(&mut s), "UNCUE TRACK 2");
}
