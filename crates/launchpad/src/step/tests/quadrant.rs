//! The left quadrant: the drum tracks and the melodic keyboard.

use super::{NONE, Rig};
use crate::act::ActKind;
use crate::note::{COLOR_HIGHLIGHT, COLOR_IN_SCALE, COLOR_ROOT, Layout};
use crate::step::{
    COLOR_HEAD, COLOR_MUTED, COLOR_MUTED_CURRENT, COLOR_TRACK_CURRENT, COLOR_TRACK_IDLE,
    COLOR_TRACK_PLAYING, HEAD_MS, Kind,
};

#[test]
fn the_keys_play_only_while_the_transport_is_stopped() {
    let mut r = Rig::new(Kind::Melodic);
    let o = r.press(1, 0, 90);
    assert_eq!(o.len(), 1);
    assert_eq!(
        (o[0].kind, o[0].track, o[0].note, o[0].vel),
        (ActKind::NoteOn, 0, 50, 90)
    );
    assert_eq!(r.colour(1, 0), COLOR_TRACK_PLAYING);
    let o = r.press(1, 0, 0);
    assert_eq!((o[0].kind, o[0].note), (ActKind::NoteOff, 50));
    r.transport_playing = true;
    assert_eq!(r.press(2, 0, 90), NONE);
    assert_eq!(r.s.note(), Some(52), "playing: only picks the note");
    assert_eq!(r.press(2, 0, 0), NONE);
    r.transport_playing = false;
    r.press(3, 0, 90);
    r.transport_playing = true;
    assert_eq!(
        r.press(3, 0, 0)[0].kind,
        ActKind::NoteOff,
        "its end still goes"
    );
}

#[test]
fn the_drum_quadrant_selects_the_track() {
    let mut r = Rig::new(Kind::Drum);
    let o = r.press(0, 3, 100);
    assert_eq!(o.len(), 1);
    assert_eq!((o[0].kind, o[0].track, r.n.track), (ActKind::TrackOn, 0, 0));
    assert_eq!(r.press(0, 3, 0)[0].kind, ActKind::TrackOff);
    let o = r.press(3, 0, 100);
    assert_eq!(o.len(), 2);
    assert_eq!((o[0].kind, o[0].track), (ActKind::Select, 15));
    assert_eq!((o[1].kind, o[1].track), (ActKind::TrackOn, 15));
    assert_eq!(r.n.track, 15);
    assert_eq!(r.press(3, 0, 0)[0].track, 15);
    assert_eq!(r.press(1, 2, 100).len(), 2);
    assert_eq!(r.n.track, 5);
    assert_eq!(r.s.pad_track(1, 2), Some(5));
    assert_eq!(r.s.pad_track(4, 2), None);
}

#[test]
fn the_drum_quadrant_only_selects_while_the_transport_runs() {
    let mut r = Rig::new(Kind::Drum);
    r.transport_playing = true;
    let o = r.press(2, 3, 100);
    assert_eq!(
        (o.len(), o[0].kind, o[0].track, r.n.track),
        (1, ActKind::Select, 2, 2)
    );
    assert_eq!(r.press(2, 3, 0), NONE);
    r.transport_playing = false;
    r.can_play = false;
    let o = r.press(3, 3, 100);
    assert_eq!((o.len(), o[0].kind, o[0].track), (1, ActKind::Select, 3));
    let m = Rig::new(Kind::Melodic);
    assert_eq!(
        m.s.pad_track(0, 0),
        None,
        "the keyboard stands for no track"
    );
}

#[test]
fn the_drum_quadrant_lights() {
    let mut r = Rig::new(Kind::Drum);
    assert_eq!(r.colour(0, 3), COLOR_TRACK_CURRENT);
    assert_eq!(r.colour(1, 3), COLOR_TRACK_IDLE);
    assert_eq!(r.colour(3, 0), COLOR_TRACK_IDLE);
    r.press(3, 0, 100);
    assert_eq!(r.colour(3, 0), COLOR_TRACK_PLAYING);
    r.press(3, 0, 0);
    assert_eq!(r.colour(3, 0), COLOR_TRACK_CURRENT);
    assert_eq!(r.colour(0, 3), COLOR_TRACK_IDLE);
    assert_eq!(
        (COLOR_TRACK_IDLE, COLOR_TRACK_CURRENT, COLOR_TRACK_PLAYING),
        (13, 21, 5)
    );
}

