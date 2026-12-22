//! The fader views: their lights, their steps, a tap, the hold against
//! older readings.

use super::*;

fn value_write(w: Option<Write>) -> (u8, MixParam, u8) {
    match w {
        Some(Write::Value {
            track,
            param,
            value,
        }) => (track, param, value),
        other => panic!("not a value write: {other:?}"),
    }
}

#[test]
fn volume_faders_light_up_to_the_first_step_not_passed() {
    let mut m = mixer();
    m.t[8].level = 1;
    m.t[9].level = 18;
    m.t[10].level = 19;
    m.t[11].level = 127;
    m.t[12].level = 200; // past the range: the whole fader
    let mut s = on_view(&m, View::Vol);
    assert_eq!(lit_in_column(&s, 0), 0, "volume 0: nothing");
    assert_eq!(lit_in_column(&s, 1), 2, "8: up to the step 18");
    assert_eq!(colour(&s, 1, 1), COLOR_VOL);
    assert_eq!(colour(&s, 1, 2), COLOR_VOL_DIM);
    assert_eq!(lit_in_column(&s, 4), 3);
    assert_eq!(lit_in_column(&s, 7), 5);
    s.bank_step(1);
    assert_eq!(
        [0, 1, 2, 3, 4, 5, 7].map(|x| lit_in_column(&s, x)),
        [2, 2, 3, 8, 8, 7, 8]
    );
    assert_eq!(colour(&s, 3, 7), COLOR_VOL);
}

#[test]
fn the_sends_use_their_own_steps() {
    let mut m = mixer();
    let mut s = on_view(&m, View::Vol);
    assert!(s.scene(2) && s.view() == View::Del);
    assert_eq!(lit_in_column(&s, 0), 8);
    assert!(s.scene(3) && s.view() == View::Rev);
    assert_eq!(lit_in_column(&s, 0), 2);
    assert!(s.scene(4) && s.view() == View::Chr);
    assert_eq!(lit_in_column(&s, 0), 0);
    m.t[0].chr = 44;
    m.t[1].chr = 45;
    s.on_mixer(&m, 0);
    assert_eq!((lit_in_column(&s, 0), lit_in_column(&s, 1)), (5, 6));
}

#[test]
fn pan_is_a_bar_from_the_centre() {
    let mut m = mixer();
    for (t, pan) in [0, 127, 64, 30, 63, 100, 62, 65].into_iter().enumerate() {
        m.t[t].pan = pan;
    }
    let s = on_view(&m, View::Pan);
    let lit: Vec<usize> = (0..8).map(|x| lit_in_column(&s, x)).collect();
    assert_eq!(lit, [4, 4, 2, 2, 2, 2, 1, 1]);
    assert_eq!(colour(&s, 0, 0), COLOR_PAN);
    assert_eq!(colour(&s, 0, 3), COLOR_PAN);
    assert_eq!(colour(&s, 0, 4), COLOR_PAN_DIM);
    assert_eq!(colour(&s, 1, 7), COLOR_PAN);
    assert_eq!(colour(&s, 1, 4), COLOR_PAN);
    assert_eq!(colour(&s, 1, 3), COLOR_PAN_DIM);
    assert_eq!((colour(&s, 2, 3), colour(&s, 2, 4)), (COLOR_PAN, COLOR_PAN));
    assert_eq!(colour(&s, 3, 2), COLOR_PAN);
    assert_eq!(colour(&s, 3, 3), COLOR_PAN);
    assert_eq!(colour(&s, 3, 1), COLOR_PAN_DIM);
    assert_eq!((colour(&s, 4, 3), colour(&s, 4, 4)), (COLOR_PAN, COLOR_PAN));
    assert_eq!(colour(&s, 5, 4), COLOR_PAN);
    assert_eq!(colour(&s, 5, 5), COLOR_PAN);
    assert_eq!(colour(&s, 5, 6), COLOR_PAN_DIM);
    assert_eq!(
        (colour(&s, 6, 3), colour(&s, 6, 2)),
        (COLOR_PAN, COLOR_PAN_DIM)
    );
    assert_eq!(
        (colour(&s, 7, 4), colour(&s, 7, 5)),
        (COLOR_PAN, COLOR_PAN_DIM)
    );
}

#[test]
fn a_fader_tap_writes_its_step_and_the_fader_moves_at_once() {
    let mut s = Mixer::new();
    s.scene(0);
    assert!(tap(&mut s, 0, 3, 0).is_none(), "nothing known yet");
    s.on_mixer(&mixer(), 0);
    assert_eq!(
        value_write(tap(&mut s, 2, 3, 100)),
        (2, MixParam::Level, VOL_STEP[3])
    );
    assert_eq!(lit_in_column(&s, 2), 4);
    assert_eq!(
        (colour(&s, 2, 3), colour(&s, 2, 4)),
        (COLOR_VOL, COLOR_VOL_DIM)
    );
    assert_eq!(value_write(tap(&mut s, 2, 7, 110)).2, 127);
    assert_eq!(lit_in_column(&s, 2), 8);
    assert_eq!(value_write(tap(&mut s, 2, 1, 120)).2, VOL_STEP[1]);
    assert_eq!(lit_in_column(&s, 2), 2);
    assert_eq!(value_write(tap(&mut s, 2, 0, 130)).2, 0);
    assert_eq!(lit_in_column(&s, 2), 0, "the lowest pad: 0, nothing lit");
    assert_eq!(value_write(tap(&mut s, 2, 0, 140)).2, 0);
    s.bank_step(1);
    let (track, _, value) = value_write(tap(&mut s, 3, 5, 150));
    assert_eq!((track, value), (11, VOL_STEP[5]));
}

