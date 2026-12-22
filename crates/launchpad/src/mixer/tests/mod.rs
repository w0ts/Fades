//! The mixer page: the overview, the banks, the scene buttons, mute and
//! solo (faders, slides and the cue in the files beside).

mod cue;
mod faders;
mod slides;

use super::*;
use crate::live::types::{MixTrack, TRACKS};
use crate::lpx::frame::Frame;

pub(super) const VOL_STEP: [u8; 8] = [0, 18, 39, 51, 70, 89, 108, 127];
pub(super) const SEND_STEP: [u8; 8] = [0, 13, 21, 30, 44, 70, 98, 127];
pub(super) const PAN_STEP: [u8; 8] = [0, 23, 43, 64, 64, 84, 104, 127];

/// Levels 0, 8 .. 120 (the volume view), the sound's VOL full (not shown),
/// pan centre, delay full, reverb 1, chorus 0; tracks 1 and 3 muted, 16
/// soloed.
pub(super) fn mixer() -> types::Mixer {
    let mut m = types::Mixer::default();
    for (i, t) in m.t.iter_mut().enumerate().take(TRACKS) {
        *t = MixTrack {
            vol: 127,
            pan: 64,
            del: 127,
            rev: 1,
            chr: 0,
            level: (i * 8) as u8,
        };
    }
    m.mute = 0x0005;
    m.solo = 0x8000;
    m
}

pub(super) fn colour_at(s: &Mixer, x: u8, y: u8, now_ms: u32) -> u8 {
    let mut f = Frame::default();
    s.frame(now_ms, &mut f);
    f.led[usize::from(y) * 8 + usize::from(x)].color
}

pub(super) fn colour(s: &Mixer, x: u8, y: u8) -> u8 {
    colour_at(s, x, y, 0)
}

/// A fader pad pressed and let go at once: the write.
pub(super) fn tap(s: &mut Mixer, x: u8, y: u8, t: u32) -> Option<Write> {
    assert!(s.press(x, y, t).is_none(), "a fader press writes nothing");
    s.release(x, y, t)
}

/// A fader's empty part is its dim colour: lit is neither dark nor dim.
fn is_dim(c: u8) -> bool {
    c == COLOR_VOL_DIM || c == COLOR_PAN_DIM || c == COLOR_SEND_DIM
}

pub(super) fn lit_in_column(s: &Mixer, x: u8) -> usize {
    (0..8)
        .filter(|&y| {
            let c = colour(s, x, y);
            c != 0 && !is_dim(c)
        })
        .count()
}

/// A mixer that has the Digitone's answer, on a view.
pub(super) fn on_view(m: &types::Mixer, view: View) -> Mixer {
    let mut s = Mixer::new();
    s.on_mixer(m, 0);
    if let Some(idx) = view.scene() {
        s.scene(idx);
    }
    s
}

pub(super) fn mask_write(w: Option<Write>) -> u16 {
    match w {
        Some(Write::Mask { mask }) => mask,
        other => panic!("not a mask write: {other:?}"),
    }
}

#[test]
fn it_starts_on_the_overview_and_shows_nothing_until_the_digitone_answers() {
    let s = Mixer::new();
    assert_eq!((s.view(), s.bank(), s.have()), (View::Overview, 0, false));
    for y in 0..8 {
        for x in 0..8 {
            assert_eq!(colour(&s, x, y), 0);
        }
    }
}

#[test]
fn the_overview_has_a_row_per_thing() {
    let mut s = on_view(&mixer(), View::Overview);
    for x in 0..8 {
        for y in 3..8 {
            let want = match y {
                7 => COLOR_VOL,
                6 => COLOR_PAN,
                _ => COLOR_SEND,
            };
            assert_eq!(colour(&s, x, y), want);
        }
        assert_eq!(colour(&s, x, 0), COLOR_NOCUE);
    }
    assert_eq!(colour(&s, 0, 2), COLOR_MUTED);
    assert_eq!(colour(&s, 1, 2), COLOR_UNMUTED);
    assert_eq!(colour(&s, 2, 2), COLOR_MUTED);
    assert_eq!(colour(&s, 7, 2), COLOR_UNMUTED);
    assert_eq!(colour(&s, 0, 1), 0, "solo pads: dark without the cue");
    assert_eq!(colour(&s, 7, 1), 0, "track 16 is in the other bank");
    s.bank_step(1);
    assert_eq!(
        colour(&s, 7, 1),
        COLOR_SOLO,
        "soloed on the panel: blue, read only"
    );
    assert_eq!(colour(&s, 6, 1), 0);
    assert_eq!(colour(&s, 0, 2), COLOR_UNMUTED);
}

