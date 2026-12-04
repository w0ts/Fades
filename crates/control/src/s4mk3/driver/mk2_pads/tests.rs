use std::time::Duration;

use super::super::{function_leds, leds, translate};
use super::*;
use crate::kontrol::s4mk2::pad_mode::{LOOP_BEATS, PULSE_LOW, PULSE_PERIOD};
use crate::loop_recorder::LoopRecorderPart;
use crate::s4_options::S4Options;
use crate::{Input, MappingSet, StemPart};

fn press(name: &str, down: bool) -> InputEvent {
    InputEvent {
        input: Input::Hid(name.into()),
        value: 1.0,
        raw: 0,
        pressed: Some(down),
    }
}

fn mk2() -> &'static crate::s4mk3::Layout {
    &crate::kontrol::s4mk2::LAYOUT
}

fn stock(options: S4Options) -> (S4State, MappingSet) {
    let set = MappingSet {
        mappings: (mk2().default_mappings)(),
        ..MappingSet::default()
    };
    let mut st = S4State::for_layout(mk2());
    st.shown.s4 = options;
    (st, set)
}

/// What a press and release of `name` send.
fn tap(st: &mut S4State, set: &MappingSet, name: &str) -> Vec<(Action, Trigger)> {
    let mut out = translate(st, set, &press(name, true));
    out.extend(translate(st, set, &press(name, false)));
    out
}

/// The actions a press of `name` sends (its release is sent too, and
/// dropped).
fn hit(st: &mut S4State, set: &MappingSet, name: &str) -> Vec<Action> {
    let out = translate(st, set, &press(name, true));
    translate(st, set, &press(name, false));
    out.into_iter().map(|(a, _)| a).collect()
}

fn double_tap(st: &mut S4State, set: &MappingSet, side: &str) {
    let shift = format!("{side}.Shift");
    tap(st, set, &shift);
    tap(st, set, &shift);
}

/// Every light as the driver sends it at `now`.
fn all_leds(st: &S4State, set: &MappingSet, f: &Feedback, now: Instant) -> (Decoder, Leds) {
    let d = Decoder::new(mk2());
    let mut out = leds(&d, st, f);
    if let Some(deck_leds) = mk2().deck_leds {
        deck_leds(f, &d, st.layer, &mut out);
    }
    function_leds::show(&d, st, set, f, &mut out);
    super::leds(&d, st, f, &mut out, now);
    (d, out)
}

/// The bytes of a colour pad's light.
fn pad(st: &S4State, set: &MappingSet, f: &Feedback, name: &str, now: Instant) -> Vec<u8> {
    let (d, out) = all_leds(st, set, f, now);
    let base = d.button(name).and_then(|b| b.rgb).expect(name);
    out.0[base..base + 3].to_vec()
}

/// The bytes of a colour pad lit in `colour` at `level`.
fn lit(name: &str, colour: u8, level: f32) -> Vec<u8> {
    let d = Decoder::new(mk2());
    let mut out = Leds::for_layout(mk2());
    out.set_level(&d, name, colour, level);
    let base = d.button(name).and_then(|b| b.rgb).expect(name);
    out.0[base..base + 3].to_vec()
}

/// A one-colour button's byte.
fn single(st: &S4State, set: &MappingSet, f: &Feedback, name: &str) -> u8 {
    let (d, out) = all_leds(st, set, f, Instant::now());
    out.0[d.led(name).expect(name)]
}

/// Deck `deck` has stems, as the app shows it.
fn with_stems(st: &mut S4State, deck: usize) {
    let mut f = st.shown;
    f.decks[deck].stems = Some(Default::default());
    st.shown = f;
    st.stems = f.decks.map(|d| d.stems);
}

/// A loaded deck with hot cues set in `slots`, as the app shows it.
fn with_cues(st: &mut S4State, deck: usize, slots: &[usize]) -> Feedback {
    let mut f = st.shown;
    f.decks[deck].loaded = true;
    for &slot in slots {
        f.decks[deck].hotcues[slot] = crate::feedback::HotcueKind::Cue;
        f.decks[deck].hotcue_colours[slot] = [0xAA, 0x49, 0x46];
    }
    st.shown = f;
    f
}

