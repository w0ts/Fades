//! Note mode: the keyboard, the track pads, the lights of what plays.

use super::*;
use crate::act::PUSH_LIGHT_MS;
use crate::live::types::Note;
use crate::lpx::frame::{LEDS, LOGO, LedMode};
use crate::note::{COLOR_IN_SCALE, COLOR_PLAYING, COLOR_ROOT, Layout};

fn kind_note(a: Option<Act>) -> Option<(ActKind, u8, u8)> {
    a.map(|a| (a.kind, a.track, a.note))
}

fn pushed(track: u8, step: u8, note: u8) -> Note {
    Note {
        track,
        step,
        note,
        vel: 100,
        length: 8,
        flags: 0,
    }
}

#[test]
fn a_pad_plays_a_note_on_the_current_track() {
    let mut s = fresh();
    let a = act(&mut s, pad(0, 0, 100)).unwrap();
    assert_eq!(
        (a.kind, a.track, a.note, a.vel),
        (ActKind::NoteOn, 0, 48, 100)
    );
    let off = kind_note(act(&mut s, pad(0, 0, 0)));
    assert_eq!(off, Some((ActKind::NoteOff, 0, 48)));
    acts(&mut s, top(TOP_RIGHT, 127));
    let a = act(&mut s, pad(1, 0, 64)).unwrap();
    assert_eq!(
        (a.kind, a.track, a.note, a.vel),
        (ActKind::NoteOn, 1, 50, 64)
    );
}

#[test]
fn fixed_velocity_plays_at_the_tracks_own_velocity() {
    let mut s = fresh();
    acts(&mut s, top(TOP_NOTE, 127));
    tap(&mut s, 2, 7);
    assert!(s.fixed_vel);
    assert_eq!(msg(&mut s), "FIXED VELOCITY ON");
    assert_eq!(colour(&s, 2, 7), COLOR_FIXED_VEL);
    acts(&mut s, top(TOP_NOTE, 0));
    let a = act(&mut s, pad(0, 0, 100)).unwrap();
    assert_eq!((a.kind, a.note, a.vel), (ActKind::NoteOn, 48, 0));
    assert_eq!(act(&mut s, pad(0, 0, 0)).unwrap().kind, ActKind::NoteOff);
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.mode, Mode::Step);
    let a = act(&mut s, pad(1, 0, 90)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::NoteOn, 0));
    assert_eq!(act(&mut s, pad(1, 0, 0)).unwrap().kind, ActKind::NoteOff);
    acts(&mut s, top(TOP_NOTE, 127));
    s.tick(100);
    acts(&mut s, top(TOP_NOTE, 0));
    acts(&mut s, top(TOP_NOTE, 127));
    tap(&mut s, 2, 7);
    assert!(!s.fixed_vel);
    assert_eq!(msg(&mut s), "FIXED VELOCITY OFF");
    assert_eq!(colour(&s, 2, 7), COLOR_FIXED_VEL_OFF);
    acts(&mut s, top(TOP_NOTE, 0));
    assert_eq!(act(&mut s, pad(0, 0, 64)).unwrap().vel, 64);
    acts(&mut s, pad(0, 0, 0));
    s.set_pads_velocity(false);
    let a = act(&mut s, pad(0, 0, 127)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::NoteOn, 0));
    acts(&mut s, top(TOP_NOTE, 127));
    assert_eq!(colour(&s, 2, 7), COLOR_FIXED_VEL);
    tap(&mut s, 2, 7);
    assert!(s.fixed_vel);
    assert_eq!(msg(&mut s), "FIXED VELOCITY ON");
    tap(&mut s, 2, 7);
    assert!(!s.fixed_vel);
    assert_eq!(msg(&mut s), "FIXED VELOCITY ON");
    assert_eq!(colour(&s, 2, 7), COLOR_FIXED_VEL);
}

#[test]
fn a_release_goes_to_the_note_and_track_it_started() {
    let mut s = fresh();
    acts(&mut s, pad(1, 0, 90));
    acts(&mut s, top(TOP_UP, 127));
    acts(&mut s, top(TOP_RIGHT, 127));
    assert_eq!((s.notes.octave, s.notes.track), (4, 1));
    let off = kind_note(act(&mut s, pad(1, 0, 0)));
    assert_eq!(off, Some((ActKind::NoteOff, 0, 50)));
}

