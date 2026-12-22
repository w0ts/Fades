//! The scale page (Note held).

use super::*;
use crate::note::{COLOR_IN_SCALE, COLOR_ROOT, Layout, Scale};
use crate::scales;

fn page_open(s: &mut Surface) {
    acts(s, top(TOP_NOTE, 127));
}

fn page_close(s: &mut Surface) {
    acts(s, top(TOP_NOTE, 0));
}

fn note_on(s: &mut Surface, ev: Ev) -> Option<u8> {
    act(s, ev)
        .filter(|a| a.kind == ActKind::NoteOn)
        .map(|a| a.note)
}

#[test]
fn the_note_button_opens_the_page_while_held() {
    let mut s = fresh();
    assert!(!s.page);
    page_open(&mut s);
    assert!(s.page);
    page_close(&mut s);
    assert!(!s.page);
    assert_eq!(note_on(&mut s, pad(0, 0, 100)), Some(48));
}

#[test]
fn page_pads_edit_the_key_and_do_not_play() {
    let mut s = fresh();
    page_open(&mut s);
    for (x, y, key) in [
        (4, 5, 7),
        (0, 6, 1),
        (3, 6, 6),
        (6, 5, 11),
        (2, 5, 4),
        (7, 6, 4),
    ] {
        tap(&mut s, x, y);
        assert_eq!(s.notes.key, key);
    }
    page_close(&mut s);
    assert_eq!(note_on(&mut s, pad(0, 0, 100)), Some(52));
}

#[test]
fn page_picks_the_scale_and_browses_its_pages() {
    let mut s = fresh();
    page_open(&mut s);
    tap(&mut s, 2, 3);
    assert_eq!(scale_idx(&s), Some(2));
    tap(&mut s, 6, 2);
    assert_eq!(scale_idx(&s), Some(14));
    tap(&mut s, 7, 2);
    assert_eq!(scale_idx(&s), Some(15));
    tap(&mut s, 1, 4);
    assert_eq!((scale_idx(&s), s.scale_page), (Some(15), 1));
    tap(&mut s, 0, 3);
    assert_eq!(scale_idx(&s), Some(16));
    tap(&mut s, 7, 2);
    assert_eq!(scale_idx(&s), Some(31));
    tap(&mut s, 2, 4);
    assert_eq!((scale_idx(&s), s.scale_page), (Some(31), 2));
    tap(&mut s, 3, 3);
    assert_eq!(scale_idx(&s), Some(35));
    tap(&mut s, 4, 3);
    tap(&mut s, 0, 2);
    assert_eq!(scale_idx(&s), Some(35));
    tap(&mut s, 0, 4);
    tap(&mut s, 6, 3);
    page_close(&mut s);
    assert_eq!(scale_idx(&s), Some(scales::MINOR));
    assert_eq!(note_on(&mut s, pad(2, 0, 100)), Some(51));
}

#[test]
fn the_scale_page_opens_on_the_page_of_the_scale_in_use() {
    let mut s = fresh();
    page_open(&mut s);
    assert_eq!(s.scale_page, 0);
    tap(&mut s, 1, 4);
    assert_eq!(s.scale_page, 1);
    page_close(&mut s);
    page_open(&mut s);
    assert_eq!(s.scale_page, 0);
    tap(&mut s, 2, 3);
    s.scale = scales::get(30).unwrap();
    page_close(&mut s);
    page_open(&mut s);
    assert_eq!(s.scale_page, 1);
    let pages: Vec<u8> = (0..4).map(|x| colour(&s, x, 4)).collect();
    assert_eq!(pages, [AMBER_THIRD, AMBER, AMBER_THIRD, 0]);
    assert_eq!(colour(&s, 6, 2), BLUE);
    tap(&mut s, 2, 4);
    assert_eq!(colour(&s, 3, 3), BLUE_THIRD);
    for (x, y) in [(4, 3), (7, 3), (0, 2), (7, 2)] {
        assert_eq!(colour(&s, x, y), 0);
    }
    tap(&mut s, 0, 4);
    assert_eq!(colour(&s, 0, 4), AMBER);
    assert_eq!(colour(&s, 6, 2), BLUE_THIRD);
    assert_eq!(colour(&s, 1, 3), BLUE_THIRD);
}

