//! The pages: which to read, track switches, the paged view, stale reads.

use super::{NONE, Rig, page_of};
use crate::step::{
    COLOR_HEAD, COLOR_OFF, COLOR_ON, COLOR_PAGE_LOOP, COLOR_PAGE_ON, EDIT_HOLD_MS, HEAD_MS, Kind,
    STALE_MS,
};

#[test]
fn the_block_pads_before_and_after_the_read() {
    let mut r = Rig::new(Kind::Drum);
    assert_eq!(
        (r.colour(4, 3), r.colour(7, 0)),
        (0, 0),
        "nothing known: dark"
    );
    r.feed(0, 3, true);
    assert_eq!(r.colour(4, 3), COLOR_PAGE_ON);
    assert_eq!(r.colour(7, 3), COLOR_PAGE_ON);
    assert_eq!(r.colour(4, 2), COLOR_PAGE_LOOP);
    assert_eq!(r.colour(5, 2), COLOR_PAGE_LOOP);
    assert_eq!(
        (r.colour(6, 2), r.colour(7, 2)),
        (0, 0),
        "blocks 6, 7 do not exist"
    );
    assert_eq!(r.press(6, 2, 100), NONE);
    assert_eq!(r.s.first_page, 0);
    assert_eq!(r.press(5, 2, 100), NONE);
    assert_eq!(r.s.first_page, 2, "block 5 is on page 3");
    assert_eq!(r.colour(5, 2), COLOR_PAGE_ON);
    assert_eq!(r.colour(4, 3), COLOR_PAGE_LOOP);
    assert_eq!(r.colour(0, 7), 0, "the new page is not read yet");
    assert_eq!((r.colour(4, 1), r.colour(7, 0)), (0, 0));
}

#[test]
fn which_pages_to_read() {
    let mut r = Rig::new(Kind::Drum);
    assert_eq!(r.s.wanted(), [0], "the length is not known: page 0 says it");
    r.feed(0, 4, false);
    assert_eq!(r.s.wanted(), [0, 1]);
    r.press(4, 2, 100);
    assert_eq!(r.s.wanted(), [2, 3]);
    r.press(6, 2, 100);
    assert_eq!(r.s.wanted(), [3], "the last page: no second one");
}

#[test]
fn pages_of_another_track_are_dropped() {
    let mut r = Rig::new(Kind::Drum);
    let other = page_of(5, 0, 4, true);
    r.feed(0, 4, true);
    r.on_page(&other);
    assert_eq!(
        r.press(0, 7, 100).len(),
        1,
        "a late answer for track 6 is dropped"
    );
    r.n.track = 5;
    assert_eq!(
        r.press(0, 7, 100),
        NONE,
        "never acts on another track's page"
    );
    assert_eq!(r.colour(4, 7), COLOR_ON, "but still shows it");
    r.on_page(&other);
    let o = r.press(0, 7, 100);
    assert_eq!((o.len(), o[0].track), (1, 5));
}

#[test]
fn a_track_switch_does_not_blank_the_steps() {
    let mut r = Rig::new(Kind::Drum);
    let mut next = page_of(5, 0, 4, false);
    r.feed(0, 4, true);
    r.feed(1, 4, true);
    r.now = 5000;
    r.s.pages_ms = 5000;
    r.n.track = 5;
    assert!(r.s.urgent(5) && !r.s.urgent(0));
    assert_eq!(r.colour(0, 7), COLOR_ON);
    assert_eq!(r.colour(4, 6), COLOR_ON);
    assert_eq!(r.colour(1, 7), COLOR_OFF);
    r.now = 5000 + STALE_MS - 1;
    assert_eq!(r.colour(0, 7), COLOR_ON);
    r.now = 5000;
    r.on_page(&next);
    assert_eq!(r.colour(0, 7), COLOR_OFF);
    assert_eq!(
        r.colour(0, 5),
        COLOR_ON,
        "the second page still the old one"
    );
    assert!(r.s.urgent(5));
    next.page = 1;
    r.on_page(&next);
    assert_eq!(r.colour(0, 5), COLOR_OFF);
    assert!(!r.s.urgent(5));
}

#[test]
fn steps_of_a_track_that_never_answers_go_dark_not_wrong() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, true);
    r.s.pages_ms = 3000;
    r.n.track = 5;
    r.now = 3000 + STALE_MS - 1;
    assert_eq!(r.colour(0, 7), COLOR_ON);
    r.now = 3000 + STALE_MS;
    assert_eq!(r.colour(0, 7), 0);
}

#[test]
fn urgent_with_no_pages_yet_and_a_moved_window() {
    let mut r = Rig::new(Kind::Drum);
    assert!(r.s.urgent(0));
    r.press(6, 3, 100);
    assert!(r.s.urgent(0));
    r.feed(0, 4, false);
    r.feed(1, 4, false);
    assert!(!r.s.urgent(0));
    r.press(4, 2, 100);
    assert!(r.s.urgent(0), "the window moved to pages not read yet");
}

#[test]
fn a_read_does_not_undo_a_press_for_a_moment() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, false);
    r.now = 5000;
    r.press(2, 7, 100);
    r.feed(0, 4, false);
    assert_eq!(r.colour(2, 7), COLOR_ON);
    r.now = 5000 + EDIT_HOLD_MS;
    r.feed(0, 4, false);
    assert_eq!(r.colour(2, 7), COLOR_OFF);
}

#[test]
fn a_shorter_pattern_pulls_the_window_back() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, false);
    r.press(6, 2, 100);
    assert_eq!(r.s.first_page, 3);
    r.feed(0, 2, false);
    assert_eq!((r.s.first_page, r.s.pages_known), (1, 2));
}

#[test]
fn the_steps_past_the_length_are_dark() {
    let mut r = Rig::new(Kind::Drum);
    let mut pg = page_of(0, 0, 1, true);
    pg.length = 12;
    r.on_page(&pg);
    assert_eq!(r.colour(3, 7), COLOR_OFF);
    assert_eq!((r.colour(4, 6), r.colour(7, 6)), (0, 0));
    assert_eq!(r.colour(0, 5), 0, "a page that is not there");
}

#[test]
fn the_step_that_played_is_lit_for_a_moment() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, true);
    r.now = 2000;
    r.s.on_push(0, 4, 2000);
    assert_eq!(r.colour(4, 7), COLOR_HEAD);
    assert_eq!(r.s.head_fade_ms(2000), HEAD_MS);
    r.now = 2000 + HEAD_MS - 1;
    assert_eq!(r.colour(4, 7), COLOR_HEAD);
    r.now = 2000 + HEAD_MS;
    assert_eq!(r.colour(4, 7), COLOR_ON);
    assert_eq!(r.s.head_fade_ms(r.now), 0);
    r.s.on_push(3, 4, r.now);
    assert_eq!(r.colour(4, 7), COLOR_ON, "another track's note");
    r.s.on_push(0, 20, r.now);
    r.feed(1, 4, true);
    assert_eq!(r.colour(4, 5), COLOR_HEAD);
}

#[test]
fn a_pushed_note_on_an_empty_step_makes_the_page_stale() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, true);
    r.s.on_push(0, 4, r.now);
    assert!(!r.s.take_stale());
    r.s.on_push(0, 5, r.now);
    assert!(r.s.take_stale() && !r.s.take_stale(), "once");
    r.s.on_push(0, 5, r.now);
    r.feed(0, 4, true);
    assert!(!r.s.take_stale(), "a page came");
    r.s.on_push(0, 20, r.now);
    assert!(
        !r.s.take_stale(),
        "a page not held: the urgent read covers it"
    );
}