#[test]
fn the_same_pitch_on_two_pads_ends_with_the_last() {
    let mut s = fresh();
    s.notes.set_layout(Layout::Chromatic);
    assert_eq!(act(&mut s, pad(5, 0, 80)).unwrap().kind, ActKind::NoteOn);
    assert_eq!(act(&mut s, pad(0, 1, 80)).unwrap().kind, ActKind::NoteOn);
    empty(&acts(&mut s, pad(5, 0, 0)));
    let off = kind_note(act(&mut s, pad(0, 1, 0)));
    assert_eq!(off, Some((ActKind::NoteOff, 0, 53)));
}

#[test]
fn a_pad_outside_the_midi_range_is_silent() {
    let mut s = fresh();
    s.notes.set_layout(Layout::Chromatic);
    s.notes.octave = 7;
    empty(&acts(&mut s, pad(0, 7, 90)));
    empty(&acts(&mut s, pad(0, 7, 0)));
    assert_eq!(msg(&mut s), "");
}

#[test]
fn a_repeated_press_and_a_stray_release_do_nothing() {
    let mut s = fresh();
    assert_eq!(acts(&mut s, pad(2, 2, 70)).len(), 1);
    empty(&acts(&mut s, pad(2, 2, 70)));
    assert_eq!(acts(&mut s, pad(2, 2, 0)).len(), 1);
    empty(&acts(&mut s, pad(2, 2, 0)));
    empty(&acts(&mut s, pad(3, 3, 0)));
}

#[test]
fn up_and_down_step_the_octave_and_an_idle_scene_does_nothing() {
    let mut s = fresh();
    empty(&acts(&mut s, top(TOP_UP, 127)));
    assert_eq!(s.notes.octave, 4);
    assert_eq!(msg(&mut s), "OCTAVE 4");
    acts(&mut s, top(TOP_DOWN, 127));
    acts(&mut s, top(TOP_DOWN, 127));
    assert_eq!(s.notes.octave, 2);
    assert_eq!(msg(&mut s), "OCTAVE 2");
    acts(&mut s, top(TOP_UP, 0));
    acts(&mut s, top(TOP_DOWN, 0));
    assert_eq!((s.notes.octave, msg(&mut s)), (2, String::new()));
    acts(&mut s, top(TOP_NOTE, 127));
    empty(&acts(&mut s, side(0, 127)));
    assert_eq!((s.notes.octave, msg(&mut s)), (2, String::new()));
}

#[test]
fn an_own_press_lights_its_pad() {
    let mut s = fresh();
    acts(&mut s, pad(1, 0, 100));
    assert_eq!(colour(&s, 1, 0), COLOR_PLAYING);
    acts(&mut s, pad(1, 0, 0));
    assert_eq!(colour(&s, 1, 0), COLOR_IN_SCALE);
}

#[test]
fn the_buttons_are_lit() {
    let s = fresh();
    let f = frame(&s);
    let at = |i: u8| f.led[TOP0 + usize::from(i)].color;
    assert_eq!((at(TOP_UP), at(TOP_DOWN)), (COLOR_ARROW_ON, COLOR_ARROW_ON));
    assert_eq!(
        (at(TOP_LEFT), at(TOP_RIGHT)),
        (COLOR_ARROW_OFF, COLOR_ARROW_ON)
    );
    assert_eq!(at(TOP_NOTE), COLOR_MODE);
    assert_eq!((COLOR_ARROW_ON, COLOR_ARROW_OFF, COLOR_MODE), (21, 23, 37));
    assert_eq!(at(TOP_SESSION), COLOR_PALETTE_OFF);
    assert_eq!(at(TOP_CUSTOM), COLOR_CUSTOM_MELODIC_DIM);
    assert_eq!(at(TOP_CAPTURE), crate::mixer::COLOR_BUTTON_DIM);
    let want = [
        0,
        0,
        COLOR_GRID_DIM,
        PINK_THIRD,
        GREEN_THIRD,
        COLOR_MUTE_DIM,
        COLOR_CUE_DIM,
        RED_THIRD,
    ];
    for (i, c) in want.into_iter().enumerate() {
        assert_eq!(f.led[SIDE0 + i].color, c, "scene {i}");
    }
    assert_eq!(f.led[LOGO].color, 0);
    assert!((0..LEDS).all(|i| f.led[i].mode == LedMode::Static));
}

