//! The top buttons: FOLLOW, the modes, the colour chart.

use super::*;
use crate::lpx::frame::PAD0;
use crate::note::COLOR_ROOT;
use crate::step::Kind;

/// Right until the current track is `t`; the messages dropped.
pub(super) fn to_track(s: &mut Surface, t: u8) {
    while s.notes.track < t {
        press_release(s, top(TOP_RIGHT, 127));
    }
    msg(s);
}

/// Left and right pressed together, then let go.
fn pair(s: &mut Surface) -> Vec<Act> {
    let mut out = acts(s, top(TOP_LEFT, 127));
    out.extend(acts(s, top(TOP_RIGHT, 127)));
    acts(s, top(TOP_LEFT, 0));
    acts(s, top(TOP_RIGHT, 0));
    out
}

/// Session held until the chart opens.
pub(super) fn hold_session(s: &mut Surface) {
    let t = s.now_ms;
    acts(s, top(TOP_SESSION, 127));
    s.tick(t + SESSION_HOLD_MS);
}

#[test]
fn left_and_right_together_switch_follow_and_make_no_step() {
    let mut s = fresh();
    to_track(&mut s, 3);
    s.tick(5000);
    let a = act(&mut s, top(TOP_LEFT, 127)).unwrap();
    assert_eq!((a.kind, a.track), (ActKind::Select, 2));
    let a = act(&mut s, top(TOP_RIGHT, 127)).unwrap();
    assert_eq!((a.kind, a.track), (ActKind::Select, 3));
    assert_eq!((s.notes.track, s.follow), (3, true));
    assert_eq!(msg(&mut s), "FOLLOW ON");
    acts(&mut s, top(TOP_LEFT, 0));
    acts(&mut s, top(TOP_RIGHT, 0));
    assert_eq!((s.notes.track, s.follow), (3, true));
    assert!(s.following());
    assert_eq!(act(&mut s, top(TOP_RIGHT, 127)).unwrap().track, 4);
    let a = act(&mut s, top(TOP_LEFT, 127)).unwrap();
    assert_eq!(
        (a.kind, a.track, s.notes.track, s.follow),
        (ActKind::Select, 3, 3, false)
    );
    assert_eq!(msg(&mut s), "FOLLOW OFF");
    assert!(!s.following());
}

#[test]
fn a_pair_at_the_first_track_changes_no_track() {
    let mut s = fresh();
    s.tick(1);
    empty(&acts(&mut s, top(TOP_LEFT, 127)));
    empty(&acts(&mut s, top(TOP_RIGHT, 127)));
    assert_eq!((s.notes.track, s.follow), (0, true));
}

#[test]
fn follow_shows_in_the_arrows() {
    let mut s = fresh();
    pair(&mut s);
    assert!(s.follow);
    assert_eq!(top_colour(&s, TOP_LEFT), COLOR_FOLLOW_OFF);
    assert_eq!(top_colour(&s, TOP_RIGHT), COLOR_FOLLOW_ON);
    assert_eq!(top_colour(&s, TOP_UP), COLOR_ARROW_ON);
    assert_eq!(top_colour(&s, TOP_DOWN), COLOR_ARROW_ON);
    assert_eq!((COLOR_FOLLOW_ON, COLOR_FOLLOW_OFF), (9, 11));
}

#[test]
fn follow_needs_a_digitone_that_can_be_asked() {
    let mut s = fresh_in(State::RemoteOff);
    pair(&mut s);
    assert!(!s.follow);
    assert_eq!(msg(&mut s), "DN2 NOT READY");
    s.set_live(State::Live, true, false);
    pair(&mut s);
    assert!(!s.follow);
    assert_eq!(msg(&mut s), "DN2 CANNOT FOLLOW");
    s.set_live(State::Live, true, true);
    pair(&mut s);
    assert!(s.follow);
    s.set_live(State::Asking, true, true);
    assert!(s.follow && !s.following());
    pair(&mut s);
    assert!(!s.follow);
    assert_eq!(msg(&mut s), "FOLLOW OFF");
}