#[test]
fn every_fader_step_lights_exactly_the_pads_that_were_pressed() {
    let m = mixer();
    for view in [View::Vol, View::Del, View::Rev, View::Chr] {
        let mut s = on_view(&m, view);
        let steps = if view == View::Vol {
            VOL_STEP
        } else {
            SEND_STEP
        };
        for y in 1..8u8 {
            let (_, param, value) = value_write(tap(&mut s, 0, y, 0));
            assert_eq!(lit_in_column(&s, 0), usize::from(y) + 1);
            assert_eq!(value, steps[usize::from(y)]);
            assert_eq!(Some(param), view.param());
        }
    }
}

#[test]
fn a_pan_press_writes_the_step_and_lights_the_bar() {
    let mut s = on_view(&mixer(), View::Pan);
    let lit = [4, 3, 2, 2, 2, 2, 3, 4];
    for y in 0..8u8 {
        let (_, param, value) = value_write(tap(&mut s, 1, y, 0));
        assert_eq!((param, value), (MixParam::Pan, PAN_STEP[usize::from(y)]));
        assert_eq!(lit_in_column(&s, 1), lit[usize::from(y)]);
        let shown = if y == 4 { 3 } else { y };
        assert_eq!(colour(&s, 1, shown), COLOR_PAN);
    }
}

#[test]
fn the_digitones_older_reading_does_not_put_a_fader_back() {
    let (mut m, old) = (mixer(), mixer());
    let mut s = on_view(&m, View::Vol);
    tap(&mut s, 0, 7, 1000);
    s.on_mixer(&old, 1000 + HOLD_MS - 1);
    assert_eq!(lit_in_column(&s, 0), 8, "a reading from before: not taken");
    m.t[0].level = 127;
    s.on_mixer(&m, 1000 + HOLD_MS);
    assert_eq!(lit_in_column(&s, 0), 8);
    m.t[0].level = 40;
    s.on_mixer(&m, 5000);
    assert_eq!(lit_in_column(&s, 0), 4, "the Digitone's own change");
    s.on_mixer(&m, 5001);
    s.scene(2);
    let w = value_write(tap(&mut s, 4, 1, 6000));
    s.on_mixer(&old, 6100);
    assert_eq!((w.1, w.2), (MixParam::Del, SEND_STEP[1]));
    assert_eq!(lit_in_column(&s, 4), 2, "a send fader: the same hold");
}

#[test]
fn a_held_fader_pad_steps_through_ten_colours() {
    let shade = [5, 9, 13, 21, 29, 37, 45, 53, 48, 3];
    let mut s = on_view(&mixer(), View::Vol);
    assert!(s.press(0, 7, 1000).is_none(), "held: nothing written yet");
    for (i, &c) in shade.iter().enumerate() {
        let t = 1000 + i as u32 * 200;
        assert_eq!(colour_at(&s, 0, 7, t), c);
        assert_eq!(colour_at(&s, 0, 7, t + 199), c);
    }
    assert_eq!(colour_at(&s, 0, 7, 9000), 3, "white from 1.8 s on");
    assert_eq!(colour_at(&s, 0, 6, 1500), COLOR_VOL_DIM);
    assert_eq!(colour_at(&s, 1, 7, 1500), COLOR_VOL_DIM);
    assert_eq!(colour_at(&s, 1, 0, 1500), COLOR_VOL);
    assert_eq!(s.values().t[0].level, 0, "the fader has not moved");
}

#[test]
fn a_held_pad_does_nothing_when_the_screen_changes() {
    let mut s = on_view(&mixer(), View::Vol);
    s.press(0, 7, 0);
    s.scene(1);
    assert!(s.release(0, 7, 500).is_none(), "another view");
    s.scene(0);
    s.press(0, 7, 0);
    s.bank_step(1);
    assert!(s.release(0, 7, 500).is_none(), "another bank");
    s.press(0, 7, 0);
    s.overview();
    assert!(s.release(0, 7, 500).is_none(), "the overview");
    s.scene(0);
    s.press(0, 7, 0);
    s.press(0, 5, 100);
    assert!(s.release(0, 7, 150).is_none(), "replaced by the second pad");
    assert_eq!(value_write(s.release(0, 5, 150)).2, VOL_STEP[5]);
    assert!(s.release(0, 5, 160).is_none(), "released once");
}