#[test]
fn release_acts_end_the_notes_then_the_tracks() {
    let mut s = fresh();
    acts(&mut s, pad(0, 3, 100));
    switch_track_pads(&mut s);
    acts(&mut s, pad(5, 1, 100));
    let mut out = Vec::new();
    s.release_acts(&mut out);
    let kinds: Vec<(ActKind, u8)> = out.iter().map(|a| (a.kind, a.track)).collect();
    assert_eq!(kinds, [(ActKind::NoteOff, 0), (ActKind::TrackOff, 5)]);
    out.clear();
    s.release_acts(&mut out);
    empty(&out);
    assert_eq!(s.track_held, 0);
}

#[test]
fn left_and_right_select_the_track_and_show_it() {
    let mut s = fresh();
    s.tick(1000);
    let a = act(&mut s, top(TOP_RIGHT, 127)).unwrap();
    assert_eq!((a.kind, a.track), (ActKind::Select, 1));
    assert_eq!(msg(&mut s), "TRACK 2");
    assert_eq!(colour(&s, 1, 1), COLOR_TRACK_CURRENT);
    for (x, y) in [(0, 0), (7, 0), (3, 1)] {
        assert_eq!(colour(&s, x, y), COLOR_TRACK_IDLE);
    }
    s.tick(1000 + SELECT_MS - 1);
    assert_eq!(colour(&s, 1, 1), COLOR_TRACK_CURRENT);
    s.tick(1000 + SELECT_MS);
    assert_eq!(
        (colour(&s, 0, 0), colour(&s, 1, 0)),
        (COLOR_ROOT, COLOR_IN_SCALE)
    );
    s.tick(3000);
    acts(&mut s, top(TOP_RIGHT, 0));
    for _ in 0..8 {
        press_release(&mut s, top(TOP_RIGHT, 127));
    }
    assert_eq!(s.notes.track, 9);
    assert_eq!(
        (colour(&s, 1, 0), colour(&s, 1, 1)),
        (COLOR_TRACK_CURRENT, COLOR_TRACK_IDLE)
    );
    assert_eq!(act(&mut s, top(TOP_LEFT, 127)).unwrap().track, 8);
}

#[test]
fn a_limit_shows_the_track_but_selects_nothing() {
    let mut s = fresh();
    s.tick(10);
    empty(&acts(&mut s, top(TOP_LEFT, 127)));
    assert_eq!(colour(&s, 0, 1), COLOR_TRACK_CURRENT);
    assert_eq!(msg(&mut s), "TRACK 1");
    empty(&acts(&mut s, top(TOP_LEFT, 0)));
    empty(&acts(&mut s, top(TOP_NOTE, 127)));
}

#[test]
fn the_track_pads_switch_goes_off_trigger_select() {
    let mut s = fresh();
    acts(&mut s, top(TOP_NOTE, 127));
    assert_eq!(
        (colour(&s, 7, 7), s.track_pads),
        (COLOR_MODE, TrackPads::Off)
    );
    empty(&acts(&mut s, pad(7, 7, 127)));
    assert_eq!(
        (s.track_pads, colour(&s, 7, 7)),
        (TrackPads::Trigger, COLOR_TRIG_IDLE)
    );
    assert_eq!(msg(&mut s), "TRACK PADS TRIGGER");
    acts(&mut s, pad(7, 7, 0));
    assert_eq!(s.track_pads, TrackPads::Trigger);
    acts(&mut s, pad(7, 7, 127));
    assert_eq!(
        (s.track_pads, colour(&s, 7, 7)),
        (TrackPads::Select, COLOR_TRACK_IDLE)
    );
    assert_eq!(msg(&mut s), "TRACK PADS SELECT");
    acts(&mut s, pad(7, 7, 0));
    acts(&mut s, pad(7, 7, 127));
    assert_eq!(
        (s.track_pads, colour(&s, 7, 7)),
        (TrackPads::Split, COLOR_TRACKS_SPLIT)
    );
    assert_eq!(msg(&mut s), "TRACK PADS SPLIT");
    assert_eq!(COLOR_TRACKS_SPLIT, 9);
    acts(&mut s, pad(7, 7, 0));
    acts(&mut s, pad(7, 7, 127));
    assert_eq!(
        (s.track_pads, colour(&s, 7, 7)),
        (TrackPads::Off, COLOR_MODE)
    );
    assert_eq!(msg(&mut s), "TRACK PADS OFF");
    let colours = (
        COLOR_TRIG_IDLE,
        COLOR_TRACK_CURRENT,
        COLOR_TRACK_PLAYING,
        COLOR_TRACK_IDLE,
    );
    assert_eq!(colours, (13, 9, 21, 3));
}