#[test]
fn the_overviews_value_rows_open_their_sub_mode() {
    let m = mixer();
    for y in 3..8u8 {
        let mut s = on_view(&m, View::Overview);
        assert!(s.open(y));
        assert_eq!(s.view().scene(), Some(7 - y));
    }
    for y in 0..3 {
        let mut s = on_view(&m, View::Overview);
        assert!(!s.open(y));
        assert_eq!(s.view(), View::Overview);
    }
    let mut s = on_view(&m, View::Vol);
    assert!(!s.open(6), "only the overview opens views by a pad");
    assert_eq!(s.view(), View::Vol);
    s.overview();
    assert_eq!(s.view(), View::Overview);
}

#[test]
fn the_overviews_mute_row_toggles_a_track_and_its_solo_row_never_solos() {
    let mut s = on_view(&mixer(), View::Overview);
    assert_eq!(mask_write(s.press(1, 2, 0)), 0x0007);
    assert_eq!(colour(&s, 1, 2), COLOR_MUTED);
    assert_eq!(mask_write(s.press(0, 2, 0)), 0x0006);
    assert_eq!(colour(&s, 0, 2), COLOR_UNMUTED);
    assert!(s.press(3, 1, 0).is_none(), "the solo row: solo_cue_press's");
    assert_eq!(colour(&s, 3, 1), 0, "no cue on the Digitone: dark");
    for y in 3..8 {
        assert!(s.press(0, y, 0).is_none(), "the value rows open a view");
    }
    assert!(s.press(0, 0, 0).is_none(), "the cue row is cue_press's");
    s.bank_step(1);
    assert!(s.press(7, 1, 0).is_none());
    assert_eq!(
        colour(&s, 7, 1),
        COLOR_SOLO,
        "track 16 soloed on the Digitone's panel: blue, read only"
    );
}

#[test]
fn the_mute_solo_and_cue_screen_shows_16_tracks_in_six_rows() {
    let m = mixer();
    for view in [View::Mute, View::Solo, View::Cue] {
        let mut s = on_view(&m, view);
        for bank in 0..2 {
            s.bank = bank;
            for y in 6..8 {
                for x in 0..8 {
                    assert_eq!(colour(&s, x, y), 0, "the top two rows are dark");
                }
            }
            assert_eq!(colour(&s, 0, 5), COLOR_MUTED);
            assert_eq!(colour(&s, 1, 5), COLOR_UNMUTED);
            assert_eq!(colour(&s, 2, 5), COLOR_MUTED);
            assert_eq!(colour(&s, 3, 5), COLOR_UNMUTED);
            for x in 0..8 {
                assert_eq!(colour(&s, x, 4), COLOR_UNMUTED);
                assert_eq!(colour(&s, x, 3), 0, "solo pads: dark without the cue");
                assert_eq!(colour(&s, x, 1), COLOR_NOCUE);
                assert_eq!(colour(&s, x, 0), COLOR_NOCUE);
            }
            assert_eq!(colour(&s, 7, 2), COLOR_SOLO, "soloed on the panel");
            assert_eq!(colour(&s, 6, 2), 0);
            assert_eq!(colour(&s, 0, 2), 0);
        }
    }
}

#[test]
fn the_banks() {
    let mut s = on_view(&mixer(), View::Vol);
    assert_eq!(lit_in_column(&s, 7), 5, "track 8: volume 56");
    assert!(!s.bank_step(-1));
    assert_eq!(s.bank(), 0);
    assert!(s.bank_step(1));
    assert_eq!(s.bank(), 1);
    assert_eq!(lit_in_column(&s, 0), 5);
    assert_eq!(lit_in_column(&s, 7), 8);
    assert!(!s.bank_step(1));
    assert_eq!(s.bank(), 1);
    assert!(s.bank_step(-1));
    assert!(!s.bank_step(0));
}

