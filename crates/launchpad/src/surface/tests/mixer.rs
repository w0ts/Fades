//! The mixer page through the surface.

use super::*;
use crate::live::types::{CUE_BRIGHT, CUE_DIM, Live7, MixParam, Mixer as MixerAnswer};
use crate::lpx::frame::PAD0;
use crate::mixer::{
    COLOR_BUTTON, COLOR_BUTTON_DIM, COLOR_MUTED, COLOR_NOCUE, COLOR_NOSOLO, COLOR_PAN,
    COLOR_PAN_DIM, COLOR_SEND, COLOR_SEND_DIM, COLOR_UNMUTED, COLOR_VOL, COLOR_VOL_DIM, View,
};

const NAMES: [&str; 8] = [
    "VOLUME",
    "PAN",
    "DELAY SEND",
    "REVERB SEND",
    "CHORUS SEND",
    "MUTE SOLO CUE",
    "MUTE SOLO CUE",
    "MUTE SOLO CUE",
];

fn answer() -> MixerAnswer {
    let mut m = MixerAnswer {
        mute: 0x0001,
        ..MixerAnswer::default()
    };
    for (i, t) in m.t.iter_mut().enumerate() {
        t.level = byte(i * 8);
        t.vol = 127;
        t.pan = 64;
        t.del = 127;
    }
    m
}

/// The mixer open with the Digitone's values, at 1 s.
fn mixer_open() -> Surface {
    let mut s = fresh();
    s.tick(1000);
    acts(&mut s, top(TOP_CAPTURE, 127));
    s.on_mixer(&answer());
    s
}

fn pad_at(f: &Frame, x: usize, y: usize) -> u8 {
    f.led[PAD0 + y * 8 + x].color
}

/// A cue pad tapped, let go and tapped again: the second tap's acts.
fn double_tap(s: &mut Surface, x: u8, y: u8) -> Vec<Act> {
    empty(&acts(s, pad(x, y, 100)));
    empty(&acts(s, pad(x, y, 0)));
    acts(s, pad(x, y, 100))
}

#[test]
fn capture_enters_the_mixer_and_the_buttons_follow() {
    let mut s = fresh();
    assert_eq!(top_colour(&s, TOP_CAPTURE), COLOR_BUTTON_DIM);
    acts(&mut s, top(TOP_CAPTURE, 127));
    assert_eq!(s.mode, Mode::Mixer);
    assert_eq!(msg(&mut s), "MIXER");
    assert_eq!(top_colour(&s, TOP_CAPTURE), COLOR_BUTTON);
    assert_eq!(top_colour(&s, TOP_NOTE), COLOR_MODE_DIM);
    let scenes: Vec<u8> = (0..8).map(|i| side_colour(&s, i)).collect();
    assert_eq!(&scenes[..3], [COLOR_VOL_DIM, COLOR_PAN_DIM, COLOR_SEND_DIM]);
    assert_eq!(&scenes[5..], [COLOR_MUTED, COLOR_NOSOLO, COLOR_NOCUE]);
    acts(&mut s, top(TOP_NOTE, 127));
    s.tick(100);
    acts(&mut s, top(TOP_NOTE, 0));
    assert_eq!(s.mode, Mode::Note);
    acts(&mut s, top(TOP_CAPTURE, 127));
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(s.mode, Mode::Step);
    assert_eq!(top_colour(&s, TOP_CAPTURE), COLOR_BUTTON_DIM);
}

#[test]
fn scene_buttons_pick_the_view_and_say_it() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CAPTURE, 127));
    msg(&mut s);
    for (i, name) in (0u8..).zip(NAMES) {
        empty(&acts(&mut s, side(i, 127)));
        assert_eq!(s.mix.view(), View::from_scene(i).unwrap());
        assert_eq!(msg(&mut s), name);
        empty(&acts(&mut s, side(i, 0)));
        assert_eq!(msg(&mut s), "");
    }
    empty(&acts(&mut s, side(SIDE_START_STOP, 127)));
    assert_eq!(s.mix.view(), View::Chr);
}

#[test]
fn the_mixer_opens_on_the_overview() {
    let mut s = mixer_open();
    assert_eq!(s.mix.view(), View::Overview);
    let f = frame(&s);
    for x in 0..8 {
        for y in 3..8 {
            let want = match y {
                7 => COLOR_VOL,
                6 => COLOR_PAN,
                _ => COLOR_SEND,
            };
            assert_eq!(pad_at(&f, x, y), want);
        }
        let mute = if x == 0 { COLOR_MUTED } else { COLOR_UNMUTED };
        assert_eq!(pad_at(&f, x, 2), mute);
        assert_eq!(pad_at(&f, x, 1), COLOR_NOSOLO);
        assert_eq!(pad_at(&f, x, 0), COLOR_NOCUE);
    }
    for (i, name) in (0u8..5).zip(NAMES) {
        acts(&mut s, top(TOP_CAPTURE, 127));
        assert_eq!(s.mix.view(), View::Overview);
        msg(&mut s);
        empty(&acts(&mut s, pad(2, 7 - i, 100)));
        assert_eq!(s.mix.view(), View::from_scene(i).unwrap());
        assert_eq!(msg(&mut s), name);
        empty(&acts(&mut s, pad(2, 7 - i, 0)));
    }
    empty(&acts(&mut s, pad(2, 7, 100)));
    assert_eq!(s.mix.view(), View::Chr);
    assert_eq!(act(&mut s, pad(2, 7, 0)).unwrap().kind, ActKind::Mix);
    acts(&mut s, top(TOP_CAPTURE, 127));
    assert_eq!((s.mix.view(), s.mode), (View::Overview, Mode::Mixer));
    acts(&mut s, side(1, 127));
    assert_eq!(s.mix.view(), View::Pan);
}