#[test]
fn page_picks_the_layout_and_the_switches() {
    let mut s = fresh();
    page_open(&mut s);
    tap(&mut s, 6, 7);
    assert_eq!(s.notes.layout, Layout::Chromatic);
    tap(&mut s, 1, 7);
    assert!(s.notes.horizontal);
    tap(&mut s, 4, 7);
    assert_eq!(s.notes.layout, Layout::Chords);
    assert!(!s.notes.horizontal);
    tap(&mut s, 5, 7);
    assert_eq!(s.notes.layout, Layout::Diatonic);
    assert!(s.notes.horizontal);
    tap(&mut s, 1, 7);
    assert!(!s.notes.horizontal);
    tap(&mut s, 1, 7);
    assert!(s.notes.horizontal);
    tap(&mut s, 0, 7);
    assert!(s.notes.absolute);
    tap(&mut s, 0, 7);
    assert!(!s.notes.absolute);
    tap(&mut s, 3, 7);
    tap(&mut s, 7, 7);
    assert_eq!(s.notes.layout, Layout::Diatonic);
    assert!(!s.notes.absolute);
}

#[test]
fn the_pages_bottom_rows_select_the_track() {
    let mut s = fresh();
    page_open(&mut s);
    let a = act(&mut s, pad(2, 1, 127)).unwrap();
    assert_eq!((a.kind, a.track, s.notes.track), (ActKind::Select, 2, 2));
    assert_eq!(msg(&mut s), "TRACK 3");
    empty(&acts(&mut s, pad(2, 1, 0)));
    let a = act(&mut s, pad(5, 0, 127)).unwrap();
    assert_eq!((a.kind, a.track, s.notes.track), (ActKind::Select, 13, 13));
    assert_eq!(msg(&mut s), "TRACK 14");
    acts(&mut s, pad(5, 0, 0));
    empty(&acts(&mut s, pad(5, 0, 127)));
    acts(&mut s, pad(5, 0, 0));
    assert_eq!(colour(&s, 5, 0), COLOR_TRACK_CURRENT);
    assert_eq!(colour(&s, 2, 1), COLOR_TRACK_IDLE);
    assert_eq!(colour(&s, 0, 0), COLOR_TRACK_IDLE);
    assert_eq!((s.notes.octave, s.notes.key), (3, 0));
    press_release(&mut s, pad(7, 7, 127));
    assert_eq!(s.track_pads, TrackPads::Trigger);
    let a = act(&mut s, pad(0, 1, 127)).unwrap();
    assert_eq!((a.kind, a.track, s.track_held), (ActKind::Select, 0, 0));
}

#[test]
fn page_steps_the_circle_of_fifths() {
    let mut s = fresh();
    page_open(&mut s);
    for (x, y, key) in [(7, 5, 7), (7, 5, 2), (6, 6, 7), (6, 6, 0), (6, 6, 5)] {
        tap(&mut s, x, y);
        assert_eq!(s.notes.key, key);
    }
}

#[test]
fn page_goes_to_the_relative_scale_and_back() {
    let mut s = fresh();
    page_open(&mut s);
    let steps = [
        ((2, 6), scales::MINOR, 9),
        ((2, 6), scales::MAJOR, 0),
        ((3, 2), scales::HARMONIC_MINOR, 0),
        ((2, 6), scales::MAJOR, 3),
        ((2, 6), scales::HARMONIC_MINOR, 0),
        ((0, 2), scales::MINOR_PENTATONIC, 0),
        ((2, 6), scales::MAJOR_PENTATONIC, 3),
        ((2, 6), scales::MINOR_PENTATONIC, 0),
        ((2, 3), 2, 0),
        ((2, 6), 2, 0),
    ];
    for ((x, y), idx, key) in steps {
        tap(&mut s, x, y);
        assert_eq!((scale_idx(&s), s.notes.key), (Some(idx), key));
    }
}

