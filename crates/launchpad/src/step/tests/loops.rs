//! The loop selector: blocks of 8 steps, ranges, double taps, extension,
//! whole repeats.

use super::{NONE, Rig, page_of};
use crate::act::{Act, ActKind};
use crate::step::{
    BLOCK, BLOCKS, COLOR_HEAD, COLOR_PAGE_LOOP, COLOR_PAGE_ON, COLOR_PAGE_PLAY, COLOR_PLAYHEAD,
    COLOR_SECTION, COLOR_TRACK_PLAYING, Kind, LOOP_HOLD_MS, Loops, REFUSE_MS, TAP_MS, loop_valid,
};

/// The one LOOP act: (first step, length, extension, scope).
fn the_loop(o: &[Act]) -> (u8, u8, u8, u8) {
    assert_eq!(o.len(), 1, "{o:?}");
    assert_eq!(o[0].kind, ActKind::Loop);
    (o[0].note, o[0].vel, o[0].len, o[0].op)
}

#[test]
fn the_pads_are_blocks_of_8_steps() {
    let mut r = Rig::looping(Kind::Drum);
    assert_eq!((BLOCK, BLOCKS), (8, 16));
    assert_eq!(r.lmap(16), "WWWWWWWW........");
    assert_eq!(r.lp(5, 100), NONE);
    assert_eq!(r.lmap(8), "WWWWWWWW");
    assert_eq!(r.s.loop_len, 0);
    assert_eq!(r.lp(5, 0), NONE);
    r.refresh(4);
    assert_eq!(
        r.step_at(0, 7),
        Some(32),
        "block 5: the window of steps 33-64"
    );
    r.now += 1000;
    assert_eq!(r.lp(3, 100), NONE);
    assert_eq!(r.lp(3, 0), NONE);
    r.refresh(4);
    assert_eq!(r.step_at(0, 7), Some(0));
}

#[test]
fn a_default_16_step_pattern_is_two_pads() {
    let mut r = Rig::new(Kind::Drum);
    r.unit.loops = Loops::Fixed;
    r.feed(0, 1, false);
    assert_eq!(r.lmap(3), "WW.");
}

#[test]
fn hold_one_pad_and_press_a_second_is_a_range_of_steps() {
    let mut r = Rig::looping(Kind::Drum);
    r.n.track = 3;
    assert_eq!(r.lp(1, 100), NONE);
    let o = r.lp(3, 100);
    assert_eq!(the_loop(&o), (8, 24, 0, 0));
    assert_eq!(o[0].track, 3);
    assert_eq!(r.s.loop_steps(), (8, 24));
    assert_eq!(r.lp(3, 0), NONE);
    assert_eq!(r.lp(1, 0), NONE);
    assert_eq!(r.s.loop_down, 0);
    assert_eq!(r.lmap(5), ".WWW.");
    assert_eq!(the_loop(&r.range(6, 4)), (32, 24, 0, 0), "either order");
    r.now += 1000;
    r.lp(4, 100);
    r.lp(5, 100);
    r.lp(4, 0);
    assert_eq!(
        the_loop(&r.lp(7, 100)).0,
        40,
        "the range is with the pad still held"
    );
}

#[test]
fn the_same_pad_twice_within_the_tap_time_is_one_block() {
    let mut r = Rig::looping(Kind::Drum);
    assert_eq!(r.lp(2, 100), NONE);
    assert_eq!(r.lp(2, 0), NONE);
    r.now += TAP_MS - 1;
    assert_eq!(the_loop(&r.lp(2, 100)), (16, 8, 0, 0));
    assert_eq!(r.s.loop_steps(), (16, 8));
    assert_eq!(r.lp(2, 0), NONE);
    let mut r = Rig::looping(Kind::Drum);
    r.lp(2, 100);
    r.lp(2, 0);
    r.now += TAP_MS;
    assert_eq!(r.lp(2, 100), NONE, "too slow");
    assert_eq!(r.s.loop_len, 0);
    r.lp(2, 0);
    r.now += 10;
    r.lp(1, 100);
    r.lp(1, 0);
    assert_eq!(r.lp(2, 100), NONE, "another pad in between");
    assert_eq!(r.s.loop_len, 0);
}

