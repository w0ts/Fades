//! The playhead: the host's beat, the Digitone's own clock, the phase.

use super::Rig;
use crate::step::{
    COLOR_HEAD, COLOR_OFF, COLOR_ON, COLOR_PLAYHEAD, COLOR_PLAYHEAD_NOTE, HEAD_MS, Kind,
    RT_ALIVE_MS,
};

/// `n` MIDI clock ticks from the Digitone, 20 ms apart.
fn ticks(r: &mut Rig, n: u32) {
    for _ in 0..n {
        r.now += 20;
        r.s.on_rt(0xF8, r.now);
    }
}

/// The drum mode with a pattern of `pages` (trigs on page 0 if `trigs`),
/// the two first pages read.
fn rig(pages: u8, trigs: bool) -> Rig {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, pages, trigs);
    r.feed(1, pages, false);
    r
}

fn is_head(c: u8) -> bool {
    c == COLOR_PLAYHEAD || c == COLOR_PLAYHEAD_NOTE
}

#[test]
fn the_playhead_runs_on_the_clock() {
    let mut r = rig(4, true);
    r.s.set_clock(true, 0);
    assert_eq!(r.colour(0, 7), COLOR_PLAYHEAD_NOTE);
    r.s.set_clock(true, 1);
    assert_eq!((r.colour(1, 7), r.colour(0, 7)), (COLOR_PLAYHEAD, COLOR_ON));
    r.s.set_clock(true, 9);
    assert_eq!(r.colour(1, 6), COLOR_PLAYHEAD);
    r.s.set_clock(true, 17);
    assert_eq!(r.colour(1, 5), COLOR_PLAYHEAD);
    r.s.set_clock(true, 64 + 2);
    assert_eq!(r.colour(2, 7), COLOR_PLAYHEAD, "a pattern of 64 wraps");
    r.s.set_clock(true, 40);
    for y in 4..8 {
        for x in 0..8 {
            assert!(!is_head(r.colour(x, y)), "step 40 is not shown");
        }
    }
    r.s.set_clock(false, 5);
    assert_eq!(r.colour(5, 7), COLOR_OFF);
}

#[test]
fn a_pushed_note_corrects_the_playhead() {
    let mut r = rig(2, false);
    r.s.set_clock(true, 100);
    assert_eq!(r.colour(4, 7), COLOR_PLAYHEAD);
    r.s.on_push(0, 7, r.now);
    assert_eq!(
        (r.colour(7, 7), r.colour(4, 7)),
        (COLOR_PLAYHEAD, COLOR_OFF)
    );
    r.s.set_clock(true, 101);
    assert_eq!(r.colour(0, 6), COLOR_PLAYHEAD);
}

#[test]
fn the_playhead_follows_the_digitones_own_transport() {
    let mut r = rig(4, true);
    ticks(&mut r, 10);
    assert_eq!(
        (r.colour(0, 7), r.colour(1, 7)),
        (COLOR_ON, COLOR_OFF),
        "ticks with no Start"
    );
    r.s.on_rt(0xFA, r.now);
    ticks(&mut r, 1);
    assert_eq!(r.colour(0, 7), COLOR_PLAYHEAD_NOTE);
    ticks(&mut r, 5);
    assert_eq!((r.colour(1, 7), r.colour(0, 7)), (COLOR_PLAYHEAD, COLOR_ON));
    ticks(&mut r, 6 * 8);
    assert_eq!(r.colour(1, 6), COLOR_PLAYHEAD);
    ticks(&mut r, 6 * 55);
    assert_eq!(
        r.colour(0, 7),
        COLOR_PLAYHEAD_NOTE,
        "64 steps: back to the first"
    );
    r.s.on_rt(0xFC, r.now);
    ticks(&mut r, 3);
    assert_eq!(r.colour(0, 7), COLOR_ON);
    assert_eq!(r.s.rt_counts(), (10 + 1 + 5 + 48 + 330 + 3, 1, 1));
    r.s.on_rt(0xFB, r.now);
    ticks(&mut r, 1);
    assert!(r.s.rt.run);
    assert_eq!(r.colour(0, 7), COLOR_PLAYHEAD_NOTE);
}

#[test]
fn the_digitones_clock_wins_over_the_hosts_and_goes_away_when_it_stops_ticking() {
    let mut r = rig(4, false);
    r.s.set_clock(true, 3);
    assert_eq!(r.colour(3, 7), COLOR_PLAYHEAD);
    r.s.on_rt(0xFA, r.now);
    ticks(&mut r, 6 * 10 + 1);
    assert_eq!(
        (r.colour(2, 6), r.colour(3, 7)),
        (COLOR_PLAYHEAD, COLOR_OFF)
    );
    r.now += RT_ALIVE_MS;
    assert_eq!(
        (r.colour(3, 7), r.colour(2, 6)),
        (COLOR_PLAYHEAD, COLOR_OFF)
    );
}

#[test]
fn a_pushed_note_teaches_the_digitones_clock_phase() {
    let mut r = rig(2, false);
    r.s.on_rt(0xFA, r.now);
    ticks(&mut r, 6 * 3 + 1);
    r.s.on_push(0, 5, r.now);
    assert_eq!(
        (r.colour(5, 7), r.colour(3, 7)),
        (COLOR_PLAYHEAD, COLOR_OFF)
    );
    ticks(&mut r, 6);
    assert_eq!(r.colour(6, 7), COLOR_PLAYHEAD);
    r.s.on_rt(0xFC, r.now);
    r.s.set_clock(true, 3);
    assert_eq!(
        r.colour(3, 7),
        COLOR_PLAYHEAD,
        "another clock: no phase of its own"
    );
}

#[test]
fn without_a_clock_only_the_note_that_played_shows() {
    let mut r = Rig::new(Kind::Drum);
    r.feed(0, 4, true);
    r.now = 2000;
    r.s.on_push(0, 4, 2000);
    assert_eq!(r.colour(4, 7), COLOR_HEAD);
    r.now = 2000 + HEAD_MS;
    assert_eq!(r.colour(4, 7), COLOR_ON);
}
