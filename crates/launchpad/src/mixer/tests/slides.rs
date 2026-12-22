//! Slow faders: the speed the hold picks, slides running together, a
//! slide stopped by the Digitone's own change.

use super::*;

/// The (track, value) of each write.
fn values(ws: &[Write]) -> Vec<(u8, u8)> {
    ws.iter()
        .map(|w| match *w {
            Write::Value { track, value, .. } => (track, value),
            other => panic!("not a value write: {other:?}"),
        })
        .collect()
}

fn released(s: &mut Mixer, x: u8, y: u8, now_ms: u32) -> (u8, u8) {
    let w = s.release(x, y, now_ms).expect("a held pad");
    values(&[w])[0]
}

fn due(s: &mut Mixer, now_ms: u32) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    s.slides(now_ms, &mut out);
    values(&out)
}

#[test]
fn the_time_held_picks_the_speed() {
    let mut s = on_view(&mixer(), View::Vol);
    s.press(0, 7, 1000);
    let w = s.release(0, 7, 2000);
    assert_eq!(
        w,
        Some(Write::Value {
            track: 0,
            param: MixParam::Level,
            value: 1
        }),
        "1 s: a 5 s sweep, its first 50 ms at once"
    );
    assert_eq!(due(&mut s, 2050), [(0, 2)]);
    assert_eq!(due(&mut s, 2100), [], "100 ms between steps");
    assert_eq!(due(&mut s, 2150), [(0, 5)]);
    s.scene(1);
    assert_eq!(due(&mut s, 4450), [(0, 63)], "another view: it goes on");
    s.scene(0);
    assert_eq!(lit_in_column(&s, 0), 5);
    assert_eq!(due(&mut s, 6950), [(0, 127)]);
    assert_eq!(due(&mut s, 7050), []);
    assert_eq!(lit_in_column(&s, 0), 8);
}

#[test]
fn a_tap_lands_at_once_and_a_two_second_hold_takes_forty() {
    let mut s = on_view(&mixer(), View::Vol);
    s.press(0, 7, 0);
    assert_eq!(
        released(&mut s, 0, 7, 221),
        (0, 127),
        "under 0.222 s: a tap"
    );
    assert_eq!(lit_in_column(&s, 0), 8);
    assert_eq!(due(&mut s, 300), []);
    s.press(1, 7, 1000);
    assert_eq!(released(&mut s, 1, 7, 3000), (1, 8), "2 s: a 40 s sweep");
    assert_eq!(due(&mut s, 2950 + 20000), [(1, 8 + 63)]);
    assert_eq!(due(&mut s, 2950 + 37400), [(1, 126)]);
    assert_eq!(due(&mut s, 2950 + 37500), [(1, 127)]);
    assert_eq!(due(&mut s, 2950 + 40000), []);
    s.press(2, 0, 5000);
    assert_eq!(
        released(&mut s, 2, 0, 5400),
        (2, 16 - 8),
        "0.75 s down from 16"
    );
    assert_eq!(due(&mut s, 5450), [(2, 0)]);
}

#[test]
fn a_slide_stops_when_the_digitone_moves_the_fader_elsewhere() {
    let mut m = mixer();
    let mut s = on_view(&m, View::Vol);
    s.press(0, 7, 0);
    s.release(0, 7, 1000); // 0 -> 127 in 5 s
    assert_eq!(due(&mut s, 2450), [(0, 38)]);
    m.t[0].level = 20; // an older reading: on the path
    s.on_mixer(&m, 2500);
    assert_eq!(
        s.values().t[0].level,
        38,
        "the fader stays where the slide is"
    );
    assert_eq!(s.values().t[1].level, m.t[1].level, "the others follow");
    assert_eq!(due(&mut s, 2550), [(0, 40)]);
    m.t[0].level = 90; // off the path: the Digitone's own change
    s.on_mixer(&m, 2600);
    assert_eq!(s.values().t[0].level, 90);
    assert_eq!(due(&mut s, 2700), [], "the slide is over");
}

#[test]
fn slides_run_together_and_a_new_one_replaces_the_old() {
    let mut s = on_view(&mixer(), View::Vol);
    s.press(0, 7, 0);
    s.press(1, 0, 0);
    assert_eq!(released(&mut s, 0, 7, 1000), (0, 1));
    assert_eq!(released(&mut s, 1, 0, 1000), (1, 7));
    assert_eq!(due(&mut s, 1100), [(0, 3), (1, 5)]);
    s.press(0, 0, 1100);
    assert_eq!(released(&mut s, 0, 0, 2100), (0, 2), "from where it is");
    assert_eq!(due(&mut s, 2200), [(0, 0), (1, 0)]);
    assert_eq!(due(&mut s, 2300), []);
    s.press(0, 7, 3000);
    s.press(1, 7, 3000);
    s.release(0, 7, 4000);
    s.release(1, 7, 4000);
    assert_eq!(due(&mut s, 4100).len(), 2);
    s.stop_slides();
    assert_eq!(due(&mut s, 4300), []);
}

#[test]
fn a_seventeenth_slide_replaces_the_oldest() {
    let mut s = on_view(&mixer(), View::Vol);
    // volume up, delay down, then pan up: 17 slides of 5 s
    for (i, (view, y)) in [(0u8, 7u8), (2, 0), (1, 7)].into_iter().enumerate() {
        s.scene(view);
        for x in 0..8 {
            if i * 8 + usize::from(x) > SLIDES {
                break;
            }
            s.press(x, y, 0);
            s.release(x, y, 1000);
        }
    }
    assert_eq!(s.slide.iter().filter(|sl| sl.is_some()).count(), SLIDES);
    let first = s.slide.iter().flatten().map(|sl| sl.serial).min();
    assert_eq!(first, Some(2), "the very first slide is gone");
}
