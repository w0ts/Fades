use super::super::leds;
use super::*;
use crate::feedback::HotcueKind;
use crate::kontrol::s4mk2_import::{self, tests as file};

const LIT: u8 = 0x7F;

fn mk2() -> &'static crate::s4mk3::Layout {
    &crate::kontrol::s4mk2::LAYOUT
}

fn imported() -> MappingSet {
    MappingSet {
        mappings: s4mk2_import::complete(file::file(), &file::factory()),
        ..MappingSet::default()
    }
}

fn factory() -> MappingSet {
    MappingSet {
        mappings: file::factory(),
        ..MappingSet::default()
    }
}

fn state(f: &Feedback) -> S4State {
    let mut st = S4State::for_layout(mk2());
    st.shown = *f;
    st
}

/// Every light as the driver sends it, by button name.
fn lights(st: &S4State, set: &MappingSet, f: &Feedback) -> impl Fn(&str) -> bool + use<> {
    let d = Decoder::new(mk2());
    let mut out = leds(&d, st, f);
    if let Some(deck_leds) = mk2().deck_leds {
        deck_leds(f, &d, st.layer, &mut out);
    }
    show(&d, st, set, f, &mut out);
    move |name| out.0[d.led(name).expect(name)] == LIT
}

#[test]
fn with_shift_the_fx_assign_buttons_show_the_crossfader_side() {
    let mut f = Feedback::default();
    f.channels[2].fx_assign = [false, true, false, false];
    f.channels[2].xfader_side = Some(false);
    let mut st = state(&f);
    let set = imported();
    let lit = lights(&st, &set, &f);
    assert!(
        !lit("Mixer.C.FX Assign 1") && lit("Mixer.C.FX Assign 2"),
        "FX assign"
    );
    st.shift[1] = true;
    let lit = lights(&st, &set, &f);
    assert!(lit("Mixer.C.FX Assign 1"), "left side");
    assert!(!lit("Mixer.C.FX Assign 2"));
    f.channels[2].xfader_side = None;
    st.shown = f;
    let lit = lights(&st, &set, &f);
    assert!(
        !lit("Mixer.C.FX Assign 1") && !lit("Mixer.C.FX Assign 2"),
        "no side"
    );
}

#[test]
fn a_mapped_hotcue_lights_when_it_is_set() {
    let mut f = Feedback::default();
    f.decks[0].loaded = true;
    let set = imported();
    assert!(!lights(&state(&f), &set, &f)("Left.Remix.1"), "empty");
    f.decks[0].hotcues[0] = HotcueKind::Cue;
    assert!(lights(&state(&f), &set, &f)("Left.Remix.1"), "set");
}

#[test]
fn stock_pads_one_to_four_show_the_type_colour_and_the_remix_slots_only_on_or_off() {
    let mut f = Feedback::default();
    f.decks[0].loaded = true;
    f.decks[0].hotcues[0] = HotcueKind::Loop;
    f.decks[0].hotcue_colours[0] = [0xA3, 0xD9, 0x4F];
    f.decks[0].hotcues[3] = HotcueKind::Load;
    f.decks[0].hotcue_colours[3] = [0x2F, 0xE0, 0xD0];
    f.decks[0].hotcues[4] = HotcueKind::FadeIn;
    f.decks[0].hotcue_colours[4] = [0xFF, 0x7A, 0x1A];
    let set = MappingSet {
        mappings: (mk2().default_mappings)(),
        ..MappingSet::default()
    };
    let st = state(&f);
    let d = Decoder::new(mk2());
    let mut out = leds(&d, &st, &f);
    show(&d, &st, &set, &f, &mut out);
    let rgb = |name: &str| {
        let at = d.button(name).and_then(|b| b.rgb).expect(name);
        [out.0[at], out.0[at + 1], out.0[at + 2]]
    };
    let full = |code| colour::rgb(code).map(|c| (u16::from(c) * 0x7F / 255) as u8);
    assert_eq!(rgb("Left.Pads.1"), full(colour::LIME), "a loop");
    assert_eq!(rgb("Left.Pads.4"), full(colour::CYAN), "a load point");
    assert_eq!(rgb("Left.Pads.2"), [0, 0, 0], "empty");
    let lit = |name: &str| out.0[d.led(name).expect(name)] == LIT;
    assert!(lit("Left.Remix.1"), "hotcue 5 set: lit, one colour");
    assert!(!lit("Left.Remix.2"), "hotcue 6 empty");
}