#[test]
fn a_muted_track_pad_is_red_third_and_the_current_one_red_half() {
    let mut r = Rig::new(Kind::Drum);
    r.mute = 1 << 0 | 1 << 5;
    assert_eq!(r.colour(0, 3), COLOR_MUTED_CURRENT);
    assert_eq!(r.colour(1, 2), COLOR_MUTED);
    assert_eq!(r.colour(2, 2), COLOR_TRACK_IDLE);
}

#[test]
fn the_melodic_keyboard_lights() {
    let mut r = Rig::new(Kind::Melodic);
    assert_eq!(r.colour(0, 0), COLOR_ROOT);
    assert_eq!(r.colour(1, 0), COLOR_IN_SCALE);
    r.can_play = false;
    r.press(1, 0, 100);
    assert_eq!(r.colour(1, 0), COLOR_HEAD, "the picked key: white");
    assert_eq!(r.colour(2, 0), COLOR_HIGHLIGHT);
}

#[test]
fn the_drum_quadrant_flashes_the_tracks_that_play() {
    let mut r = Rig::new(Kind::Drum);
    r.now = 5000;
    r.played(0, 2, 60, 5000);
    r.played(1, 15, 36, 4900);
    assert_eq!(r.colour(2, 3), COLOR_TRACK_PLAYING);
    assert_eq!(r.colour(3, 0), COLOR_TRACK_PLAYING);
    assert_eq!(r.colour(1, 3), COLOR_TRACK_IDLE);
    assert_eq!(r.colour(0, 3), COLOR_TRACK_CURRENT);
    r.now = 5000 + HEAD_MS - 1;
    assert_eq!(r.colour(2, 3), COLOR_TRACK_PLAYING);
    assert_eq!(r.colour(3, 0), COLOR_TRACK_IDLE, "the older one has faded");
    r.now = 5000 + HEAD_MS;
    assert_eq!(r.colour(2, 3), COLOR_TRACK_IDLE);
    r.played(2, 0, 48, r.now);
    assert_eq!(r.colour(0, 3), COLOR_TRACK_PLAYING);
    r.now += HEAD_MS;
    assert_eq!(r.colour(0, 3), COLOR_TRACK_CURRENT);
}

#[test]
fn the_melodic_keyboard_has_sixteen_different_notes() {
    let mut r = Rig::new(Kind::Melodic);
    for layout in [Layout::Diatonic, Layout::Chromatic, Layout::Chords] {
        for key in [0, 5, 10] {
            for absolute in [false, true] {
                r.n.set_layout(layout);
                r.n.key = key;
                r.n.absolute = absolute;
                let mut seen = [false; 128];
                for y in 0..4 {
                    for x in 0..4 {
                        let o = r.press(x, y, 100);
                        assert_eq!((o.len(), o[0].kind), (1, ActKind::NoteOn));
                        let n = usize::from(o[0].note);
                        assert!(
                            n < 128 && !seen[n],
                            "{layout:?} {key} {absolute}: {n} twice"
                        );
                        seen[n] = true;
                        r.press(x, y, 0);
                    }
                }
            }
        }
    }
}

#[test]
fn the_keyboard_rows_follow_the_scale_in_order() {
    let mut r = Rig::new(Kind::Melodic);
    let want = [
        48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74,
    ];
    for (i, &n) in (0u8..).zip(&want) {
        let o = r.press(i % 4, i / 4, 100);
        assert_eq!((o.len(), o[0].note), (1, n));
        r.press(i % 4, i / 4, 0);
    }
}

#[test]
fn the_melodic_keyboard_flashes_the_pitches_that_play() {
    let mut r = Rig::new(Kind::Melodic);
    r.now = 3000;
    r.played(0, 0, 50, 3000);
    r.played(1, 4, 52, 3000);
    assert_eq!(r.colour(1, 0), COLOR_TRACK_PLAYING);
    assert_eq!(r.colour(2, 0), COLOR_HIGHLIGHT, "another track's E");
    assert_eq!(r.colour(0, 0), COLOR_ROOT);
    r.now = 3000 + HEAD_MS;
    assert_eq!(r.colour(1, 0), COLOR_IN_SCALE);
    r.n.layout = Layout::Chromatic;
    r.now = 3200;
    r.played(2, 0, 53, 3200);
    assert_eq!(r.colour(1, 1), COLOR_TRACK_PLAYING);
    let lit = |r: &mut Rig| {
        (0..4)
            .flat_map(|y| (0..4).map(move |x| (x, y)))
            .filter(|&(x, y)| r.colour(x, y) == COLOR_TRACK_PLAYING)
            .count()
    };
    assert_eq!(lit(&mut r), 1);
    r.played(3, 0, 70, 3200);
    assert_eq!(lit(&mut r), 1, "a pitch off the 16 keys lights nothing");
}