#[test]
fn scene_buttons() {
    let mut s = Mixer::new();
    assert!(!s.scene(8) && !s.scene(200));
    assert_eq!(s.view(), View::Overview);
    assert_eq!(s.scene_colour(7), COLOR_NOCUE);
    assert_eq!(s.scene_colour(0), COLOR_VOL_DIM);
    assert_eq!(s.scene_colour(1), COLOR_PAN_DIM);
    for i in 2..5 {
        assert_eq!(s.scene_colour(i), COLOR_SEND_DIM);
    }
    assert_eq!(s.scene_colour(8), 0, "a button with no job");
    s.scene(0);
    assert_eq!(
        (s.scene_colour(0), s.scene_colour(1)),
        (COLOR_VOL, COLOR_PAN_DIM)
    );
    s.scene(1);
    assert_eq!(
        (s.scene_colour(1), s.scene_colour(0)),
        (COLOR_PAN, COLOR_VOL_DIM)
    );
    s.scene(4);
    assert_eq!(s.scene_colour(4), COLOR_SEND_ON);
    assert_eq!(s.scene_colour(3), COLOR_SEND_DIM);
    assert_eq!(s.scene_colour(0), COLOR_VOL_DIM);
    assert_eq!(
        (s.scene_colour(5), s.scene_colour(6)),
        (COLOR_MUTED, COLOR_SOLO_NOCUE),
        "scene 7: the cue's purple, never the solo's blue"
    );
    for idx in 5..8 {
        assert!(s.scene(idx));
        assert_eq!(s.scene_colour(5), COLOR_UNMUTED, "6, 7 and 8 all on");
        assert_eq!(s.scene_colour(6), COLOR_SOLO_CUE);
        assert_eq!(s.scene_colour(7), COLOR_CUE);
        assert_eq!(s.scene_colour(0), COLOR_VOL_DIM);
    }
    assert_eq!(s.view(), View::Cue);
    assert_eq!((COLOR_CUE, COLOR_NOCUE), (53, 55));
    assert_eq!(
        (COLOR_UNMUTED, COLOR_MUTED, COLOR_SOLO, COLOR_NOSOLO),
        (21, 23, 45, 47)
    );
    assert_eq!(
        (COLOR_VOL, COLOR_PAN, COLOR_SEND, COLOR_SEND_ON),
        (25, 17, 50, 48)
    );
    assert_eq!((COLOR_VOL_DIM, COLOR_PAN_DIM, COLOR_SEND_DIM), (27, 19, 51));
    assert_eq!((COLOR_BUTTON, COLOR_BUTTON_DIM), (29, 31));
}

#[test]
fn a_mute_pad_toggles_its_track_and_a_solo_pad_never_solos() {
    let mut s = on_view(&mixer(), View::Mute);
    assert_eq!(mask_write(s.press(1, 5, 0)), 0x0007);
    assert_eq!(colour(&s, 1, 5), COLOR_MUTED);
    assert_eq!(mask_write(s.press(0, 5, 0)), 0x0006);
    assert_eq!(colour(&s, 0, 5), COLOR_UNMUTED);
    assert_eq!(mask_write(s.press(1, 4, 0)), 0x0206, "track 10");
    assert_eq!(colour(&s, 1, 4), COLOR_MUTED);
    assert!(s.press(7, 2, 0).is_none(), "solo 9-16: never a solo");
    assert_eq!(colour(&s, 7, 2), COLOR_SOLO, "track 16 soloed on the panel");
    assert!(s.press(0, 3, 0).is_none(), "solo 1-8: never a solo");
    assert_eq!(colour(&s, 0, 3), 0, "no cue on the Digitone: dark");
    s.scene(6);
    s.bank_step(1);
    assert_eq!(mask_write(s.press(0, 5, 0)), 0x0207, "still track 1");
    for y in [6, 7, 1, 0] {
        assert!(s.press(0, y, 0).is_none());
    }
}

#[test]
fn a_unit_that_says_its_masks_and_a_toggle_by_track() {
    let mut s = Mixer::new();
    assert!(s.toggle(2, 100).is_none(), "masks unknown");
    assert!(!s.muted(2) && !s.soloed(2) && s.solo_mask() == 0);
    s.set_masks(0x5, 0x2);
    assert!(!s.have(), "the faders stay unknown");
    assert!(s.muted(0) && !s.muted(1) && s.muted(2) && s.soloed(1));
    assert_eq!(s.solo_mask(), 0x2, "read only");
    assert_eq!(mask_write(s.toggle(1, 100)), 0x7);
    assert!(s.muted(1));
    s.set_masks(0x7, 0x2);
    assert!(s.muted(1));
    s.set_masks(0x5, 0x2);
    assert!(!s.muted(1), "taken at once: no hold");
    assert!(s.toggle(16, 1000).is_none(), "past the 16 tracks");
    let m = types::Mixer {
        mute: 0x8,
        ..types::Mixer::default()
    };
    s.on_mixer(&m, 5000);
    assert!(s.have() && s.muted(3) && !s.muted(0));
}

#[test]
fn a_write_becomes_its_act() {
    let a = Write::Value {
        track: 3,
        param: MixParam::Pan,
        value: 90,
    }
    .act();
    assert_eq!((a.kind, a.track, a.op, a.vel), (ActKind::Mix, 3, 1, 90));
    let a = Write::Mask { mask: 0x8102 }.act();
    assert_eq!(
        (a.kind, a.op, a.note, a.step),
        (ActKind::Mute, 0, 0x02, 0x81),
        "mute (op 0): a solo (op 1) is never made"
    );
    let a = Write::Cue {
        mask: 0x0100,
        mode: 1,
    }
    .act();
    assert_eq!((a.kind, a.note, a.step, a.vel), (ActKind::Cue, 0, 1, 1));
}
