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
    hold(st);
    assert!(st.double_shift[side].is_open());
}

/// The bytes of a colour pad lit in `colour`, bright or dim.
fn plain(name: &str, colour: u8, on: bool) -> Vec<u8> {
    let d = Decoder::new(mk2());
    let mut out = Leds::for_layout(mk2());
    out.set_level(&d, name, colour, Level::of(true, on).share());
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
    hold(&mut st);
    assert!(!st.double_shift[0].is_open(), "SHIFT + pad: no selector");
    translate(&mut st, &set, &press("Left.Shift", false));
    assert_eq!(st.mk2_mode(0), DeckPads::default());
}

#[test]
fn a_held_shift_alone_opens_nothing() {
    let (mut st, _) = stock(S4Options::default());
    let t = Instant::now();
    shift_at(&mut st, 0, true, t);
    hold(&mut st);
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
        plain("Left.Pads.2", colour::WHITE, false),
        "an empty pad is dim white: pressing sets a cue"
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
    assert_eq!(
        single(&st, &set, &f, "Left.Remix.1"),
        led_language::DIM,
        "pad 5: Freeze"
    );
    assert_eq!(
        single(&st, &set, &f, "Left.Remix.2"),
        led_language::DIM,
        "pad 6: Move"
    );
    assert_eq!(single(&st, &set, &f, "Left.Remix.3"), 0, "pads 7–8 dark");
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
    assert_eq!(single(&st, &set, &f, "Right.Remix.2"), led_language::DIM);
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
    hold(&mut st);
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
    let on = |st: &S4State, name| single(st, &set, &f, name) == led_language::BRIGHT;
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
fn jog_touch_switched_off_by_default_leaves_the_wheel_to_bend_on_every_s4() {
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
        st.shown.s4.jog_touch = true;
        let touch = |st: &mut S4State, down| {
            translate(st, &set, &press("Left.Jog.Touch", down))
                .into_iter()
                .map(|(a, _)| a)
                .collect::<Vec<_>>()
        };
        assert!(
            !S4State::for_layout(layout).shown.s4.jog_touch,
            "{}: off by default",
            layout.name
        );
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
        assert_eq!(master, if on { 0x7F } else { led_language::DIM });
    }
}

#[test]
fn load_is_dim_where_it_loads_and_dark_where_the_app_refuses() {
    let (mut st, set) = stock(S4Options::default());
    let mut f = st.shown;
    let dim = led_language::DIM;
    assert_eq!(single(&st, &set, &f, "Left.Load"), dim, "empty deck");
    f.decks[0].loaded = true;
    f.decks[0].playing = true;
    assert_eq!(single(&st, &set, &f, "Left.Load"), dim, "playing, allowed");
    f.decks[0].load_refused = true;
    assert_eq!(single(&st, &set, &f, "Left.Load"), 0, "refused");
    st.shift[0] = true;
    assert_eq!(single(&st, &set, &f, "Left.Load"), 0, "refused, SHIFT held");
    st.shift[0] = false;
    st.layer[0] = 2;
    assert_eq!(single(&st, &set, &f, "Left.Load"), dim, "follows deck C");
    f.decks[3].load_refused = true;
    st.layer[1] = 3;
    assert_eq!(single(&st, &set, &f, "Right.Load"), 0, "deck D refused");
}