#[test]
fn the_cue_pads_follow_the_digitones_cue() {
    let mut s = fresh();
    s.tick(1000);
    acts(&mut s, top(TOP_CAPTURE, 127));
    let mut l7 = Live7 {
        p14_valid: 1,
        cue_mode: CUE_DIM,
        cue_mask: 0x0020,
        ..Live7::default()
    };
    s.on_live7(&l7);
    assert!(s.mix.cued(5) && !s.mix.cued(3));
    s.tick(2000);
    let out = double_tap(&mut s, 3, 0);
    let a = out[0];
    assert_eq!((a.kind, a.note, a.step, a.vel), (ActKind::Cue, 0x28, 0, 1));
    assert!(s.mix.cued(3) && s.mix.cued(5), "several tracks cued");
    assert_eq!(msg(&mut s), "CUE TRACK 4");
    s.on_live7(&l7);
    assert!(
        s.mix.cued(3) && s.mix.cued(5),
        "an older status within the hold"
    );
    l7.cue_mask = 0x0008;
    l7.cue_ack = 1;
    s.on_live7(&l7);
    assert!(s.mix.cued(3));
    s.tick(4000);
    let a = double_tap(&mut s, 3, 0)[0];
    assert_eq!((a.kind, a.note, a.step, a.vel), (ActKind::Cue, 0, 0, 0));
    assert!(!s.mix.cued(3));
    l7.cue_ack = 0;
    l7.cue_mask = 0x0100;
    l7.cue_mode = CUE_BRIGHT;
    s.tick(6000);
    s.on_live7(&l7);
    assert!(s.mix.cued(8) && !s.mix.cued(3));
}

#[test]
fn the_overviews_mute_and_solo_rows_toggle_tracks_and_row_8_cues() {
    let mut s = mixer_open();
    let a = act(&mut s, pad(2, 2, 100)).unwrap();
    assert_eq!((a.kind, a.op, a.note), (ActKind::Mute, 0, 0x05));
    assert_eq!(s.mix.view(), View::Overview);
    let a = act(&mut s, pad(0, 2, 100)).unwrap();
    assert_eq!((a.kind, a.op, a.note), (ActKind::Mute, 0, 0x04));
    let a = act(&mut s, pad(1, 1, 100)).unwrap();
    assert_eq!((a.kind, a.op, a.note), (ActKind::Mute, 1, 0x02));
    let a = double_tap(&mut s, 3, 0)[0];
    assert_eq!((a.kind, a.note, a.step), (ActKind::Cue, 0x08, 0));
    assert_eq!(msg(&mut s), "CUE TRACK 4");
    empty(&acts(&mut s, pad(1, 0, 100)));
    assert_eq!(s.mix.view(), View::Overview);
    s.set_mixer_writes(false);
    msg(&mut s);
    empty(&acts(&mut s, pad(4, 7, 100)));
    assert_eq!(s.mix.view(), View::Vol);
    assert_eq!(msg(&mut s), "VOLUME");
}

#[test]
fn up_and_down_are_the_mixers_banks() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CAPTURE, 127));
    msg(&mut s);
    assert_eq!(top_colour(&s, TOP_UP), COLOR_ARROW_OFF);
    assert_eq!(top_colour(&s, TOP_DOWN), COLOR_ARROW_ON);
    empty(&acts(&mut s, top(TOP_DOWN, 127)));
    assert_eq!((s.mix.bank(), msg(&mut s)), (1, "TRACKS 9-16".to_owned()));
    assert_eq!(top_colour(&s, TOP_UP), COLOR_ARROW_ON);
    assert_eq!(top_colour(&s, TOP_DOWN), COLOR_ARROW_OFF);
    empty(&acts(&mut s, top(TOP_DOWN, 127)));
    assert_eq!((s.mix.bank(), msg(&mut s)), (1, String::new()));
    empty(&acts(&mut s, top(TOP_UP, 127)));
    assert_eq!((s.mix.bank(), msg(&mut s)), (0, "TRACKS 1-8".to_owned()));
    assert_eq!(s.notes.octave, 3);
}

