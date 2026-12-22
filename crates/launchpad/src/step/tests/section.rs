//! The section view: the top rows show the loop (or the whole pattern)
//! from its first block; a short press on a loop pad changes nothing.

use super::{NONE, Rig};

#[test]
fn the_quadrant_shows_only_the_active_section_in_white() {
    let mut r = Rig::extending(3, 64);
    assert_eq!(r.lmap(16), "WWWWWW..........");
    let o = r.range(1, 2);
    assert_eq!((o[0].note, o[0].vel), (8, 16));
    r.refresh(3);
    assert_eq!(r.lmap(16), ".WW.............");
    r.now += 1000;
    r.s.set_clock(true, 3);
    assert_eq!(
        r.lmap(16),
        ".WW.............",
        "no playhead on the quadrant"
    );
    r.s.set_clock(false, 0);
    r.now += 1000;
    assert_eq!(r.range(0, 5)[0].vel, 0);
    assert_eq!(r.lmap(16), "WWWWWW..........");
    r.now += 1000;
    assert_eq!(r.double_tap(6)[0].len, 56);
    assert_eq!(r.lmap(16), "......W.........");
    r.now += 1000;
    let o = r.range(5, 7);
    assert_eq!((o[0].len, o[0].note, o[0].vel), (64, 40, 24));
    assert_eq!(r.lmap(16), ".....WWW........");
}

#[test]
fn a_block_pad_pages_the_window_in_a_long_clip() {
    let mut r = Rig::extending(4, 64);
    r.refresh(4);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 4)), (Some(0), Some(31)));
    assert_eq!(r.lp(5, 100), NONE, "nothing is asked of the unit");
    r.lp(5, 0);
    r.refresh(4);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 4)), (Some(32), Some(63)));
    r.now += 1000;
    assert_eq!(r.lp(1, 100), NONE);
    r.lp(1, 0);
    r.refresh(4);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 4)), (Some(0), Some(31)));
    r.now += 1000;
    assert_eq!(r.range(4, 7).len(), 1);
    r.refresh(4);
    assert_eq!(r.step_at(0, 7), Some(32));
}

#[test]
fn the_top_left_pad_is_the_first_step_of_the_section() {
    let mut r = Rig::extending(3, 64);
    r.refresh(3);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 4)), (Some(0), Some(31)));
    assert_eq!(r.range(1, 2).len(), 1);
    r.refresh(3);
    assert_eq!(r.step_at(0, 7), Some(8));
    assert_eq!(r.step_at(7, 7), Some(15));
    assert_eq!(r.step_at(0, 6), Some(16));
    assert_eq!(r.step_at(7, 6), Some(23));
    assert_eq!(r.smap(), "########/########/......../........");
    assert_eq!(
        (r.step_at(0, 5), r.step_at(7, 4)),
        (None, None),
        "a dark pad does nothing"
    );
    r.now += 1000;
    assert_eq!(r.range(0, 5)[0].vel, 0);
    r.refresh(3);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 4)), (Some(0), Some(31)));
    assert_eq!(r.smap(), "########/########/########/########");
    r.now += 1000;
    let o = r.double_tap(4);
    assert_eq!((o[0].note, o[0].vel), (32, 8));
    r.refresh(3);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 7)), (Some(32), Some(39)));
    assert_eq!(r.smap(), "########/......../......../........");
}

#[test]
fn a_single_short_press_changes_nothing() {
    for looped in [false, true] {
        let mut r = Rig::extending(4, 64);
        r.refresh(4);
        if looped {
            assert_eq!(r.range(1, 2).len(), 1);
            r.refresh(4);
        }
        let (q, s) = (r.lmap(16), r.smap());
        for i in 0..16 {
            r.now += 2000;
            assert_eq!(r.lp(i, 100), NONE);
            r.now += 80;
            assert_eq!(r.lp(i, 0), NONE);
            r.refresh(4);
            if looped {
                assert_eq!((r.lmap(16), r.smap()), (q.clone(), s.clone()));
                assert_eq!(r.step_at(0, 7), Some(8));
            }
            let want = if looped { (8, 16) } else { (0, 0) };
            assert_eq!(r.s.loop_steps(), want);
        }
    }
}

#[test]
fn a_section_longer_than_the_window_shows_its_first_32_steps() {
    let mut r = Rig::extending(4, 64);
    r.refresh(4);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 4)), (Some(0), Some(31)));
    assert_eq!(r.smap(), "########/########/########/########");
    let o = r.range(1, 7);
    assert_eq!((o[0].note, o[0].vel), (8, 56));
    r.refresh(4);
    assert_eq!((r.step_at(0, 7), r.step_at(7, 4)), (Some(8), Some(39)));
    assert_eq!(r.smap(), "########/########/########/########");
    assert_eq!(r.s.wanted(), [0, 1, 2]);
}

#[test]
fn an_unaligned_window_reads_and_edits_three_pages() {
    let mut r = Rig::extending(4, 64);
    r.refresh(4);
    assert_eq!(r.s.wanted(), [0, 1]);
    assert_eq!(r.range(1, 4).len(), 1);
    r.sync();
    assert_eq!(r.s.wanted(), [0, 1, 2]);
    r.refresh(4);
    assert!(!r.s.urgent(r.n.track));
    assert_eq!(r.step_at(7, 4), Some(39));
    assert_eq!(r.step_at(0, 4), Some(32));
    assert_eq!(r.step_at(0, 6), Some(16));
    r.now += 1000;
    assert_eq!(r.range(1, 2).len(), 1);
    r.sync();
    assert_eq!(r.s.wanted(), [0, 1]);
}
