//! The track pads' states in Note mode: TRIGGER yellow, SELECT white, the
//! selected track amber, one that plays green; muted red and cued purple
//! at a third, at half for the selected track, full while it plays, the
//! cue shown whether scene 7 is held or not; muted wins over cued. Scene 6
//! is red, full while a track is muted.

use super::*;
use crate::act::PUSH_LIGHT_MS;
use crate::live::types::{CUE_DIM, Live7, Mixer as MixerAnswer, Note};
use crate::step::{
    PAD_CUED, PAD_CUED_PLAYED, PAD_CUED_SELECTED, PAD_MUTED, PAD_MUTED_PLAYED, PAD_MUTED_SELECTED,
};

fn note_of(track: u8) -> Note {
    Note {
        track,
        step: 0,
        note: 60,
        vel: 100,
        length: 8,
        flags: 0,
    }
}

/// TRIGGER on, tracks 1 (the current one) and 2 muted, tracks 1, 3 and 4
/// cued.
fn muted_and_cued() -> Surface {
    let mut s = fresh();
    switch_track_pads(&mut s);
    s.tick(4000);
    s.on_mixer(&MixerAnswer {
        mute: 0x0003,
        ..MixerAnswer::default()
    });
    s.on_live7(&Live7 {
        p14_valid: 1,
        cue_mode: CUE_DIM,
        cue_mask: 0x000D,
        ..Live7::default()
    });
    msg(&mut s);
    s
}

#[test]
fn trigger_pads_show_mutes_and_cues_at_three_levels() {
    let mut s = muted_and_cued();
    assert_eq!(
        (s.track_pads, s.notes.track, s.cue_on),
        (TrackPads::Trigger, 0, false)
    );
    assert_eq!(
        (colour(&s, 0, 1), colour(&s, 1, 1)),
        (PAD_MUTED_SELECTED, PAD_MUTED),
        "muted wins over cued"
    );
    assert_eq!(
        (colour(&s, 2, 1), colour(&s, 3, 1)),
        (PAD_CUED, PAD_CUED),
        "cued, scene 7 not held"
    );
    assert_eq!(colour(&s, 4, 1), COLOR_TRIG_IDLE);
    assert_eq!(
        (side_colour(&s, SIDE_MUTE), side_colour(&s, SIDE_SOLO)),
        (COLOR_MUTE, COLOR_CUE)
    );
    s.on_push(&[note_of(1), note_of(3)]);
    assert_eq!(
        (colour(&s, 1, 1), colour(&s, 3, 1)),
        (PAD_MUTED_PLAYED, PAD_CUED_PLAYED)
    );
    s.tick(4000 + PUSH_LIGHT_MS);
    assert_eq!((colour(&s, 1, 1), colour(&s, 3, 1)), (PAD_MUTED, PAD_CUED));
    s.notes.track = 2;
    assert_eq!(
        (colour(&s, 2, 1), colour(&s, 0, 1)),
        (PAD_CUED_SELECTED, PAD_MUTED)
    );
}

#[test]
fn select_pads_show_the_same_states_on_white() {
    let mut s = muted_and_cued();
    switch_track_pads(&mut s);
    assert_eq!(s.track_pads, TrackPads::Select);
    s.notes.track = 4;
    assert_eq!(colour(&s, 5, 1), COLOR_TRACK_IDLE);
    assert_eq!(colour(&s, 4, 1), COLOR_TRACK_CURRENT);
    assert_eq!(colour(&s, 2, 1), PAD_CUED);
    s.tick(5000);
    s.on_push(&[note_of(4), note_of(5)]);
    assert_eq!(
        (colour(&s, 4, 1), colour(&s, 5, 1)),
        (COLOR_TRACK_PLAYING, COLOR_TRACK_PLAYING),
        "selected or not: green"
    );
}

/// SPLIT keeps the rule on each row, with that row's plain colour.
#[test]
fn split_pads_show_the_states_on_each_rows_colour() {
    let mut s = fresh();
    for _ in 0..3 {
        switch_track_pads(&mut s);
    }
    s.tick(4000);
    s.on_mixer(&MixerAnswer {
        mute: 0x0202,
        ..MixerAnswer::default()
    });
    s.on_live7(&Live7 {
        p14_valid: 1,
        cue_mode: CUE_DIM,
        cue_mask: 0x0404,
        ..Live7::default()
    });
    msg(&mut s);
    assert_eq!(s.track_pads, TrackPads::Split);
    assert_eq!((colour(&s, 1, 1), colour(&s, 1, 0)), (PAD_MUTED, PAD_MUTED));
    assert_eq!((colour(&s, 2, 1), colour(&s, 2, 0)), (PAD_CUED, PAD_CUED));
    assert_eq!(
        (colour(&s, 4, 1), colour(&s, 4, 0)),
        (COLOR_TRIG_IDLE, COLOR_TRACK_IDLE)
    );
    s.notes.track = 9;
    assert_eq!(colour(&s, 1, 0), PAD_MUTED_SELECTED);
    s.notes.track = 10;
    assert_eq!(
        (colour(&s, 2, 0), colour(&s, 1, 0)),
        (PAD_CUED_SELECTED, PAD_MUTED)
    );
}

#[test]
fn scene_6_is_dim_red_with_nothing_muted() {
    let mut s = fresh();
    s.tick(4000);
    s.on_mixer(&MixerAnswer::default());
    assert_eq!(side_colour(&s, SIDE_MUTE), COLOR_MUTE_DIM);
    acts(&mut s, side(SIDE_MUTE, 127));
    assert_eq!(side_colour(&s, SIDE_MUTE), COLOR_MUTE, "held: full");
    assert_eq!((COLOR_MUTE, COLOR_MUTE_DIM), (5, 7));
}