#[test]
fn follow_takes_the_digitones_track() {
    let mut s = fresh();
    s.on_active_track(5);
    assert_eq!(s.notes.track, 0);
    s.tick(1000);
    pair(&mut s);
    msg(&mut s);
    s.tick(1000 + FOLLOW_HOLD_MS - 1);
    s.on_active_track(5);
    assert_eq!(s.notes.track, 0);
    s.tick(1000 + FOLLOW_HOLD_MS);
    s.on_active_track(5);
    assert_eq!(s.notes.track, 5);
    assert_eq!(colour(&s, 5, 1), COLOR_TRACK_CURRENT);
    assert_eq!(msg(&mut s), "");
    s.on_active_track(16);
    assert_eq!(s.notes.track, 5);
    s.on_active_track(5);
    assert_eq!(s.notes.track, 5);
}

#[test]
fn custom_enters_the_step_modes_and_cycles_them() {
    let mut s = fresh();
    assert_eq!(s.mode, Mode::Note);
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(
        (s.mode, s.step_kind, s.step.kind),
        (Mode::Step, Kind::Melodic, Kind::Melodic)
    );
    assert_eq!(msg(&mut s), "MELODIC STEP");
    acts(&mut s, top(TOP_CUSTOM, 0));
    assert_eq!(s.mode, Mode::Step);
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!((s.step_kind, s.step.kind), (Kind::Drum, Kind::Drum));
    assert_eq!(msg(&mut s), "DRUM STEP");
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.step_kind, Kind::Melodic);
}

#[test]
fn a_tap_on_note_goes_back_to_note_mode_a_hold_does_not() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    s.tick(1000);
    acts(&mut s, top(TOP_NOTE, 127));
    assert!(s.page && s.mode == Mode::Step);
    s.tick(1000 + TAP_MS - 1);
    acts(&mut s, top(TOP_NOTE, 0));
    assert!(!s.page && s.mode == Mode::Note);
    assert_eq!(msg(&mut s), "NOTE MODE");
    acts(&mut s, top(TOP_CUSTOM, 127));
    msg(&mut s);
    s.tick(5000);
    acts(&mut s, top(TOP_NOTE, 127));
    s.tick(5000 + TAP_MS);
    acts(&mut s, top(TOP_NOTE, 0));
    assert_eq!(s.mode, Mode::Step);
    s.tick(6000);
    acts(&mut s, top(TOP_NOTE, 127));
    press_release(&mut s, pad(0, 6, 100));
    s.tick(6100);
    acts(&mut s, top(TOP_NOTE, 0));
    assert_eq!((s.mode, s.notes.key), (Mode::Step, 1));
    s.tick(7000);
    press_release(&mut s, top(TOP_NOTE, 127));
    assert_eq!(s.mode, Mode::Note);
    press_release(&mut s, top(TOP_NOTE, 127));
    assert_eq!(s.mode, Mode::Note);
}

#[test]
fn up_and_down_are_the_octave_except_in_drum_step() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, top(TOP_UP, 127));
    assert_eq!(s.notes.octave, 4);
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, top(TOP_UP, 127));
    acts(&mut s, top(TOP_DOWN, 127));
    assert_eq!(s.notes.octave, 4);
    assert_eq!((top_colour(&s, TOP_UP), top_colour(&s, TOP_DOWN)), (0, 0));
}

#[test]
fn a_drum_pad_on_another_track_selects_and_plays_while_stopped() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(
        (s.mode, s.step_kind, s.transport, s.notes.track),
        (Mode::Step, Kind::Drum, false, 0)
    );
    let out = acts(&mut s, pad(3, 0, 127));
    let got: Vec<(ActKind, u8)> = out.iter().map(|a| (a.kind, a.track)).collect();
    assert_eq!(got, [(ActKind::Select, 15), (ActKind::TrackOn, 15)]);
    assert_eq!(s.notes.track, 15);
    let a = act(&mut s, pad(3, 0, 0)).unwrap();
    assert_eq!((a.kind, a.track), (ActKind::TrackOff, 15));
    let out = acts(&mut s, pad(3, 0, 127));
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].kind, out[0].track), (ActKind::TrackOn, 15));
    acts(&mut s, pad(3, 0, 0));
    s.set_transport(true);
    let out = acts(&mut s, pad(0, 3, 127));
    assert_eq!(out.len(), 1);
    assert_eq!(
        (out[0].kind, out[0].track, s.notes.track),
        (ActKind::Select, 0, 0)
    );
}