/// A side's SHIFT pressed or let go at `t`, as the driver sees it.
fn shift_at(st: &mut S4State, side: usize, down: bool, t: Instant) {
    st.shift[side] = down;
    shift(st, side, down, t);
}

/// A tap of SHIFT at `t`, then a second press held: the selector open.
fn open_selector(st: &mut S4State, side: usize, t: Instant) {
    let ms = |n| t + Duration::from_millis(n);
    shift_at(st, side, true, t);
    shift_at(st, side, false, ms(100));
    shift_at(st, side, true, ms(200));
    hold(st, ms(400));
    assert!(!st.double_shift[side].is_open(), "not yet past a tap");
    hold(st, ms(600));
    assert!(st.double_shift[side].is_open());
}

/// The bytes of a colour pad lit in `colour`, full or dim.
fn plain(name: &str, colour: u8, on: bool) -> Vec<u8> {
    let d = Decoder::new(mk2());
    let mut out = Leds::for_layout(mk2());
    out.set(&d, name, colour, on);
    let base = d.button(name).and_then(|b| b.rgb).expect(name);
    out.0[base..base + 3].to_vec()
}

fn pads_of(mode: PadMode, upper: bool) -> DeckPads {
    DeckPads { mode, upper }
}

#[test]
fn a_double_tap_flips_the_pads_to_hot_cues_five_to_eight_and_back() {
    let (mut st, set) = stock(S4Options::default());
    with_stems(&mut st, 0);
    double_tap(&mut st, &set, "Left");
    assert_eq!(st.mk2_mode(0), pads_of(PadMode::HotcuesStems, true));
    assert_eq!(st.mk2_mode(1), DeckPads::default(), "the other deck stays");
    assert_eq!(
        tap(&mut st, &set, "Left.Pads.2"),
        [
            (Action::Hotcue { deck: 0, slot: 5 }, Trigger::Press),
            (Action::Hotcue { deck: 0, slot: 5 }, Trigger::Release)
        ],
        "pad 2 plays (or sets) hot cue 6"
    );
    st.shift[0] = true;
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.2"),
        [Action::DeleteHotcue { deck: 0, slot: 5 }],
        "SHIFT + pad deletes the cue it shows"
    );
    st.shift[0] = false;
    double_tap(&mut st, &set, "Left");
    assert_eq!(st.mk2_mode(0), DeckPads::default());
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.2"),
        [Action::Hotcue { deck: 0, slot: 1 }]
    );
}

#[test]
fn shift_held_with_a_pad_is_no_tap_and_opens_nothing() {
    let (mut st, set) = stock(S4Options::default());
    tap(&mut st, &set, "Left.Shift");
    translate(&mut st, &set, &press("Left.Shift", true));
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.1"),
        [Action::DeleteHotcue { deck: 0, slot: 0 }]
    );
    hold(&mut st, Instant::now() + Duration::from_secs(1));
    assert!(!st.double_shift[0].is_open(), "SHIFT + pad: no selector");
    translate(&mut st, &set, &press("Left.Shift", false));
    assert_eq!(st.mk2_mode(0), DeckPads::default());
}

#[test]
fn a_held_shift_alone_opens_nothing() {
    let (mut st, _) = stock(S4Options::default());
    let t = Instant::now();
    shift_at(&mut st, 0, true, t);
    hold(&mut st, t + Duration::from_secs(2));
    assert!(!st.double_shift[0].is_open());
    shift_at(&mut st, 0, false, t + Duration::from_secs(3));
    assert_eq!(st.mk2_mode(0), DeckPads::default());
}

#[test]
fn the_remix_buttons_keep_the_stems_or_take_the_other_four_cues() {
    let (mut st, set) = stock(S4Options::default());
    with_stems(&mut st, 0);
    double_tap(&mut st, &set, "Left");
    // Deck B flipped while its last track had stems.
    st.pad_mode[1] = pads_of(PadMode::HotcuesStems, true);
    assert_eq!(
        tap(&mut st, &set, "Left.Remix.1"),
        [(
            Action::Stem {
                deck: 0,
                stem: 0,
                part: StemPart::Mute
            },
            Trigger::Press
        )],
        "a deck with stems: a tap still mutes the stem"
    );
    assert_eq!(
        hit(&mut st, &set, "Right.Remix.1"),
        [Action::Hotcue { deck: 1, slot: 0 }],
        "a deck without stems: the remix buttons take hot cues 1–4"
    );
    st.shift[1] = true;
    assert_eq!(
        hit(&mut st, &set, "Right.Remix.4"),
        [Action::DeleteHotcue { deck: 1, slot: 3 }]
    );
    st.shift[1] = false;
    let f = with_cues(&mut st, 1, &[0]);
    assert_eq!(
        single(&st, &set, &f, "Right.Remix.1"),
        0x7F,
        "hot cue 1 set"
    );
    assert_ne!(
        single(&st, &set, &f, "Right.Remix.2"),
        0x7F,
        "hot cue 2 empty"
    );
}