#[test]
fn the_whole_clip_is_no_loop() {
    let mut r = Rig::looping(Kind::Drum);
    assert_eq!(r.range(2, 4).len(), 1);
    assert_eq!(r.s.loop_steps(), (16, 24));
    r.now += 1000;
    assert_eq!(the_loop(&r.range(0, 7)), (0, 0, 0, 0));
    assert_eq!(r.s.loop_len, 0);
    assert_eq!(r.lmap(8), "WWWWWWWW");
    let mut r = Rig::new(Kind::Drum);
    r.unit.loops = Loops::Fixed;
    let mut pg = page_of(0, 0, 1, false);
    pg.length = 12;
    r.on_page(&pg);
    assert_eq!(r.lmap(3), "WW.");
    assert_eq!(the_loop(&r.range(0, 1)).1, 0, "both blocks: the whole clip");
    r.now += 1000;
    r.lp(1, 100);
    r.lp(1, 0);
    r.now += 10;
    assert_eq!(the_loop(&r.lp(1, 100)), (8, 4, 0, 0), "the cut block alone");
}

#[test]
fn a_range_past_the_clip_extends_it() {
    let mut r = Rig::extending(2, 128);
    assert_eq!(
        r.lmap(16),
        "WWWW............",
        "past the clip: dark but pressable"
    );
    assert_eq!(COLOR_SECTION, COLOR_HEAD);
    assert_eq!(the_loop(&r.range(2, 5)), (16, 32, 48, 0));
    assert_eq!(r.s.loop_steps(), (16, 32));
    assert_eq!(r.lmap(8), "..WWWW..", "shown at once: 6 blocks now");
    let mut pg = page_of(0, 1, 3, false);
    pg.loop_start = 16;
    pg.loop_len = 32;
    r.s.on_page(0, &pg, r.now + 700);
    assert!(r.s.ext.is_none());
    assert_eq!(r.s.pages_known, 3);
    assert_eq!(r.lmap(8), "..WWWW..");
    let mut r = Rig::extending(2, 128);
    assert_eq!(
        the_loop(&r.range(0, 5)),
        (0, 0, 48, 0),
        "the whole new clip: no loop"
    );
    let pg = page_of(0, 0, 2, false);
    r.s.on_page(0, &pg, r.now + 10);
    assert_eq!(r.s.pages_known, 3, "a stale read does not shrink it");
    assert_eq!(r.lcol(5), COLOR_SECTION);
}

#[test]
fn a_double_tap_beyond_the_clip_extends_and_loops_that_block() {
    let mut r = Rig::extending(2, 128);
    assert_eq!(r.lp(6, 100), NONE);
    assert_eq!(r.lp(6, 0), NONE);
    assert_eq!(r.s.loop_len, 0);
    r.now += 100;
    assert_eq!(the_loop(&r.lp(6, 100)), (48, 8, 56, 0));
    assert_eq!(r.s.loop_steps(), (48, 8));
}

#[test]
fn pads_past_the_units_longest_pattern_are_dark_and_ignored() {
    let mut r = Rig::extending(2, 64);
    assert_eq!((r.lcol(7), r.lcol(8), r.lcol(15)), (0, 0, 0));
    assert_eq!(r.lp(7, 100), NONE);
    assert_eq!(r.s.loop_down, 1 << 7, "block 7 exists: the press is taken");
    r.lp(7, 0);
    assert_eq!(r.lp(8, 100), NONE);
    assert_eq!(r.s.loop_down, 0);
    assert_eq!(r.range(0, 12), NONE);
    assert_eq!(r.s.loop_len, 0);
    assert_eq!(the_loop(&r.range(0, 7)), (0, 0, 64, 0));
    let mut r = Rig::extending(2, 128);
    r.unit.loops = Loops::Fixed;
    assert_eq!(r.lcol(4), 0);
    assert_eq!(r.lp(4, 100), NONE);
    assert_eq!(r.s.loop_down, 0);
    let mut r = Rig::extending(2, 128);
    r.unit.loops = Loops::ViewOnly;
    assert_eq!(r.lcol(4), 0);
    assert_eq!(r.lp(4, 100), NONE);
}

#[test]
fn a_double_tap_a_hand_makes_is_seen() {
    for gap in [60, 150, 250, 300, 399] {
        for pages in [1, 3, 4] {
            let mut r = Rig::extending(pages, 64);
            assert_eq!(r.lp(0, 100), NONE);
            r.now += 70;
            assert_eq!(r.lp(0, 0), NONE);
            r.now = r.now + gap - 70; // press to press (60: the release came late)
            assert_eq!(
                the_loop(&r.lp(0, 100)),
                (0, 8, 0, 0),
                "gap {gap}, {pages} pages"
            );
            assert_eq!(r.lp(0, 0), NONE);
            assert_eq!((r.s.loop_steps(), r.s.loop_down), ((0, 8), 0));
        }
    }
    let mut r = Rig::extending(3, 64);
    r.lp(0, 100);
    r.lp(0, 0);
    r.now += TAP_MS;
    assert_eq!(r.lp(0, 100), NONE);
    assert_eq!(r.s.loop_len, 0);
}