#[test]
fn the_session_button_held_is_a_colour_chart() {
    let mut s = fresh();
    assert_eq!(top_colour(&s, TOP_SESSION), COLOR_PALETTE_OFF);
    msg(&mut s);
    hold_session(&mut s);
    assert_eq!(s.mode, Mode::Palette);
    assert_eq!(msg(&mut s), "COLOURS 0-63");
    let f = frame(&s);
    assert_eq!(
        f.led[TOP0 + usize::from(TOP_SESSION)].color,
        COLOR_PALETTE_ON
    );
    let at = |i: usize| f.led[PAD0 + i].color;
    assert_eq!((at(56), at(57), at(63)), (0, 1, 7));
    assert_eq!((at(51), at(0), at(7)), (11, 56, 63));
    assert!((0..64).all(|i| at(i) < 64));
    empty(&acts(&mut s, pad(3, 6, 100)));
    assert_eq!(msg(&mut s), "COLOUR 11");
    empty(&acts(&mut s, pad(3, 6, 0)));
    acts(&mut s, top(TOP_SESSION, 0));
    assert_eq!((s.mode, s.palette_page), (Mode::Palette, 0));
    acts(&mut s, top(TOP_SESSION, 127));
    assert_eq!(s.palette_page, 1);
    assert_eq!(msg(&mut s), "COLOURS 64-127");
    let f = frame(&s);
    let at = |i: usize| f.led[PAD0 + i].color;
    assert_eq!((at(56), at(0), at(7)), (64, 120, 127));
    empty(&acts(&mut s, pad(0, 0, 100)));
    assert_eq!(msg(&mut s), "COLOUR 120");
    acts(&mut s, top(TOP_SESSION, 127));
    assert_eq!(s.mode, Mode::Note);
    assert_eq!(msg(&mut s), "COLOURS OFF");
    assert_eq!(colour(&s, 0, 0), COLOR_ROOT);
    assert_eq!(top_colour(&s, TOP_SESSION), COLOR_PALETTE_OFF);
    acts(&mut s, top(TOP_CUSTOM, 127));
    hold_session(&mut s);
    acts(&mut s, top(TOP_SESSION, 0));
    acts(&mut s, top(TOP_SESSION, 127));
    acts(&mut s, top(TOP_SESSION, 127));
    assert_eq!(s.mode, Mode::Step);
    hold_session(&mut s);
    acts(&mut s, top(TOP_NOTE, 127));
    s.tick(s.now_ms + 100);
    acts(&mut s, top(TOP_NOTE, 0));
    assert_eq!(s.mode, Mode::Note);
}

#[test]
fn the_mode_buttons_light() {
    let mut s = fresh();
    assert_eq!(top_colour(&s, TOP_NOTE), COLOR_MODE);
    assert_eq!(top_colour(&s, TOP_CUSTOM), COLOR_CUSTOM_MELODIC_DIM);
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(top_colour(&s, TOP_NOTE), COLOR_MODE_DIM);
    assert_eq!(top_colour(&s, TOP_CUSTOM), COLOR_CUSTOM_MELODIC);
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(top_colour(&s, TOP_CUSTOM), COLOR_CUSTOM_DRUM);
    let colours = (
        COLOR_CUSTOM_MELODIC,
        COLOR_CUSTOM_MELODIC_DIM,
        COLOR_CUSTOM_DRUM,
        COLOR_CUSTOM_DRUM_DIM,
    );
    assert_eq!(colours, (45, 47, 13, 15));
    press_release(&mut s, top(TOP_NOTE, 127));
    assert_eq!(s.mode, Mode::Note);
    assert_eq!(top_colour(&s, TOP_NOTE), COLOR_MODE);
    assert_eq!(top_colour(&s, TOP_CUSTOM), COLOR_CUSTOM_DRUM_DIM);
}