#[test]
fn set_pads_of_hot_cues_five_to_eight_pulse_slowly_and_empty_ones_stay_dim() {
    let (mut st, set) = stock(S4Options::default());
    with_stems(&mut st, 0);
    double_tap(&mut st, &set, "Left");
    let f = with_cues(&mut st, 0, &[4]);
    let cue = colour::pad([0xAA, 0x49, 0x46]);
    assert_eq!(cue, colour::RED);
    let from = st.pulse_from;
    let at = |ms| from + Duration::from_millis(ms);
    let half = u64::try_from(PULSE_PERIOD.as_millis() / 2).expect("short");
    let name = "Left.Pads.1";
    assert_eq!(pad(&st, &set, &f, name, at(0)), lit(name, cue, 1.0), "full");
    assert_eq!(
        pad(&st, &set, &f, name, at(half)),
        lit(name, cue, PULSE_LOW),
        "dimmest half a period on"
    );
    assert_eq!(
        pad(&st, &set, &f, "Left.Pads.2", at(half)),
        plain("Left.Pads.2", colour::OFF, false),
        "an empty pad keeps its empty look"
    );
    assert!(animating(&st));
    double_tap(&mut st, &set, "Left");
    assert!(!animating(&st), "hot cues 1–4 do not pulse");
}

#[test]
fn tap_and_hold_opens_the_selector_a_pad_picks_and_letting_go_closes_it() {
    let (mut st, set) = stock(S4Options::default());
    let t = Instant::now();
    open_selector(&mut st, 0, t);
    let f = st.shown;
    let modes = [colour::BLUE, colour::PURPLE, colour::YELLOW, colour::GREEN];
    for (n, &c) in modes.iter().enumerate() {
        let name = format!("Left.Pads.{}", n + 1);
        assert_eq!(
            pad(&st, &set, &f, &name, t),
            plain(&name, c, n == 0),
            "{name}"
        );
    }
    assert_eq!(single(&st, &set, &f, "Left.Remix.1"), 0, "pads 5–8 dark");
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.3"),
        [],
        "a pad picks, nothing more"
    );
    assert_eq!(st.mk2_mode(0), pads_of(PadMode::BeatJump, false));
    assert_eq!(
        pad(&st, &set, &f, "Left.Pads.3", t),
        plain("Left.Pads.3", colour::YELLOW, true),
        "the picked mode bright"
    );
    shift_at(&mut st, 0, false, t + Duration::from_secs(2));
    assert!(!st.double_shift[0].is_open());
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.2"),
        [Action::BeatJump {
            deck: 0,
            beats: -2.0
        }],
        "back 2 beats"
    );
    assert_eq!(
        hit(&mut st, &set, "Left.Remix.4"),
        [Action::BeatJump {
            deck: 0,
            beats: 8.0
        }],
        "forward 8 beats"
    );
    st.shift[0] = true;
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.1"),
        [Action::DeleteHotcue { deck: 0, slot: 0 }],
        "SHIFT + pad still deletes the hot cue"
    );
    st.shift[0] = false;
    assert_eq!(shown(&st, 0), Some(ControllerPads::BeatJump));
}

#[test]
fn letting_go_without_a_pick_keeps_the_mode() {
    let (mut st, _) = stock(S4Options::default());
    let t = Instant::now();
    st.pad_mode[1] = pads_of(PadMode::Hotcues, true);
    open_selector(&mut st, 1, t);
    shift_at(&mut st, 1, false, t + Duration::from_secs(1));
    assert_eq!(st.mk2_mode(1), pads_of(PadMode::Hotcues, true));
    assert!(!st.double_shift[1].waiting(), "closing starts no new pair");
}