#[test]
fn the_lit_pads_are_what_plays() {
    let mut r = Rig::extending(3, 64);
    assert_eq!(r.lmap(8), "WWWWWW..");
    assert_eq!(r.double_tap(0).len(), 1);
    assert_eq!(r.lmap(8), "W.......");
    for (a, b, start, len, map) in [
        (0, 1, 0, 16, "WW......"),
        (0, 2, 0, 24, "WWW....."),
        (1, 2, 8, 16, ".WW....."),
        (0, 5, 0, 0, "WWWWWW.."),
        (4, 5, 32, 16, "....WW.."),
    ] {
        r.now += 1000;
        let (s, l, _, _) = the_loop(&r.range(a, b));
        assert_eq!((s, l), (start, len));
        assert_eq!(r.lmap(8), map);
    }
}

#[test]
fn pad_one_and_two_either_order_and_either_release() {
    for order in 0..4 {
        for pages in [1, 3, 4] {
            let mut r = Rig::extending(pages, 64);
            let first = order & 1;
            let second = 1 - first;
            r.lp(first, 100);
            r.now += 40;
            let o = r.lp(second, 100);
            r.now += 40;
            let want = if pages == 1 { (0, 0) } else { (0, 16) };
            let (s, l, _, _) = the_loop(&o);
            assert_eq!((s, l), want);
            assert_eq!(r.s.loop_steps(), want);
            r.lp(if order & 2 != 0 { first } else { second }, 0);
            r.now += 40;
            r.lp(if order & 2 != 0 { second } else { first }, 0);
            assert_eq!(r.s.loop_down, 0);
            assert_eq!(r.s.loop_steps(), want);
        }
    }
}

#[test]
fn pad_two_alone_then_a_double_tap_on_it() {
    for pages in [1, 3, 4] {
        let mut r = Rig::extending(pages, 64);
        assert_eq!(r.lp(1, 100), NONE);
        assert_eq!(r.lp(1, 0), NONE);
        assert_eq!(r.s.loop_len, 0);
        r.now += 2000;
        r.lp(1, 100);
        r.now += 80;
        r.lp(1, 0);
        r.now += 150;
        assert_eq!(the_loop(&r.lp(1, 100)), (8, 8, 0, 0));
        assert_eq!(r.lp(1, 0), NONE);
        assert_eq!((r.lcol(1), r.lcol(0)), (COLOR_SECTION, 0));
    }
}

#[test]
fn extension_past_the_end_on_a_16_step_clip() {
    let mut r = Rig::extending(1, 64);
    assert_eq!(r.lmap(8), "WW......");
    assert_eq!(the_loop(&r.range(2, 3)), (16, 16, 32, 0));
    assert_eq!(r.lmap(8), "..WW....");
    r.now += 1000;
    assert_eq!(the_loop(&r.double_tap(5)), (40, 8, 48, 0));
    assert_eq!(r.s.loop_steps(), (40, 8));
    r.now += 1000;
    assert_eq!(the_loop(&r.range(0, 7)), (0, 0, 64, 0));
}

#[test]
fn valid_ranges_in_steps() {
    let ok = [
        (16, 0, 16),
        (16, 0, 8),
        (16, 8, 8),
        (64, 0, 32),
        (64, 16, 16),
        (64, 8, 8),
        (64, 0, 64),
        (48, 0, 16),
        (48, 0, 24),
        (48, 0, 48),
        (128, 0, 32),
        (40, 32, 8),
        (40, 32, 16),
    ];
    let refused = [
        (64, 0, 24),
        (64, 8, 48),
        (64, 0, 48),
        (48, 0, 32),
        (128, 0, 40),
        (128, 0, 24),
        (128, 8, 56),
        (40, 0, 16),
        (0, 0, 8),
        (32, 32, 8),
        (32, 0, 0),
    ];
    for (len, start, n) in ok {
        assert!(loop_valid(len, start, n), "{len} {start} {n}");
    }
    for (len, start, n) in refused {
        assert!(!loop_valid(len, start, n), "{len} {start} {n}");
    }
}