#[test]
fn the_page_lights_its_choices() {
    let mut s = fresh();
    assert_eq!(
        (colour(&s, 0, 0), colour(&s, 1, 0)),
        (COLOR_ROOT, COLOR_IN_SCALE)
    );
    page_open(&mut s);
    let expect = [
        ((5, 7), RED),
        ((4, 7), RED_THIRD),
        ((6, 7), RED_THIRD),
        ((1, 7), GREEN),
        ((0, 7), RED_THIRD),
        ((2, 7), COLOR_FIXED_VEL_OFF),
        ((3, 7), 0),
        ((7, 7), COLOR_MODE),
        ((0, 5), GREEN),
        ((1, 5), GREEN_THIRD),
        ((0, 6), GREEN_THIRD),
        ((2, 6), BLUE),
        ((6, 6), BLUE),
        ((7, 5), BLUE),
        ((7, 6), 0),
        ((1, 3), BLUE),
        ((0, 3), BLUE_THIRD),
        ((7, 2), BLUE_THIRD),
        ((0, 4), AMBER),
        ((1, 4), AMBER_THIRD),
        ((3, 4), 0),
        ((0, 1), COLOR_TRACK_CURRENT),
        ((7, 0), COLOR_TRACK_IDLE),
        ((0, 0), COLOR_TRACK_IDLE),
    ];
    for ((x, y), c) in expect {
        assert_eq!(colour(&s, x, y), c, "pad ({x}, {y})");
    }
    tap(&mut s, 6, 7);
    assert_eq!((colour(&s, 1, 7), colour(&s, 6, 7)), (GREEN, RED));
    assert_eq!(colour(&s, 5, 7), RED_THIRD);
    tap(&mut s, 4, 7);
    assert_eq!((colour(&s, 4, 7), colour(&s, 1, 7)), (RED, GREEN_THIRD));
    tap(&mut s, 4, 5);
    assert_eq!((colour(&s, 4, 5), colour(&s, 0, 5)), (GREEN, GREEN_THIRD));
    tap(&mut s, 1, 6);
    assert_eq!((colour(&s, 1, 6), colour(&s, 4, 5)), (GREEN, GREEN_THIRD));
    tap(&mut s, 0, 7);
    assert_eq!(colour(&s, 0, 7), RED);
}

#[test]
fn a_scale_not_in_the_list_marks_none_and_has_no_relative() {
    static OWN: Scale = Scale::from_mask("Own", 0xAB5);
    let mut s = fresh();
    s.scale = &OWN;
    page_open(&mut s);
    for y in 0..4 {
        for x in 0..8 {
            assert_ne!(colour(&s, x, y), BLUE);
        }
    }
    tap(&mut s, 0, 6);
    tap(&mut s, 2, 6);
    assert_eq!(s.scale, &OWN);
}

#[test]
fn a_note_down_before_the_page_still_ends() {
    let mut s = fresh();
    assert_eq!(note_on(&mut s, pad(0, 0, 100)), Some(48));
    page_open(&mut s);
    let a = act(&mut s, pad(0, 0, 0)).unwrap();
    assert_eq!((a.kind, a.note), (ActKind::NoteOff, 48));
    page_close(&mut s);
    empty(&acts(&mut s, pad(0, 0, 0)));
}

#[test]
fn the_buttons_still_work_on_the_page_and_note_stays_lit() {
    let mut s = fresh();
    page_open(&mut s);
    acts(&mut s, top(TOP_UP, 127));
    assert_eq!(s.notes.octave, 4);
    assert_eq!(top_colour(&s, TOP_NOTE), COLOR_MODE);
    assert_eq!(top_colour(&s, TOP_UP), COLOR_ARROW_ON);
}