#[test]
fn loops_from_the_selector_and_a_double_tap_back_to_hot_cues() {
    let (mut st, set) = stock(S4Options::default());
    let t = Instant::now();
    open_selector(&mut st, 1, t);
    hit(&mut st, &set, "Right.Pads.4");
    shift_at(&mut st, 1, false, t + Duration::from_secs(1));
    assert_eq!(
        hit(&mut st, &set, "Right.Remix.1"),
        [Action::FastLoopSize {
            deck: 1,
            beats: LOOP_BEATS[4]
        }]
    );
    let mut f = st.shown;
    f.decks[1].loaded = true;
    f.decks[1].loop_active = true;
    f.decks[1].loop_size = crate::feedback::loop_size_index(4.0);
    st.shown = f;
    let name = "Right.Pads.3";
    assert_eq!(
        pad(&st, &set, &f, name, t),
        plain(name, colour::GREEN, true)
    );
    assert_eq!(single(&st, &set, &f, "Right.Remix.2"), REMIX_DIM);
    assert_eq!(shown(&st, 1), Some(ControllerPads::Loops));
    double_tap(&mut st, &set, "Right");
    assert_eq!(st.mk2_mode(1), DeckPads::default(), "back to hot cues 1–4");
    assert_eq!(
        shown(&st, 1),
        Some(ControllerPads::Hotcues {
            upper: false,
            stems: false
        })
    );
    assert_eq!(shown(&st, 2), None, "deck C is not on a side");
}

#[test]
fn hot_cues_one_to_eight_take_the_remix_buttons_from_the_stems() {
    let (mut st, set) = stock(S4Options::default());
    with_stems(&mut st, 0);
    assert_eq!(
        shown(&st, 0),
        Some(ControllerPads::Hotcues {
            upper: false,
            stems: true
        }),
        "hot cues and stems: the stems on pads 5–8"
    );
    st.pad_mode[0] = pads_of(PadMode::Hotcues, false);
    assert_eq!(
        shown(&st, 0),
        Some(ControllerPads::Hotcues {
            upper: false,
            stems: false
        })
    );
    assert_eq!(
        hit(&mut st, &set, "Left.Remix.1"),
        [Action::Hotcue { deck: 0, slot: 4 }],
        "hot cue 5, not the stem"
    );
    let f = with_cues(&mut st, 0, &[4]);
    assert_eq!(single(&st, &set, &f, "Left.Remix.1"), 0x7F);
    let from = st.pulse_from;
    double_tap(&mut st, &set, "Left");
    assert_eq!(
        st.mk2_mode(0),
        pads_of(PadMode::Hotcues, false),
        "hot cues 1–8: a double tap does nothing"
    );
    assert_eq!(st.pulse_from, from, "no pulse");
    assert_eq!(
        hit(&mut st, &set, "Left.Remix.1"),
        [Action::Hotcue { deck: 0, slot: 4 }]
    );
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.1"),
        [Action::Hotcue { deck: 0, slot: 0 }]
    );
    st.pad_mode[0] = DeckPads::default();
    st.stems[0] = None;
    double_tap(&mut st, &set, "Left");
    assert_eq!(
        st.mk2_mode(0),
        DeckPads::default(),
        "hot cues and stems without stems: eight cues, no flip"
    );
}

#[test]
fn with_the_option_off_a_double_shift_does_nothing() {
    let (mut st, set) = stock(S4Options {
        shift_flip: false,
        ..S4Options::default()
    });
    double_tap(&mut st, &set, "Left");
    assert_eq!(st.mk2_mode(0), DeckPads::default());
    let t = Instant::now();
    shift_at(&mut st, 0, true, t);
    shift_at(&mut st, 0, false, t + Duration::from_millis(100));
    shift_at(&mut st, 0, true, t + Duration::from_millis(200));
    hold(&mut st, t + Duration::from_secs(1));
    assert!(!st.double_shift[0].is_open());
    st.shift[0] = false;
    assert_eq!(
        hit(&mut st, &set, "Left.Pads.3"),
        [Action::Hotcue { deck: 0, slot: 2 }]
    );
}