#[test]
fn whole_repeats_off_allows_everything() {
    let mut r = Rig::looping(Kind::Drum);
    assert_eq!(the_loop(&r.range(0, 5)), (0, 48, 0, 0));
    assert_eq!(r.s.loop_len, 48);
    assert_ne!(r.lcol(0), COLOR_TRACK_PLAYING);
    assert_ne!(r.lcol(5), COLOR_TRACK_PLAYING);
}

#[test]
fn whole_repeats_on_refuses_a_range_that_does_not_divide() {
    let mut r = Rig::looping(Kind::Drum);
    r.unit.whole = true;
    assert_eq!(r.lp(0, 100), NONE);
    assert_eq!(r.lp(5, 100), NONE);
    assert_eq!(r.s.loop_len, 0);
    assert_eq!(r.lmap(6), "RWWWWR");
    r.now += REFUSE_MS;
    assert_eq!(r.lmap(6), "WWWWWW");
    assert_eq!(r.lp(5, 0), NONE);
    assert_eq!(r.lp(0, 0), NONE);
    assert_eq!(r.s.loop_down, 0);
    r.now += 1000;
    assert_eq!(the_loop(&r.range(0, 3)), (0, 32, 0, 0));
    r.now += 1000;
    assert_eq!(the_loop(&r.range(1, 4)), (8, 32, 0, 0));
}

#[test]
fn whole_repeats_count_the_length_after_the_extension() {
    let mut r = Rig::extending(2, 128);
    r.unit.whole = true;
    assert_eq!(r.range(1, 5), NONE);
    assert!(r.s.ext.is_none());
    assert_eq!(r.s.loop_len, 0);
    assert_eq!(
        (r.lcol(1), r.lcol(5)),
        (COLOR_TRACK_PLAYING, COLOR_TRACK_PLAYING)
    );
    r.now += 1000;
    assert_eq!(the_loop(&r.range(4, 5)), (32, 16, 48, 0));
    r.now += 1000;
    assert_eq!(the_loop(&r.range(0, 5)), (0, 0, 0, 0));
    let mut r = Rig::extending(2, 128);
    r.unit.whole = true;
    assert_eq!(r.range(0, 2), NONE);
    let mut r = Rig::new(Kind::Drum);
    r.unit.loops = Loops::Fixed;
    r.unit.whole = true;
    r.feed(0, 3, false);
    assert_eq!(r.range(0, 3), NONE);
    assert_eq!(
        (r.lcol(0), r.lcol(3)),
        (COLOR_TRACK_PLAYING, COLOR_TRACK_PLAYING)
    );
}

#[test]
fn the_colours() {
    let mut r = Rig::looping(Kind::Drum);
    assert_eq!(
        (COLOR_PAGE_ON, COLOR_PAGE_LOOP, COLOR_PAGE_PLAY),
        (21, 23, 48)
    );
    assert_eq!(r.range(4, 6).len(), 1);
    assert_eq!(r.lmap(8), "....WWW.");
    r.s.set_loop(16, 40, r.now + 1000);
    assert_eq!(r.lmap(8), "..WWWWW.");
    r.now += 2000;
    r.s.set_clock(true, 0);
    assert_eq!(r.lmap(8), "..WWWWW.", "no playhead on the quadrant");
    r.s.set_clock(true, 8);
    assert_eq!(r.lmap(8), "..WWWWW.");
    r.s.set_loop(0, 0, r.now);
    assert_eq!(r.lmap(8), "WWWWWWWW");
}

#[test]
fn the_playhead_goes_round_the_loop_and_a_note_teaches_it() {
    let mut r = Rig::looping(Kind::Drum);
    r.s.set_loop(32, 16, r.now);
    r.refresh(4);
    r.s.set_clock(true, 0);
    assert_eq!(r.colour(0, 7), COLOR_PLAYHEAD);
    r.s.set_clock(true, 8);
    assert_eq!(r.colour(0, 6), COLOR_PLAYHEAD);
    r.s.set_clock(true, 16);
    assert_eq!(r.colour(0, 7), COLOR_PLAYHEAD);
    r.s.set_clock(true, 21);
    r.s.on_push(r.n.track, 40, r.now);
    assert_eq!(r.colour(0, 6), COLOR_PLAYHEAD);
    r.s.set_clock(true, 21 + 8);
    assert_eq!(r.colour(0, 7), COLOR_PLAYHEAD);
    r.s.on_push(r.n.track, 5, r.now);
    assert_eq!(
        r.colour(0, 7),
        COLOR_PLAYHEAD,
        "a step outside the loop teaches nothing"
    );
    for i in 0..16 {
        assert_ne!(r.lcol(i), COLOR_PAGE_PLAY);
    }
}