#[test]
fn the_launchpad_is_dark_without_the_digitone() {
    let mut s = fresh();
    s.tick(1000);
    assert!(frame(&s).led.iter().any(|l| l.color != 0));
    s.set_dn2(false);
    assert!(frame(&s).led.iter().all(|l| l.color == 0));
    s.set_dn2(true);
    assert_ne!(colour(&s, 0, 0), 0);
}

#[test]
fn the_track_pads_in_select_choose_the_track() {
    let mut s = fresh();
    switch_track_pads(&mut s);
    switch_track_pads(&mut s);
    assert_eq!(s.track_pads, TrackPads::Select);
    assert_eq!(colour(&s, 0, 1), COLOR_TRACK_CURRENT);
    assert_eq!(
        (colour(&s, 3, 1), colour(&s, 3, 0)),
        (COLOR_TRACK_IDLE, COLOR_TRACK_IDLE)
    );
    let a = act(&mut s, pad(3, 0, 100)).unwrap();
    assert_eq!((a.kind, a.track, s.notes.track), (ActKind::Select, 11, 11));
    assert_eq!(
        (colour(&s, 3, 0), colour(&s, 0, 1)),
        (COLOR_TRACK_CURRENT, COLOR_TRACK_IDLE)
    );
    empty(&acts(&mut s, pad(3, 0, 0)));
    assert_eq!(act(&mut s, pad(1, 1, 100)).unwrap().kind, ActKind::Select);
    assert_eq!(s.notes.track, 1);
}

/// SPLIT: tracks 1-8 (the upper row) play as in TRIGGER, tracks 9-16 (the
/// bottom row) select as in SELECT.
#[test]
fn the_track_pads_in_split_trigger_the_upper_row_and_select_the_bottom_one() {
    let mut s = fresh();
    for _ in 0..3 {
        switch_track_pads(&mut s);
    }
    assert_eq!((s.track_pads, s.notes.track), (TrackPads::Split, 0));
    assert_eq!(
        (colour(&s, 0, 1), colour(&s, 3, 1), colour(&s, 7, 1)),
        (COLOR_TRACK_CURRENT, COLOR_TRIG_IDLE, COLOR_TRIG_IDLE)
    );
    assert_eq!(
        (colour(&s, 0, 0), colour(&s, 7, 0)),
        (COLOR_TRACK_IDLE, COLOR_TRACK_IDLE)
    );
    assert_eq!(
        kind_note(act(&mut s, pad(2, 1, 100))),
        Some((ActKind::TrackOn, 2, 0))
    );
    assert_eq!(s.notes.track, 0, "a trigger selects nothing");
    assert_eq!(colour(&s, 2, 1), COLOR_TRACK_PLAYING);
    assert_eq!(
        kind_note(act(&mut s, pad(2, 1, 0))),
        Some((ActKind::TrackOff, 2, 0))
    );
    let a = act(&mut s, pad(3, 0, 100)).unwrap();
    assert_eq!((a.kind, a.track, s.notes.track), (ActKind::Select, 11, 11));
    empty(&acts(&mut s, pad(3, 0, 0)));
    assert_eq!(
        (colour(&s, 3, 0), colour(&s, 0, 1), colour(&s, 4, 0)),
        (COLOR_TRACK_CURRENT, COLOR_TRIG_IDLE, COLOR_TRACK_IDLE)
    );
    assert_eq!(
        kind_note(act(&mut s, pad(5, 1, 90))),
        Some((ActKind::TrackOn, 5, 0))
    );
    assert_eq!(s.notes.track, 11, "triggering keeps the selection");
}