#[test]
fn the_deck_c_and_d_buttons_light_while_their_side_plays_c_or_d() {
    let (mut st, set) = stock(S4Options::default());
    let f = st.shown;
    for name in ["Left.Deck Select", "Right.Deck Select"] {
        assert_eq!(
            single(&st, &set, &f, name),
            led_language::DIM,
            "{name} on A / B"
        );
    }
    tap(&mut st, &set, "Left.Deck Select");
    assert_eq!(st.layer, [2, 1]);
    assert_eq!(single(&st, &set, &f, "Left.Deck Select"), 0x7F, "on C");
    assert_eq!(
        single(&st, &set, &f, "Right.Deck Select"),
        led_language::DIM,
        "on B"
    );
    tap(&mut st, &set, "Right.Deck Select");
    assert_eq!(single(&st, &set, &f, "Right.Deck Select"), 0x7F, "on D");
    tap(&mut st, &set, "Left.Deck Select");
    assert_eq!(
        single(&st, &set, &f, "Left.Deck Select"),
        led_language::DIM,
        "back on A"
    );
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
    ["Cue", "Play", "Loop.In", "Loop.Out", "Tempo Reset"]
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
    for name in need_a_track("Left") {
        assert_eq!(
            single(&st, &set, &f, &name),
            led_language::DIM,
            "{name}, loaded, stopped"
        );
    }
    f.decks[0].playing = true;
    f.decks[0].loop_active = true;
    assert_eq!(single(&st, &set, &f, "Left.Play"), 0x7F, "playing");
    assert_eq!(
        single(&st, &set, &f, "Left.Cue"),
        led_language::DIM,
        "playing"
    );
    assert_eq!(single(&st, &set, &f, "Left.Loop.In"), 0x7F, "in a loop");
    st.layer[0] = 2;
    assert_eq!(single(&st, &set, &f, "Left.Play"), 0x00, "deck C empty");
    f.decks[2].loaded = true;
    assert_eq!(
        single(&st, &set, &f, "Left.Cue"),
        led_language::DIM,
        "deck C loaded"
    );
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
        led_language::DIM,
        "dim, as before"
    );
}