#[test]
fn a_held_fader_pad_slides_slowly() {
    let mut s = mixer_open();
    acts(&mut s, side(0, 127));
    empty(&acts(&mut s, pad(0, 7, 100)));
    s.tick(1400);
    assert_eq!(colour(&s, 0, 7), 13);
    s.tick(2000);
    let a = act(&mut s, pad(0, 7, 0)).unwrap();
    assert_eq!(
        (a.kind, a.track, a.op, a.vel),
        (ActKind::Mix, 0, MixParam::Level as u8, 1)
    );
    let pump = |s: &mut Surface, at: u32| {
        s.tick(at);
        let mut out = Vec::new();
        s.pump_acts(&mut out);
        out
    };
    let out = pump(&mut s, 2050);
    assert_eq!(out.len(), 1);
    assert_eq!(
        (out[0].kind, out[0].track, out[0].vel),
        (ActKind::Mix, 0, 2)
    );
    empty(&pump(&mut s, 2100));
    acts(&mut s, top(TOP_NOTE, 127));
    let out = pump(&mut s, 4450);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].vel, 63);
    s.set_live(State::NoLive, true, true);
    empty(&pump(&mut s, 4550));
    s.set_live(State::Live, true, true);
    empty(&pump(&mut s, 4650));
}

#[test]
fn the_faders_follow_the_digitone_and_a_tap_writes() {
    let mut s = mixer_open();
    assert_eq!(s.mix.view(), View::Overview);
    assert!(s.mixer_wanted());
    acts(&mut s, side(0, 127));
    let f = frame(&s);
    assert_eq!((pad_at(&f, 3, 0), pad_at(&f, 3, 2)), (COLOR_VOL, COLOR_VOL));
    assert_eq!(pad_at(&f, 3, 3), COLOR_VOL_DIM);
    empty(&acts(&mut s, pad(3, 5, 100)));
    let a = act(&mut s, pad(3, 5, 0)).unwrap();
    assert_eq!(
        (a.kind, a.track, a.op, a.vel),
        (ActKind::Mix, 3, MixParam::Level as u8, 89)
    );
    let f = frame(&s);
    assert_eq!(
        (pad_at(&f, 3, 5), pad_at(&f, 3, 6)),
        (COLOR_VOL, COLOR_VOL_DIM)
    );
    acts(&mut s, side(1, 127));
    acts(&mut s, pad(0, 7, 100));
    let a = act(&mut s, pad(0, 7, 0)).unwrap();
    assert_eq!(
        (a.kind, a.op, a.vel, a.track),
        (ActKind::Mix, MixParam::Pan as u8, 127, 0)
    );
    acts(&mut s, side(5, 127));
    let a = act(&mut s, pad(2, 5, 100)).unwrap();
    assert_eq!((a.kind, a.op, a.note, a.step), (ActKind::Mute, 0, 0x05, 0));
    acts(&mut s, side(6, 127));
    let a = act(&mut s, pad(7, 2, 100)).unwrap();
    assert_eq!(
        (a.kind, a.op, a.note, a.step),
        (ActKind::Mute, 1, 0x00, 0x80)
    );
    empty(&acts(&mut s, pad(0, 6, 100)));
    acts(&mut s, side(7, 127));
    assert_eq!(s.mix.view(), View::Cue);
    let a = double_tap(&mut s, 4, 0)[0];
    assert_eq!(
        (a.kind, a.note, a.step, a.vel),
        (ActKind::Cue, 0x00, 0x10, 1)
    );
}

#[test]
fn a_mixer_without_writes_or_without_live_control_says_so() {
    let mut s = mixer_open();
    acts(&mut s, side(0, 127));
    msg(&mut s);
    s.set_mixer_writes(false);
    empty(&acts(&mut s, pad(3, 5, 100)));
    assert_eq!(msg(&mut s), "MIXER READ ONLY");
    empty(&acts(&mut s, pad(3, 6, 100)));
    assert_eq!(msg(&mut s), "");
    s.tick(1000 + 2000);
    empty(&acts(&mut s, pad(3, 6, 100)));
    assert_eq!(msg(&mut s), "MIXER READ ONLY");
    s.set_mixer_writes(true);
    s.set_live(State::RemoteOff, true, true);
    s.tick(9000);
    empty(&acts(&mut s, pad(3, 5, 100)));
    assert_eq!(msg(&mut s), "REMOTE CONTROL OFF");
    assert!(!s.mixer_wanted());
}

#[test]
fn the_mixer_is_not_wanted_in_the_other_modes() {
    assert!(!fresh().mixer_wanted());
}

#[test]
fn a_note_held_when_the_mixer_opens_still_ends() {
    let mut s = fresh();
    acts(&mut s, top(TOP_CUSTOM, 127));
    assert_eq!(act(&mut s, pad(1, 0, 100)).unwrap().kind, ActKind::NoteOn);
    acts(&mut s, top(TOP_CAPTURE, 127));
    assert_eq!(act(&mut s, pad(1, 0, 0)).unwrap().kind, ActKind::NoteOff);
}
