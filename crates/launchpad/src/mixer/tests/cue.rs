//! The cue pads: a tap pair, local or the Digitone's (several tracks, or
//! one at a time); the solo pads that cue.

use super::*;
use crate::live::types::{CUE_BRIGHT, CUE_DIM};

fn solo_cue(p: Option<SoloPad>) -> Option<Write> {
    match p {
        Some(SoloPad::Cue(w)) => Some(w),
        _ => None,
    }
}

fn cue_write(w: Option<Write>) -> (u16, u8) {
    match w {
        Some(Write::Cue { mask, mode }) => (mask, mode),
        other => panic!("not a cue write: {other:?}"),
    }
}

/// A tap pair on (x, y) at t and t + 100.
fn tap_pair(s: &mut Mixer, x: u8, y: u8, t: u32) -> Option<Write> {
    assert!(
        s.cue_press(x, y, t).is_none(),
        "the first tap is only remembered"
    );
    s.cue_press(x, y, t + 100)
}

fn answered() -> Mixer {
    let mut s = Mixer::new();
    s.on_mixer(&types::Mixer::default(), 0);
    s
}

#[test]
fn the_overviews_bottom_row_is_a_cue_pad_per_track_toggled_by_a_double_tap() {
    let mut s = Mixer::new();
    assert!(s.cue_press(0, CUE_ROW, 0).is_none());
    s.on_mixer(&types::Mixer::default(), 0);
    for x in 0..8 {
        assert_eq!(colour(&s, x, 0), COLOR_NOCUE);
    }
    assert!(s.cue_press(2, 0, 1000).is_none() && !s.cued(2));
    let w = s.cue_press(2, 0, 1000 + CUE_TAP_MS - 1);
    assert_eq!(cue_write(w), (0x0004, 1));
    assert!(s.cued(2));
    assert_eq!(
        (colour(&s, 2, 0), colour(&s, 1, 0)),
        (COLOR_CUE, COLOR_NOCUE)
    );
    assert!(
        s.cue_press(2, 0, 1500).is_none() && s.cued(2),
        "a third tap starts afresh"
    );
    assert_eq!(cue_write(s.cue_press(2, 0, 1600)), (0, 0));
    assert!(!s.cued(2));
    assert_eq!(colour(&s, 2, 0), COLOR_NOCUE);
    assert!(s.cue_press(3, 0, 2000).is_none() && s.cue_press(4, 0, 2100).is_none());
    assert!(s.cue_press(5, 0, 3000).is_none());
    assert!(s.cue_press(5, 0, 3000 + CUE_TAP_MS).is_none(), "too slow");
    assert!(s.cue_press(5, 1, 3500).is_none() && s.cue_press(5, 1, 3600).is_none());
    assert_eq!(s.cue_mask(), 0);
    assert!(s.press(0, 0, 0).is_none(), "press has no job there");
    s.bank_step(1);
    assert_eq!(cue_write(tap_pair(&mut s, 0, 0, 4000)).0, 0x0100);
    assert_eq!(colour(&s, 0, 0), COLOR_CUE);
    s.bank_step(-1);
    assert_eq!(colour(&s, 0, 0), COLOR_NOCUE);
    s.open(7);
    assert!(s.cue_press(0, 0, 5000).is_none() && s.cue_press(0, 0, 5100).is_none());
}

#[test]
fn the_cue_follows_the_digitone_one_track_at_a_time_when_it_refuses_several() {
    let mut s = answered();
    s.set_cue_single(true);
    s.set_cue_unit(CUE_DIM, 0x0004, 100, false);
    assert!(s.cue_unit && s.cued(2) && !s.cued(1));
    assert_eq!(
        (colour(&s, 2, 0), colour(&s, 1, 0)),
        (COLOR_CUE, COLOR_NOCUE)
    );
    assert_eq!(cue_write(tap_pair(&mut s, 5, 0, 1000)), (0x0020, 1));
    assert!(s.cued(5) && !s.cued(2));
    s.set_cue_unit(CUE_DIM, 0x0004, 1500, false);
    assert!(s.cued(5) && !s.cued(2), "an older status within the hold");
    s.set_cue_unit(CUE_DIM, 0x0004, 1100 + CUE_HOLD_MS, false);
    assert!(s.cued(2) && !s.cued(5));
    assert_eq!(s.cue_mode(), CUE_DIM);
    assert_eq!(cue_write(tap_pair(&mut s, 2, 0, 3000)), (0, 0));
    assert_eq!(s.cue_mask(), 0);
    s.set_cue_unit(CUE_BRIGHT, 0x0002, 3200, true);
    assert!(
        s.cued(1) && s.cue_mode() == CUE_BRIGHT,
        "CUE SET's answer at once"
    );
    assert_eq!(colour(&s, 1, 0), COLOR_CUE);
    s.cue_unit_off();
    assert!(!s.cue_unit);
    assert_eq!(
        cue_write(tap_pair(&mut s, 4, 0, 5000)).0,
        0x0012,
        "local again"
    );
}