#[test]
fn a_held_recorder_button_and_a_channel_cue_pick_that_channel_s_fx() {
    let (mut st, set) = stock(S4Options::default());
    translate(&mut st, &set, &press("Mixer.LoopRec.Delete", true));
    assert_eq!(
        hit(&mut st, &set, "Mixer.A.Cue"),
        [Action::ChannelFxSelect {
            channel: 0,
            slot: 1
        }]
    );
    let mut f = st.shown;
    f.channels[0].mixer_fx = 1;
    f.channels[2].mixer_fx = 3;
    st.shown = f;
    let on = |st: &S4State, name| single(st, &set, &f, name) == REMIX_ON;
    assert!(on(&st, "Mixer.A.Cue"), "A plays what UNDO picks");
    assert!(!on(&st, "Mixer.C.Cue"));
    translate(&mut st, &set, &press("Mixer.LoopRec.Delete", false));
    assert_eq!(
        hit(&mut st, &set, "Mixer.A.Cue"),
        [Action::MonitorCue { channel: 0 }]
    );
}

#[test]
fn with_the_fx_picker_off_the_recorder_buttons_run_the_recorder() {
    let (mut st, set) = stock(S4Options {
        fx_picker: false,
        ..S4Options::default()
    });
    let undo = translate(&mut st, &set, &press("Mixer.LoopRec.Delete", true));
    assert!(
        undo.iter().any(|(a, _)| matches!(
            a,
            Action::LoopRecorder {
                part: LoopRecorderPart::Undo
            }
        )),
        "{undo:?}"
    );
    assert_eq!(
        hit(&mut st, &set, "Mixer.A.Cue"),
        [Action::MonitorCue { channel: 0 }],
        "no picker"
    );
    translate(&mut st, &set, &press("Mixer.LoopRec.Delete", false));
}

#[test]
fn jog_touch_switched_off_leaves_the_wheel_to_bend_on_every_s4() {
    let layouts: [&'static crate::s4mk3::Layout; 3] = [
        &crate::s4mk3::S4,
        &crate::kontrol::s4mk2::LAYOUT,
        &crate::kontrol::s4mk1::LAYOUT,
    ];
    for layout in layouts {
        let set = MappingSet {
            mappings: (layout.default_mappings)(),
            ..MappingSet::default()
        };
        let mut st = S4State::for_layout(layout);
        st.scratch_on_touch = [true; 2];
        let touch = |st: &mut S4State, down| {
            translate(st, &set, &press("Left.Jog.Touch", down))
                .into_iter()
                .map(|(a, _)| a)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            touch(&mut st, true),
            [Action::JogTouch { deck: 0 }],
            "{}: touch on",
            layout.name
        );
        touch(&mut st, false);
        st.shown.s4.jog_touch = false;
        assert_eq!(touch(&mut st, true), [], "{}: touch off", layout.name);
        assert!(!st.touched[0]);
        assert_eq!(
            touch(&mut st, false),
            [Action::JogTouch { deck: 0 }],
            "{}: a release still goes out",
            layout.name
        );
    }
}

#[test]
fn shift_and_move_move_the_loop_by_a_beat_on_the_mk1_and_mk2() {
    let layouts: [&'static crate::s4mk3::Layout; 2] = [
        &crate::kontrol::s4mk2::LAYOUT,
        &crate::kontrol::s4mk1::LAYOUT,
    ];
    for layout in layouts {
        let set = MappingSet {
            mappings: (layout.default_mappings)(),
            ..MappingSet::default()
        };
        let mut st = S4State::for_layout(layout);
        let turn = InputEvent {
            input: Input::Hid("Right.Move.Turn".into()),
            value: -1.0,
            raw: 0,
            pressed: None,
        };
        assert_eq!(
            translate(&mut st, &set, &turn),
            [(Action::LoopMove { deck: 1 }, Trigger::Delta(-1.0))],
            "{}: MOVE alone",
            layout.name
        );
        translate(&mut st, &set, &press("Right.Shift", true));
        assert_eq!(
            translate(&mut st, &set, &turn),
            [(Action::LoopMoveBeat { deck: 1 }, Trigger::Delta(-1.0))],
            "{}: SHIFT + MOVE",
            layout.name
        );
    }
}

#[test]
fn the_main_out_meter_is_always_bright_and_master_shows_its_state() {
    let (st, set) = stock(S4Options::default());
    let mut f = st.shown;
    for on in [true, false] {
        f.clock_master = on;
        let (_, out) = all_leds(&st, &set, &f, Instant::now());
        assert_eq!(out.0[s4mk2::MAIN_OUT_BRIGHTNESS], s4mk2::FULL);
        let master = single(&st, &set, &f, "Mixer.Master Button");
        assert_eq!(master, if on { 0x7F } else { 0x09 });
    }
}