#[test]
fn the_mk2_snap_master_and_quant_lights_follow_their_settings() {
    let set = MappingSet {
        mappings: (mk2().default_mappings)(),
        ..MappingSet::default()
    };
    let d = Decoder::new(mk2());
    let lit = |f: &Feedback, name: &str| {
        let st = state(f);
        let mut out = leds(&d, &st, f);
        show(&d, &st, &set, f, &mut out);
        out.0[d.led(name).expect(name)] == LIT
    };
    let mut f = Feedback::default();
    let centre = ["Mixer.Snap", "Mixer.Master Button", "Mixer.Quant"];
    assert!(centre.iter().all(|name| !lit(&f, name)));
    f.snap = true;
    assert!(lit(&f, "Mixer.Snap"));
    assert!(!lit(&f, "Mixer.Master Button") && !lit(&f, "Mixer.Quant"));
    f.clock_master = true;
    f.quantize = true;
    assert!(lit(&f, "Mixer.Master Button"), "the clock leads");
    assert!(lit(&f, "Mixer.Quant"));
}

#[test]
fn shift_shows_the_state_of_the_shifted_function() {
    let mut f = Feedback::default();
    f.decks[0].keylock = true;
    f.decks[0].master = true;
    let mut st = state(&f);
    let set = factory();
    let lit = lights(&st, &set, &f);
    assert!(
        !lit("Left.Play") && !lit("Left.Sync"),
        "not playing, not synced"
    );
    st.shift[0] = true;
    let lit = lights(&st, &set, &f);
    assert!(lit("Left.Play"), "SHIFT + PLAY is keylock");
    assert!(lit("Left.Sync"), "SHIFT + SYNC is master");
}

#[test]
fn browser_loop_recorder_deck_and_tempo_buttons_light() {
    let mut f = Feedback::default();
    f.browser.preview = true;
    f.loop_recorder.state = 3;
    f.decks[3].loaded = true;
    f.decks[3].tempo = 1.0;
    f.decks[0].loaded = true;
    f.decks[0].tempo = 1.02;
    let mut st = state(&f);
    st.layer = [0, 3];
    let lit = lights(&st, &factory(), &f);
    assert!(lit("Mixer.Preview"), "preview");
    assert!(lit("Mixer.LoopRec.Record"), "recording");
    assert!(
        lit("Right.Deck Select") && !lit("Left.Deck Select"),
        "deck D shown"
    );
    assert!(
        lit("Right.Tempo Reset") && !lit("Left.Tempo Reset"),
        "at 0 %"
    );
}

#[test]
fn other_controllers_keep_their_lights() {
    let st = S4State::for_layout(&crate::kontrol::s4mk1::LAYOUT);
    assert!(!st.function_leds);
}

#[test]
fn another_controller_s_rows_light_nothing_here() {
    let f = Feedback::default();
    let st = state(&f);
    let row = |native: &str, action| crate::Mapping {
        native: Some(native.to_owned()),
        ..crate::Mapping::new(
            Input::Hid("Left.Sync".into()),
            action,
            crate::Interaction::Trigger,
        )
    };
    let mut set = MappingSet {
        mappings: vec![row(crate::kontrol::x1mk2::NAME, Action::Snap)],
        ..MappingSet::default()
    };
    assert_eq!(function(&st, &set, "Left.Sync"), None);
    set.mappings.push(row(mk2().name, Action::Quantize));
    assert_eq!(function(&st, &set, "Left.Sync"), Some(Action::Quantize));
}