#[test]
fn the_cue_rows_of_the_screen_cue_a_track_with_a_tap_pair() {
    let m = mixer();
    let mut s = on_view(&m, View::Cue);
    assert_eq!(
        [(3, 1), (3, 0), (3, 5), (3, 4)].map(|(x, y)| s.pad_track(x, y)),
        [3, 11, 3, 11]
    );
    assert_eq!(cue_write(tap_pair(&mut s, 3, 1, 1000)), (0x0008, 1));
    assert!(s.cued(3));
    assert_eq!(colour(&s, 3, 1), COLOR_CUE);
    assert_eq!(
        (colour(&s, 2, 1), colour(&s, 3, 0)),
        (COLOR_NOCUE, COLOR_NOCUE)
    );
    s.bank_step(1);
    assert_eq!(colour(&s, 3, 1), COLOR_CUE, "the bank does not matter");
    assert_eq!(cue_write(tap_pair(&mut s, 5, 0, 2000)).0, 0x2008);
    assert!(s.cued(13));
    assert_eq!(colour(&s, 5, 0), COLOR_CUE);
    for y in 2..8 {
        assert!(s.cue_press(3, y, 3000).is_none() && s.cue_press(3, y, 3100).is_none());
    }
    let mut s = on_view(&m, View::Mute);
    assert_eq!(cue_write(tap_pair(&mut s, 0, 0, 4000)).0, 0x0100);
}

#[test]
fn the_digitones_cue_takes_several_tracks_and_keeps_its_mode() {
    let mut s = answered();
    s.set_cue_unit(CUE_BRIGHT, 0x0004, 100, false);
    assert_eq!(
        cue_write(tap_pair(&mut s, 5, 0, 1000)),
        (0x0024, CUE_BRIGHT)
    );
    assert!(s.cued(5) && s.cued(2));
    assert_eq!(
        cue_write(tap_pair(&mut s, 2, 0, 2000)),
        (0x0020, CUE_BRIGHT)
    );
    assert_eq!(cue_write(tap_pair(&mut s, 5, 0, 3000)), (0, 0));
    assert_eq!(cue_write(tap_pair(&mut s, 1, 0, 4000)), (0x0002, CUE_DIM));
}

#[test]
fn the_solo_pads_cue_with_the_digitones_cue_and_never_solo() {
    let mut s = answered();
    assert_eq!(
        s.solo_cue_press(2, 1, 100),
        Some(SoloPad::NotReady),
        "no cue: nothing, never a solo"
    );
    assert!(s.press(2, 1, 100).is_none());
    assert_eq!(colour(&s, 2, 1), 0, "dark");
    assert_eq!(
        s.scene_colour(6),
        COLOR_SOLO_NOCUE,
        "scene 7: the cue's purple"
    );
    s.set_cue_unit(CUE_DIM, 0, 200, false);
    assert_eq!(colour(&s, 2, 1), COLOR_SOLO_NOCUE);
    assert!(s.press(3, 1, 300).is_none(), "it no longer solos");
    assert_eq!(
        cue_write(solo_cue(s.solo_cue_press(3, 1, 300))),
        (0x0008, CUE_DIM)
    );
    assert_eq!(
        (colour(&s, 3, 1), colour(&s, 3, 0)),
        (COLOR_SOLO_CUE, COLOR_CUE)
    );
    assert!(s.solo_cue_press(3, 2, 400).is_none() && s.solo_cue_press(3, 0, 400).is_none());
    assert_eq!(s.scene_colour(6), COLOR_SOLO_NOCUE);
    s.scene(6);
    assert_eq!(s.scene_colour(6), COLOR_SOLO_CUE);
    assert_eq!(colour(&s, 3, 3), COLOR_SOLO_CUE);
    assert_eq!(
        cue_write(solo_cue(s.solo_cue_press(0, 2, 500))),
        (0x0108, CUE_DIM)
    );
    assert!(s.press(0, 3, 600).is_none() && s.press(0, 5, 600).is_some());
    s.cue_unit_off(); // the cue stream lost: never solo again
    assert_eq!(colour(&s, 3, 3), 0);
    assert_eq!(s.solo_cue_press(3, 3, 700), Some(SoloPad::NotReady));
    assert!(s.press(3, 3, 700).is_none());
}

#[test]
fn a_solo_set_on_the_digitones_panel_shows_blue_read_only() {
    let mut s = answered();
    let m = crate::live::types::Mixer {
        solo: 0x2100,
        ..crate::live::types::Mixer::default()
    };
    s.on_mixer(&m, 1000);
    s.scene(6);
    assert_eq!(
        (colour(&s, 0, 2), colour(&s, 5, 2)),
        (COLOR_SOLO, COLOR_SOLO)
    );
    assert_eq!(colour(&s, 1, 2), 0);
    assert_eq!(s.solo_cue_press(0, 2, 1100), Some(SoloPad::NotReady));
    assert!(s.soloed(8), "a press never unsolos");
    s.set_cue_unit(CUE_DIM, 0x0100, 1200, false);
    assert_eq!(
        (colour(&s, 0, 2), colour(&s, 5, 2), colour(&s, 1, 2)),
        (COLOR_SOLO_CUE, COLOR_SOLO, COLOR_SOLO_NOCUE),
        "cued wins over blue"
    );
    assert_eq!(
        s.solo_cue_press(5, 2, 1300),
        Some(SoloPad::Cue(Write::Cue {
            mask: 0x2100,
            mode: CUE_DIM
        })),
        "a blue pad cues"
    );
    assert!(s.soloed(13));
}