#[test]
fn load_is_dark_while_its_deck_plays_and_lit_when_empty_or_stopped() {
    let (mut st, set) = stock(S4Options::default());
    let mut f = st.shown;
    assert_eq!(single(&st, &set, &f, "Left.Load"), 0x7F, "empty deck");
    f.decks[0].loaded = true;
    assert_eq!(single(&st, &set, &f, "Left.Load"), 0x7F, "loaded, stopped");
    f.decks[0].playing = true;
    assert_eq!(single(&st, &set, &f, "Left.Load"), 0x09, "playing");
    st.shift[0] = true;
    assert_eq!(
        single(&st, &set, &f, "Left.Load"),
        0x09,
        "playing, SHIFT held"
    );
    st.shift[0] = false;
    st.layer[0] = 2;
    f.decks[2].loaded = true;
    assert_eq!(single(&st, &set, &f, "Left.Load"), 0x7F, "follows deck C");
    f.decks[3].loaded = true;
    f.decks[3].playing = true;
    st.layer[1] = 3;
    assert_eq!(single(&st, &set, &f, "Right.Load"), 0x09, "deck D playing");
}

#[test]
fn the_deck_c_and_d_buttons_light_while_their_side_plays_c_or_d() {
    let (mut st, set) = stock(S4Options::default());
    let f = st.shown;
    for name in ["Left.Deck Select", "Right.Deck Select"] {
        assert_eq!(single(&st, &set, &f, name), 0x09, "{name} on A / B");
    }
    tap(&mut st, &set, "Left.Deck Select");
    assert_eq!(st.layer, [2, 1]);
    assert_eq!(single(&st, &set, &f, "Left.Deck Select"), 0x7F, "on C");
    assert_eq!(single(&st, &set, &f, "Right.Deck Select"), 0x09, "on B");
    tap(&mut st, &set, "Right.Deck Select");
    assert_eq!(single(&st, &set, &f, "Right.Deck Select"), 0x7F, "on D");
    tap(&mut st, &set, "Left.Deck Select");
    assert_eq!(single(&st, &set, &f, "Left.Deck Select"), 0x09, "back on A");
}

#[test]
fn only_the_buttons_that_need_a_track_are_dark_on_an_empty_deck() {
    let need = [
        "Cue",
        "Play",
        "Loop.In",
        "Loop.Out",
        "Remix.1",
        "Remix.2",
        "Remix.3",
        "Remix.4",
        "Transport Mode.Flux",
        "Tempo Reset",
    ];
    for control in need {
        assert!(dark_without_track(control, false), "{control}, empty");
        assert!(!dark_without_track(control, true), "{control}, loaded");
    }
    for control in ["Shift", "Sync", "Load", "Deck Select", "Pads.1", "Remix.5"] {
        assert!(!dark_without_track(control, false), "{control}, empty");
    }
}

