//! The Digitone's scale, synced with the Launchpad.

use super::*;
use crate::scales;

#[test]
fn the_digitones_scale_is_taken_when_first_read_and_when_it_changes() {
    let mut s = fresh();
    assert_eq!((scale_idx(&s), s.notes.key), (Some(1), 0));
    s.on_dn2_scale(6, Some(9));
    assert_eq!((scale_idx(&s), s.notes.key, s.scale_page), (Some(6), 9, 0));
    s.on_dn2_scale(30, Some(2));
    assert_eq!((scale_idx(&s), s.notes.key, s.scale_page), (Some(30), 2, 1));
    s.on_dn2_scale(3, Some(2));
    assert_eq!((scale_idx(&s), s.notes.key, s.scale_page), (Some(3), 2, 0));
    assert_eq!(msg(&mut s), "");
    s.on_dn2_scale(99, Some(0));
    assert_eq!(scale_idx(&s), Some(3));
}

#[test]
fn an_unchanged_reading_leaves_the_launchpads_choice_alone() {
    let mut s = fresh();
    s.on_dn2_scale(1, Some(0));
    acts(&mut s, top(TOP_NOTE, 127));
    let a = act(&mut s, pad(2, 3, 100)).unwrap();
    assert_eq!((a.kind, a.note), (ActKind::Scale, 2));
    acts(&mut s, top(TOP_NOTE, 0));
    s.on_dn2_scale(1, Some(0));
    s.on_dn2_scale(1, Some(0));
    assert_eq!(scale_idx(&s), Some(2));
    s.on_dn2_scale(2, Some(0));
    assert_eq!(scale_idx(&s), Some(2));
    s.on_dn2_scale(5, Some(0));
    assert_eq!(scale_idx(&s), Some(5));
}

#[test]
fn the_first_reading_after_live_control_comes_back_is_taken_again() {
    let mut s = fresh();
    s.on_dn2_scale(4, Some(7));
    assert_eq!((scale_idx(&s), s.notes.key), (Some(4), 7));
    s.scale = scales::get(9).unwrap();
    s.notes.key = 1;
    s.on_dn2_scale(4, Some(7));
    assert_eq!((scale_idx(&s), s.notes.key), (Some(9), 1));
    s.set_live(State::Asking, true, true);
    s.set_live(State::Live, true, true);
    s.on_dn2_scale(4, Some(7));
    assert_eq!((scale_idx(&s), s.notes.key), (Some(4), 7));
}

#[test]
fn a_digitone_without_the_root_leaves_the_key() {
    let mut s = fresh();
    s.notes.key = 5;
    s.on_dn2_scale(6, None);
    assert_eq!((scale_idx(&s), s.notes.key), (Some(6), 5));
    s.on_dn2_scale(6, Some(3));
    assert_eq!(s.notes.key, 3);
    s.on_dn2_scale(6, Some(3));
    s.notes.key = 8;
    s.on_dn2_scale(6, Some(3));
    assert_eq!(s.notes.key, 8);
    s.on_dn2_scale(6, Some(10));
    assert_eq!(s.notes.key, 10);
    s.on_dn2_scale(6, Some(12));
    assert_eq!(s.notes.key, 10);
}