/// The message is "<prefix><name>", upper case, cut to a screen's width.
fn says(s: &mut Surface, prefix: &str, name: &str) -> bool {
    msg(s) == crate::surface::messages::screen_text(&format!("{prefix}{name}"))
}

#[test]
fn the_scale_page_says_what_it_did() {
    let mut s = fresh();
    page_open(&mut s);
    let said = [
        ((0, 7), "ABSOLUTE ROOT ON"),
        ((0, 7), "ABSOLUTE ROOT OFF"),
        ((1, 7), "HORIZONTAL OFF"),
        ((4, 7), "LAYOUT CHORDS"),
        ((1, 7), "DIATONIC ONLY"),
        ((6, 7), "LAYOUT CHROMATIC"),
        ((5, 7), "LAYOUT DIATONIC"),
        ((7, 7), "TRACK PADS TRIGGER"),
        ((0, 6), "KEY C#"),
        ((2, 5), "KEY E"),
        ((7, 5), "KEY B"),
        ((6, 6), "KEY E"),
    ];
    for ((x, y), text) in said {
        tap(&mut s, x, y);
        assert_eq!(msg(&mut s), text, "pad ({x}, {y})");
    }
    tap(&mut s, 1, 3);
    assert!(says(&mut s, "SCALE ", scales::get(1).unwrap().name));
    tap(&mut s, 4, 2);
    assert_eq!(scale_idx(&s), Some(12));
    assert!(says(&mut s, "SCALE ", scales::get(12).unwrap().name));
    for ((x, y), text) in [
        ((1, 4), "SCALES 17-32"),
        ((2, 4), "SCALES 33-36"),
        ((0, 4), "SCALES 1-16"),
        ((6, 1), "TRACK 7"),
    ] {
        tap(&mut s, x, y);
        assert_eq!(msg(&mut s), text);
    }
}

#[test]
fn the_relative_scale_says_key_and_scale() {
    let mut s = fresh();
    page_open(&mut s);
    tap(&mut s, 2, 6);
    assert!(says(&mut s, "A ", scales::get(scales::MINOR).unwrap().name));
    tap(&mut s, 2, 6);
    assert!(says(&mut s, "C ", scales::get(scales::MAJOR).unwrap().name));
    s.scale = scales::get(2).unwrap();
    tap(&mut s, 2, 6);
    assert_eq!(msg(&mut s), "NO RELATIVE SCALE");
}

#[test]
fn scale_and_key_acts_carry_both() {
    let mut s = fresh();
    page_open(&mut s);
    let a = act(&mut s, pad(2, 5, 100)).unwrap();
    assert_eq!((a.kind, a.note, a.vel), (ActKind::Scale, 1, 4));
    empty(&acts(&mut s, pad(2, 5, 100)));
    for ((x, y), vel) in [((7, 5), 11), ((6, 6), 4), ((0, 6), 1)] {
        assert_eq!(act(&mut s, pad(x, y, 100)).unwrap().vel, vel);
    }
    let a = act(&mut s, pad(2, 6, 100)).unwrap();
    assert_eq!((a.note, a.vel), (6, 10));
    let a = act(&mut s, pad(3, 2, 100)).unwrap();
    assert_eq!((a.note, a.vel), (11, 10));
}

#[test]
fn page_presses_that_change_nothing_send_nothing() {
    let mut s = fresh();
    page_open(&mut s);
    empty(&acts(&mut s, pad(1, 3, 100)));
    empty(&acts(&mut s, pad(1, 4, 100)));
    assert_eq!(s.scale_page, 1);
    empty(&acts(&mut s, pad(0, 4, 100)));
    assert_eq!(s.scale_page, 0);
    empty(&acts(&mut s, pad(4, 4, 100)));
    assert_eq!(s.scale_page, 0);
    empty(&acts(&mut s, pad(5, 7, 100)));
}