/// The deck buttons that need a track, on `side`.
fn need_a_track(side: &str) -> Vec<String> {
    [
        "Cue",
        "Play",
        "Loop.In",
        "Loop.Out",
        "Transport Mode.Flux",
        "Tempo Reset",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain((1..=4).map(|n| format!("Remix.{n}")))
    .map(|c| format!("{side}.{c}"))
    .collect()
}

#[test]
fn cue_play_loop_and_stem_buttons_are_dark_while_their_deck_is_empty() {
    let (mut st, set) = stock(S4Options::default());
    let mut f = st.shown;
    for side in ["Left", "Right"] {
        for name in need_a_track(side) {
            assert_eq!(single(&st, &set, &f, &name), 0x00, "{name}, empty");
        }
    }
    st.shift[0] = true;
    assert_eq!(single(&st, &set, &f, "Left.Cue"), 0x00, "SHIFT held");
    assert_eq!(single(&st, &set, &f, "Left.Remix.1"), 0x00, "SHIFT held");
    st.shift[0] = false;
    f.decks[0].loaded = true;
    assert_eq!(single(&st, &set, &f, "Left.Cue"), 0x7F, "loaded, stopped");
    for name in need_a_track("Left").into_iter().skip(1) {
        assert_eq!(single(&st, &set, &f, &name), 0x09, "{name}, loaded");
    }
    f.decks[0].playing = true;
    f.decks[0].loop_active = true;
    assert_eq!(single(&st, &set, &f, "Left.Play"), 0x7F, "playing");
    assert_eq!(single(&st, &set, &f, "Left.Loop.In"), 0x7F, "in a loop");
    st.layer[0] = 2;
    assert_eq!(single(&st, &set, &f, "Left.Play"), 0x00, "deck C empty");
    f.decks[2].loaded = true;
    assert_eq!(single(&st, &set, &f, "Left.Cue"), 0x7F, "deck C loaded");
}

#[test]
fn shift_and_sync_light_the_same_with_or_without_a_track() {
    let (mut st, set) = stock(S4Options::default());
    let empty = st.shown;
    let mut loaded = empty;
    loaded.decks[0].loaded = true;
    for held in [false, true] {
        st.shift[0] = held;
        for name in ["Left.Shift", "Left.Sync"] {
            assert_eq!(
                single(&st, &set, &empty, name),
                single(&st, &set, &loaded, name),
                "{name}, SHIFT held: {held}"
            );
        }
    }
    assert_eq!(
        single(&st, &set, &empty, "Left.Sync"),
        0x09,
        "dim, as before"
    );
}

#[test]
fn the_pads_are_dark_in_beat_jump_and_loops_only_on_an_empty_deck() {
    for mode in [PadMode::BeatJump, PadMode::Loops] {
        assert!(pads_dark_without_track(mode, false, false), "{mode:?}");
        assert!(
            !pads_dark_without_track(mode, false, true),
            "{mode:?} loaded"
        );
        assert!(
            !pads_dark_without_track(mode, true, false),
            "{mode:?} picking"
        );
    }
    for mode in [PadMode::HotcuesStems, PadMode::Hotcues] {
        assert!(!pads_dark_without_track(mode, false, false), "{mode:?}");
    }
    let (mut st, set) = stock(S4Options::default());
    let mut f = st.shown;
    let t = Instant::now();
    for mode in [PadMode::BeatJump, PadMode::Loops] {
        st.pad_mode[0] = pads_of(mode, false);
        f.decks[0].loaded = false;
        for n in 1..=4 {
            let name = format!("Left.Pads.{n}");
            assert_eq!(pad(&st, &set, &f, &name, t), [0, 0, 0], "{mode:?} {name}");
        }
        f.decks[0].loaded = true;
        let name = "Left.Pads.1";
        assert_ne!(pad(&st, &set, &f, name, t), [0, 0, 0], "{mode:?} loaded");
    }
    f.decks[0].loaded = false;
    open_selector(&mut st, 0, t);
    assert_ne!(pad(&st, &set, &f, "Left.Pads.1", t), [0, 0, 0], "selector");
}

#[test]
fn a_channel_cue_is_dark_while_its_deck_is_empty_but_still_picks_fx() {
    assert!(channel_cue_dark(false, false));
    assert!(!channel_cue_dark(true, false));
    assert!(!channel_cue_dark(false, true));
    let (mut st, set) = stock(S4Options::default());
    let mut f = st.shown;
    for name in ["Mixer.A.Cue", "Mixer.B.Cue", "Mixer.C.Cue", "Mixer.D.Cue"] {
        assert_eq!(single(&st, &set, &f, name), 0x00, "{name}, empty");
    }
    f.decks[0].loaded = true;
    assert_eq!(single(&st, &set, &f, "Mixer.A.Cue"), 0x09, "loaded");
    f.channels[0].cue = true;
    assert_eq!(single(&st, &set, &f, "Mixer.A.Cue"), 0x7F, "loaded, on");
    f.channels[2].cue = true;
    assert_eq!(single(&st, &set, &f, "Mixer.C.Cue"), 0x00, "on, empty");
    translate(&mut st, &set, &press("Mixer.LoopRec.Delete", true));
    f.channels[2].mixer_fx = 1;
    st.shown = f;
    assert_eq!(single(&st, &set, &f, "Mixer.C.Cue"), 0x7F, "FX picker");
    assert_eq!(single(&st, &set, &f, "Mixer.D.Cue"), 0x09, "FX picker");
}