#[test]
fn the_pads_are_dark_on_an_empty_deck_in_every_mode() {
    assert!(pads_dark_without_track(false, false));
    assert!(!pads_dark_without_track(false, true), "loaded");
    assert!(!pads_dark_without_track(true, false), "picking");
    let (mut st, set) = stock(S4Options::default());
    let mut f = st.shown;
    let t = Instant::now();
    for mode in PadMode::ALL {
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
fn empty_hot_cue_pads_are_dim_white_and_set_ones_bright_in_their_colour() {
    let (mut st, set) = stock(S4Options::default());
    let f = with_cues(&mut st, 0, &[0]);
    let t = Instant::now();
    let cue = colour::pad([0xAA, 0x49, 0x46]);
    assert_eq!(
        pad(&st, &set, &f, "Left.Pads.1", t),
        plain("Left.Pads.1", cue, true)
    );
    assert_eq!(
        pad(&st, &set, &f, "Left.Pads.2", t),
        plain("Left.Pads.2", colour::WHITE, false),
        "empty: pressing sets a cue"
    );
    st.shift[0] = true;
    assert_eq!(
        pad(&st, &set, &f, "Left.Pads.1", t),
        plain("Left.Pads.1", cue, false),
        "SHIFT: a cue to delete"
    );
    assert_eq!(
        pad(&st, &set, &f, "Left.Pads.2", t),
        [0, 0, 0],
        "SHIFT: nothing to delete"
    );
}

#[test]
fn with_shift_a_remix_button_is_dim_on_a_cue_to_delete_and_dark_on_an_empty_one() {
    let (mut st, set) = stock(S4Options::default());
    let f = with_cues(&mut st, 0, &[4]);
    st.shift[0] = true;
    assert_eq!(single(&st, &set, &f, "Left.Remix.1"), led_language::DIM);
    assert_eq!(single(&st, &set, &f, "Left.Remix.2"), 0);
}

#[test]
fn the_selector_pads_are_dim_and_the_current_mode_bright() {
    let (mut st, set) = stock(S4Options::default());
    let t = Instant::now();
    st.pad_mode[0] = pads_of(PadMode::Loops, false);
    open_selector(&mut st, 0, t);
    let f = st.shown;
    for (n, mode) in PadMode::ALL.into_iter().take(4).enumerate() {
        let name = format!("Left.Pads.{}", n + 1);
        let current = mode == PadMode::Loops;
        assert_eq!(
            pad(&st, &set, &f, &name, t),
            plain(&name, mode.colour(), current),
            "{name}"
        );
        assert_ne!(pad(&st, &set, &f, &name, t), [0, 0, 0], "{name} visible");
    }
    for n in 1..=2 {
        let name = format!("Left.Remix.{n}");
        assert_eq!(single(&st, &set, &f, &name), led_language::DIM, "{name}");
    }
    for n in 3..=4 {
        let name = format!("Left.Remix.{n}");
        assert_eq!(single(&st, &set, &f, &name), 0, "{name}: nothing to pick");
    }
}

#[test]
fn pad_five_of_the_selector_picks_freeze_and_the_pads_play_the_slices_while_held() {
    let (mut st, set) = stock(S4Options::default());
    let t = Instant::now();
    open_selector(&mut st, 0, t);
    assert_eq!(
        hit(&mut st, &set, "Left.Remix.1"),
        [],
        "a pick, nothing more"
    );
    assert_eq!(st.mk2_mode(0), pads_of(PadMode::Freeze, false));
    assert_eq!(mode_of(&st, 0), Some(PadMode::Freeze));
    let mut f = st.shown;
    f.decks[0].loaded = true;
    assert_eq!(
        single(&st, &set, &f, "Left.Remix.1"),
        led_language::BRIGHT,
        "the current mode bright"
    );
    shift_at(&mut st, 0, false, t + Duration::from_secs(2));
    assert_eq!(shown(&st, 0), Some(ControllerPads::Freeze));
    assert_eq!(
        tap(&mut st, &set, "Left.Pads.3"),
        [
            (Action::Slice { deck: 0, slot: 2 }, Trigger::Press),
            (Action::Slice { deck: 0, slot: 2 }, Trigger::Release)
        ]
    );
    assert_eq!(
        tap(&mut st, &set, "Left.Remix.4"),
        [
            (Action::Slice { deck: 0, slot: 7 }, Trigger::Press),
            (Action::Slice { deck: 0, slot: 7 }, Trigger::Release)
        ],
        "the remix buttons play slices 5–8, not the stems"
    );
    assert_eq!(
        pad(&st, &set, &f, "Left.Pads.1", t),
        plain("Left.Pads.1", colour::CYAN, false),
        "dim: a slice to play"
    );
    f.decks[0].freeze_held = 0b1001_0000;
    assert_eq!(
        single(&st, &set, &f, "Left.Remix.1"),
        led_language::BRIGHT,
        "held"
    );
    assert_eq!(single(&st, &set, &f, "Left.Remix.2"), led_language::DIM);
    f.decks[0].loaded = false;
    assert_eq!(single(&st, &set, &f, "Left.Remix.2"), 0, "no track: dark");
}

#[test]
fn pad_six_of_the_selector_picks_move_and_the_pads_move_by_the_fine_steps() {
    let (mut st, set) = stock(S4Options::default());
    let t = Instant::now();
    open_selector(&mut st, 0, t);
    hit(&mut st, &set, "Left.Remix.2");
    assert_eq!(st.mk2_mode(0), pads_of(PadMode::Move, false));
    shift_at(&mut st, 0, false, t + Duration::from_secs(2));
    assert_eq!(shown(&st, 0), Some(ControllerPads::Move));
    let moves: Vec<_> = ["Left.Pads.1", "Left.Pads.4", "Left.Remix.1", "Left.Remix.4"]
        .into_iter()
        .flat_map(|name| tap(&mut st, &set, name))
        .collect();
    let by = |beats| (Action::PadMove { deck: 0, beats }, Trigger::Press);
    assert_eq!(
        moves,
        [by(-0.25), by(-0.03125), by(0.03125), by(0.25)],
        "one step a press, nothing on release"
    );
    let mut f = st.shown;
    f.decks[0].loaded = true;
    assert_eq!(single(&st, &set, &f, "Left.Remix.3"), led_language::DIM);
}

#[test]
fn the_app_sets_the_mode_and_reads_it_back() {
    let (mut st, _) = stock(S4Options::default());
    assert_eq!(mode_of(&st, 2), Some(PadMode::HotcuesStems));
    st.pad_mode[2] = pads_of(PadMode::Hotcues, true);
    set_mode(&mut st, 2, PadMode::Hotcues);
    assert_eq!(st.pad_mode[2], pads_of(PadMode::Hotcues, true), "no change");
    set_mode(&mut st, 2, PadMode::Freeze);
    assert_eq!(st.pad_mode[2], pads_of(PadMode::Freeze, false));
    assert_eq!(mode_of(&st, 2), Some(PadMode::Freeze));
    let (mut other, _) = stock(S4Options::default());
    other.mk2_pads = false;
    set_mode(&mut other, 0, PadMode::Loops);
    assert_eq!(mode_of(&other, 0), None, "no pad modes on other models");
}

#[test]
fn a_channel_s_loaded_light_is_dark_without_a_track() {
    let (st, set) = stock(S4Options::default());
    let mut f = st.shown;
    assert_eq!(single(&st, &set, &f, "Mixer.A.Loaded"), 0);
    f.decks[0].loaded = true;
    assert_eq!(single(&st, &set, &f, "Mixer.A.Loaded"), 0x7F);
}

#[test]
fn a_channel_cue_is_dark_while_its_deck_is_empty_and_off_but_still_picks_fx() {
    let (mut st, set) = stock(S4Options::default());
    let mut f = st.shown;
    for name in ["Mixer.A.Cue", "Mixer.B.Cue", "Mixer.C.Cue", "Mixer.D.Cue"] {
        assert_eq!(single(&st, &set, &f, name), 0x00, "{name}, empty");
    }
    f.decks[0].loaded = true;
    assert_eq!(
        single(&st, &set, &f, "Mixer.A.Cue"),
        led_language::DIM,
        "loaded"
    );
    f.channels[0].cue = true;
    assert_eq!(single(&st, &set, &f, "Mixer.A.Cue"), 0x7F, "loaded, on");
    f.channels[2].cue = true;
    assert_eq!(
        single(&st, &set, &f, "Mixer.C.Cue"),
        0x7F,
        "on, empty: bright, it can go off"
    );
    translate(&mut st, &set, &press("Mixer.LoopRec.Delete", true));
    f.channels[2].mixer_fx = 1;
    st.shown = f;
    assert_eq!(single(&st, &set, &f, "Mixer.C.Cue"), 0x7F, "FX picker");
    assert_eq!(
        single(&st, &set, &f, "Mixer.D.Cue"),
        led_language::DIM,
        "FX picker"
    );
}

/// Channel B's CUE byte `t` into the pulse.
fn cue_b(st: &S4State, set: &MappingSet, f: &Feedback, t: Duration) -> u8 {
    let (d, out) = all_leds(st, set, f, st.pulse_from + t);
    out.0[d.led("Mixer.B.Cue").expect("led")]
}

/// SHIFT + channel B's CUE, and the strip the app switches for it.
fn shift_cue_b(st: &mut S4State, set: &MappingSet) {
    translate(st, set, &press("Left.Shift", true));
    for (action, _) in translate(st, set, &press("Mixer.B.Cue", true)) {
        assert_eq!(action, Action::StemKnobs { channel: 1 });
        st.shown.stem_switch[1] ^= true;
    }
    translate(st, set, &press("Mixer.B.Cue", false));
    translate(st, set, &press("Left.Shift", false));
}

#[test]
fn a_channel_cue_pulses_while_shift_and_cue_hold_its_stem_knobs_and_steadies_when_cleared() {
    let (mut st, set) = stock(S4Options::default());
    with_stems(&mut st, 1);
    let mut f = st.shown;
    f.decks[1].loaded = true;
    st.shown = f;
    let half = PULSE_PERIOD / 2;
    assert!(!animating(&st));
    assert_eq!(cue_b(&st, &set, &f, half), led_language::DIM, "plain");
    shift_cue_b(&mut st, &set);
    assert!(animating(&st), "stem mode: the light pulses");
    assert_eq!(cue_b(&st, &set, &f, Duration::ZERO), 0x7F, "bright half");
    assert_eq!(cue_b(&st, &set, &f, half), led_language::DIM, "dim half");
    let mut on = f;
    on.channels[1].cue = true;
    assert_eq!(cue_b(&st, &set, &on, half), led_language::DIM, "cue on too");
    let (d, out) = all_leds(&st, &set, &f, st.pulse_from + half);
    assert_eq!(
        out.0[d.led("Mixer.A.Cue").expect("led")],
        0,
        "others as was"
    );
    shift_cue_b(&mut st, &set);
    assert!(!animating(&st));
    assert_eq!(cue_b(&st, &set, &f, Duration::ZERO), led_language::DIM);
    assert_eq!(cue_b(&st, &set, &on, half), 0x7F, "cleared: steady bright");
}

#[test]
fn with_the_library_up_a_channel_s_cue_shows_where_a_load_goes_like_the_load_button() {
    let (st, set) = stock(S4Options::default());
    let mut f = st.shown;
    let dim = led_language::DIM;
    f.decks[1].loaded = true;
    f.channels[1].cue = true;
    assert_eq!(
        single(&st, &set, &f, "Mixer.B.Cue"),
        0x7F,
        "headphone cue on"
    );
    f.browser.maximized = true;
    assert_eq!(single(&st, &set, &f, "Mixer.B.Cue"), dim, "load allowed");
    f.decks[1].load_refused = true;
    assert_eq!(
        single(&st, &set, &f, "Mixer.B.Cue"),
        0,
        "the app refuses it"
    );
    f.decks[1].load_refused = false;
    f.decks[1].playing = true;
    assert_ne!(
        single(&st, &set, &f, "Mixer.B.Cue"),
        0,
        "the playing deck glows"
    );
}

/// The byte of a mixer channel's CUE light.
fn cue_byte(st: &S4State, set: &MappingSet, f: &Feedback, channel: &str, at: Instant) -> u8 {
    let (d, out) = all_leds(st, set, f, at);
    out.0[d.led(&format!("Mixer.{channel}.Cue")).expect("a CUE light")]
}

/// Four loaded decks with stems, channel B switched to stem knobs.
fn latched_b() -> (S4State, MappingSet, Feedback) {
    let (mut st, set) = stock(S4Options::default());
    let mut f = Feedback {
        deck_count: 4,
        ..Feedback::default()
    };
    for deck in &mut f.decks {
        deck.loaded = true;
        deck.stems = Some([crate::feedback::StemFeedback::default(); 4]);
    }
    st.stems = f.decks.map(|d| d.stems);
    f.stem_switch[1] = true;
    st.shown = f;
    (st, set, f)
}

#[test]
fn with_shift_held_the_channel_cues_tell_stem_knobs_from_mixer_knobs() {
    let (mut st, set, f) = latched_b();
    let at = Instant::now();
    st.shift = [true, false];
    let stem = cue_byte(&st, &set, &f, "B", at);
    let mixer = cue_byte(&st, &set, &f, "A", at);
    assert_ne!(stem, mixer, "stem channel and mixer channel differ");
    assert_eq!(stem, Level::Bright.byte());
    assert_eq!(mixer, Level::Dim.byte());
    // No pulse: the same a moment later.
    let later = at + Duration::from_millis(700);
    assert_eq!(cue_byte(&st, &set, &f, "B", later), stem);
    // The headphone cue on a mixer channel does not light like stem mode.
    let mut on = f;
    on.channels[0].cue = true;
    assert_eq!(cue_byte(&st, &set, &on, "A", at), mixer);
}

#[test]
fn without_shift_the_channel_cues_keep_their_pulse_and_cue_lights() {
    let (mut st, set, mut f) = latched_b();
    let at = Instant::now();
    st.shift = [false; 2];
    let b: Vec<u8> = (0..14)
        .map(|n| cue_byte(&st, &set, &f, "B", at + Duration::from_millis(100 * n)))
        .collect();
    assert!(b.iter().any(|&v| v != b[0]), "the stem pulse stays: {b:?}");
    assert_eq!(cue_byte(&st, &set, &f, "A", at), Level::Dim.byte());
    f.channels[0].cue = true;
    assert_eq!(cue_byte(&st, &set, &f, "A", at), Level::Bright.byte());
}

#[test]
fn a_latched_channel_reports_stem_knobs_to_the_app_without_stems_too() {
    let (mut st, _, _) = latched_b();
    assert!(st.stem_mode_set(1) && !st.stem_mode_set(0));
    st.stems[1] = None;
    assert!(!st.stem_on(1), "the knobs stay the mixer's without stems");
    assert!(st.stem_mode_set(1), "the mode is still set: a load resets");
    st.shown.stem_switch[1] = false;
    assert!(!st.stem_mode_set(1));
}