#[test]
fn the_track_pads_in_trigger_play_each_tracks_own_note() {
    let mut s = fresh();
    switch_track_pads(&mut s);
    assert_eq!(
        kind_note(act(&mut s, pad(2, 1, 100))),
        Some((ActKind::TrackOn, 2, 0))
    );
    empty(&acts(&mut s, pad(2, 1, 100)));
    assert_eq!(
        kind_note(act(&mut s, pad(2, 1, 0))),
        Some((ActKind::TrackOff, 2, 0))
    );
    empty(&acts(&mut s, pad(2, 1, 0)));
    assert_eq!(
        kind_note(act(&mut s, pad(3, 0, 90))),
        Some((ActKind::TrackOn, 11, 0))
    );
    assert_eq!(colour(&s, 3, 0), COLOR_TRACK_PLAYING);
    assert_eq!(act(&mut s, pad(3, 0, 0)).unwrap().track, 11);
    assert_eq!(
        (colour(&s, 3, 0), colour(&s, 0, 1)),
        (COLOR_TRIG_IDLE, COLOR_TRACK_CURRENT)
    );
    assert_eq!(colour(&s, 5, 1), COLOR_TRIG_IDLE);
}

#[test]
fn the_track_pads_move_the_layout_up_two_rows() {
    let (mut s, mut b, c) = (fresh(), fresh(), fresh());
    switch_track_pads(&mut s);
    let before = act(&mut b, pad(1, 3, 100)).unwrap();
    let now = act(&mut s, pad(1, 5, 100)).unwrap();
    assert_eq!((now.kind, now.note), (ActKind::NoteOn, before.note));
    assert_eq!(colour(&s, 1, 5), COLOR_PLAYING);
    assert_eq!(
        c.notes.pad(c.scale, 4, 0).note,
        s.notes.pad(s.scale, 4, 0).note
    );
    acts(&mut s, pad(1, 5, 0));
    assert_eq!(colour(&s, 0, 2), COLOR_ROOT);
}

#[test]
fn without_live_control_the_pads_are_silent_and_say_why() {
    let mut s = fresh_in(State::RemoteOff);
    s.tick(100);
    empty(&acts(&mut s, pad(0, 0, 100)));
    assert!(s.held[0].is_none());
    assert_eq!(msg(&mut s), "REMOTE CONTROL OFF");
    empty(&acts(&mut s, pad(1, 0, 100)));
    assert_eq!(msg(&mut s), "");
    s.tick(100 + 2000);
    acts(&mut s, pad(2, 0, 100));
    assert_eq!(msg(&mut s), "REMOTE CONTROL OFF");
    empty(&acts(&mut s, pad(0, 0, 0)));
    for (state, play, at, text) in [
        (State::NoLive, true, 9000, "NO LIVE CONTROL"),
        (State::Asking, true, 12000, "DN2 NOT READY"),
        (State::Live, false, 15000, "DN2 HAS NO PLAY"),
    ] {
        s.set_live(state, play, true);
        s.tick(at);
        empty(&acts(&mut s, pad(0, 0, 100)));
        assert_eq!(msg(&mut s), text);
    }
}

#[test]
fn the_track_pads_say_why_too() {
    let mut s = fresh_in(State::NoLive);
    s.track_pads = TrackPads::Trigger;
    empty(&acts(&mut s, pad(2, 0, 100)));
    assert_eq!(s.track_held, 0);
    assert_eq!(msg(&mut s), "NO LIVE CONTROL");
    empty(&acts(&mut s, pad(2, 0, 0)));
}

#[test]
fn a_note_down_when_live_control_goes_still_ends() {
    let mut s = fresh();
    acts(&mut s, pad(1, 0, 100));
    s.set_live(State::Asking, true, true);
    assert_eq!(
        kind_note(act(&mut s, pad(1, 0, 0))),
        Some((ActKind::NoteOff, 0, 50))
    );
}