#[test]
fn the_view_is_the_loop_not_a_press() {
    let mut r = Rig::looping(Kind::Drum);
    r.refresh(4);
    r.s.set_loop(16, 48, r.now);
    r.refresh(4);
    assert_eq!(r.step_at(0, 7), Some(16));
    assert_eq!(r.lp(0, 100), NONE);
    assert_eq!(r.lp(0, 0), NONE);
    assert_eq!(
        r.step_at(0, 7),
        Some(16),
        "a block outside the loop: nothing"
    );
    r.now += 1000;
    assert_eq!(r.lp(7, 100), NONE);
    assert_eq!(r.lp(7, 0), NONE);
    r.refresh(4);
    assert_eq!(r.step_at(0, 7), Some(48));
    for (start, len, top) in [(0, 32, 0), (48, 16, 48), (0, 0, 0)] {
        r.s.set_loop(start, len, r.now);
        r.refresh(4);
        assert_eq!(r.step_at(0, 7), Some(top));
    }
    r.s.set_loop(4, 20, r.now);
    r.refresh(4);
    assert_eq!(r.step_at(0, 7), None, "before an unaligned loop: dark");
    assert_eq!(r.step_at(4, 7), Some(4));
    assert_eq!(r.step_at(3, 5), Some(19));
    assert_eq!(r.step_at(0, 4), None);
}

#[test]
fn a_unit_that_cannot_loop_keeps_plain_pads() {
    let mut r = Rig::looping(Kind::Drum);
    r.unit.loops = Loops::ViewOnly;
    assert_eq!(r.lp(6, 100), NONE);
    assert_eq!((r.s.first_page, r.s.loop_len, r.s.loop_down), (3, 0, 0));
    assert_eq!(r.lp(1, 100), NONE);
    assert_eq!(r.lp(3, 100), NONE);
    assert_eq!(r.s.loop_len, 0);
    r.lp(1, 0);
    r.lp(3, 0);
    r.now += 10;
    assert_eq!(r.lp(3, 100), NONE);
    assert_eq!(r.s.loop_len, 0);
}

#[test]
fn the_act_names_the_current_track_and_the_whole_pattern() {
    let mut r = Rig::looping(Kind::Drum);
    r.n.track = 9;
    let o = r.range(2, 3);
    assert_eq!(the_loop(&o), (16, 16, 0, 0));
    assert_eq!(o[0].track, 9);
}

#[test]
fn the_melodic_mode_has_the_same_selector() {
    let mut r = Rig::looping(Kind::Melodic);
    assert_eq!(the_loop(&r.range(0, 1)), (0, 16, 0, 0));
    assert_eq!(r.s.loop_len, 16);
}

#[test]
fn what_the_unit_reports_wins_after_a_moment() {
    let mut r = Rig::looping(Kind::Drum);
    r.now = 3000;
    assert_eq!(r.range(1, 4).len(), 1);
    assert_eq!(r.s.loop_steps(), (8, 32));
    r.s.set_loop(0, 0, 3000 + LOOP_HOLD_MS - 1);
    assert_eq!(
        r.s.loop_steps(),
        (8, 32),
        "a read of the old loop right after"
    );
    r.s.set_loop(32, 16, 3000 + LOOP_HOLD_MS);
    assert_eq!(r.s.loop_steps(), (32, 16));
    let mut pg = page_of(r.n.track, r.s.first_page, 4, false);
    pg.loop_start = 8;
    pg.loop_len = 8;
    r.s.on_page(r.n.track, &pg, 6000);
    assert_eq!(r.s.loop_steps(), (8, 8));
    pg.loop_start = 0;
    pg.loop_len = 0;
    pg.loop_mask = 0x06;
    r.s.on_page(r.n.track, &pg, 6100);
    assert_eq!(r.s.loop_len, 0, "a page mask alone reads as none");
}

#[test]
fn release_forgets_the_pads_held() {
    let mut r = Rig::looping(Kind::Drum);
    r.lp(1, 100);
    assert_eq!(r.s.loop_down, 2);
    r.s.release(&mut Vec::new());
    assert_eq!(r.s.loop_down, 0);
    assert!(r.s.tap.is_none());
}