#[test]
fn pushed_notes_light_their_pads() {
    let mut s = fresh();
    s.tick(100);
    s.on_push(&[pushed(0, 4, 50)]);
    assert_eq!(colour(&s, 1, 0), COLOR_PLAYING);
    s.tick(100 + PUSH_LIGHT_MS - 1);
    assert_eq!(colour(&s, 1, 0), COLOR_PLAYING);
    s.tick(100 + PUSH_LIGHT_MS);
    assert_eq!(colour(&s, 1, 0), COLOR_IN_SCALE);
    s.tick(1000);
    s.on_push(&[pushed(1, 4, 50)]);
    assert_eq!(colour(&s, 1, 0), COLOR_IN_SCALE);
}

#[test]
fn the_next_fade_is_known_exactly() {
    let mut s = fresh();
    s.tick(1000);
    assert_eq!(s.next_light_ms(1000), 0);
    s.on_push(&[pushed(0, 4, 50)]);
    assert_eq!(s.next_light_ms(1000), PUSH_LIGHT_MS);
    assert_eq!(s.next_light_ms(1100), PUSH_LIGHT_MS - 100);
    s.tick(1100);
    s.on_push(&[pushed(0, 5, 52)]);
    assert_eq!(s.next_light_ms(1100), PUSH_LIGHT_MS - 100);
    assert_eq!(s.next_light_ms(1000 + PUSH_LIGHT_MS), 100);
    assert_eq!(s.next_light_ms(1100 + PUSH_LIGHT_MS), 0);
    s.tick(1000 + PUSH_LIGHT_MS - 1);
    assert_eq!(s.next_light_ms(1000 + PUSH_LIGHT_MS - 1), 1);
}

#[test]
fn pushed_notes_light_the_track_pads() {
    let mut s = fresh();
    switch_track_pads(&mut s);
    s.tick(500);
    s.on_push(&[pushed(4, 0, 60), pushed(12, 0, 36)]);
    assert_eq!(
        (colour(&s, 4, 0), colour(&s, 4, 1)),
        (COLOR_TRACK_PLAYING, COLOR_TRACK_PLAYING)
    );
    assert_eq!(colour(&s, 5, 0), COLOR_TRIG_IDLE);
    s.tick(500 + PUSH_LIGHT_MS);
    assert_eq!(
        (colour(&s, 4, 0), colour(&s, 4, 1)),
        (COLOR_TRIG_IDLE, COLOR_TRIG_IDLE)
    );
}

#[test]
fn the_overlay_over_the_track_pads_goes_and_they_stay() {
    let mut s = fresh();
    switch_track_pads(&mut s);
    s.tick(2000);
    acts(&mut s, top(TOP_RIGHT, 127));
    assert_eq!(
        (colour(&s, 1, 1), colour(&s, 0, 1)),
        (COLOR_TRACK_CURRENT, COLOR_TRIG_IDLE)
    );
    s.tick(2000 + SELECT_MS);
    assert_eq!(colour(&s, 1, 1), COLOR_TRACK_CURRENT);
}

#[test]
fn a_push_with_junk_lights_nothing_and_the_ring_keeps_the_newest() {
    let mut s = fresh();
    s.tick(10);
    s.on_push(&[pushed(16, 0, 50), pushed(0, 0, 200)]);
    assert_eq!(colour(&s, 1, 0), COLOR_IN_SCALE);
    for i in 0..3 * crate::act::RECENT {
        s.on_push(&[pushed(0, 0, byte(i % 100))]);
    }
    s.on_push(&[pushed(0, 0, 50)]);
    assert_eq!(colour(&s, 1, 0), COLOR_PLAYING);
}

#[test]
fn the_clock_wraps() {
    let mut s = fresh();
    s.tick(0xFFFF_FF00);
    s.on_push(&[pushed(0, 0, 50)]);
    acts(&mut s, top(TOP_RIGHT, 127));
    s.tick(0xFFFF_FF00_u32.wrapping_add(50));
    assert_eq!(colour(&s, 1, 1), COLOR_TRACK_CURRENT);
    s.tick(0xFFFF_FF00_u32.wrapping_add(SELECT_MS));
    assert_eq!(colour(&s, 1, 0), COLOR_IN_SCALE);
}
