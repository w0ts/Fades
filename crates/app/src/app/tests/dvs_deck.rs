//! DVS as a deck type: picked from the deck's menu (or its mapping) it
//! turns the deck's timecode on and the feature with it, Live Input off;
//! any other type turns it off; it is saved with the settings and in
//! layouts; the deck's own panel edits the settings Preferences show and
//! says what to do while no input is chosen.

use fades_control::{Action, Trigger};

use super::Harness;
use crate::features::Feature;
use crate::status::DeckType;

fn pick(h: &mut Harness, deck: usize, deck_type: DeckType) {
    // What the menu's click asks for (`DeckEvent::Layout`).
    let mut picked = [None; fades_engine::DECKS];
    picked[deck] = Some(deck_type);
    h.app.apply_deck_types(picked);
    h.frame();
}

#[test]
fn picking_dvs_turns_the_deck_s_timecode_on_and_live_input_off_and_back() {
    let mut h = Harness::new("dvs pick");
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::LiveInput, &state);
    assert!(h.app.decks[1].live);
    pick(&mut h, 1, DeckType::Timecode);
    assert!(h.app.settings.timecode.decks[1].on, "timecode on");
    assert!(!h.app.decks[1].live, "Live Input off");
    assert_eq!(h.app.deck_type(1), DeckType::Timecode);
    assert_eq!(
        h.app.decks[1].deck_type(),
        DeckType::Timecode,
        "the menu lights DVS"
    );
    pick(&mut h, 1, DeckType::LiveInput);
    assert!(h.app.decks[1].live);
    assert!(
        !h.app.settings.timecode.decks[1].on,
        "Live Input turns it off"
    );
    pick(&mut h, 1, DeckType::Timecode);
    pick(&mut h, 1, DeckType::Sample);
    assert!(
        !h.app.settings.timecode.decks[1].on,
        "a sample deck has none"
    );
    pick(&mut h, 1, DeckType::Timecode);
    assert_eq!(
        h.app.deck_type(1),
        DeckType::Timecode,
        "a sample deck turns DVS"
    );
    pick(&mut h, 1, DeckType::Track);
    assert!(!h.app.settings.timecode.decks[1].on);
    assert_eq!(h.app.deck_type(1), DeckType::Track);
}

#[test]
fn the_mapping_turns_a_deck_dvs_and_back() {
    let mut h = Harness::new("dvs mapping");
    let state = h.app.engine_state();
    h.app
        .execute(Action::TimecodeOn { deck: 2 }, Trigger::Press, &state);
    assert_eq!(h.app.deck_type(2), DeckType::Timecode);
    h.app
        .execute(Action::TimecodeOn { deck: 2 }, Trigger::Press, &state);
    assert_eq!(h.app.deck_type(2), DeckType::Track);
}

#[test]
fn a_dvs_deck_is_saved_with_the_settings_but_not_in_layouts() {
    let mut h = Harness::new("dvs saved");
    pick(&mut h, 0, DeckType::Timecode);
    let text = serde_json::to_string(&h.app.settings).expect("saves");
    let (back, rejected) = crate::prefs::Settings::from_json(&text);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert!(back.timecode.decks[0].on, "the settings keep it");
    // A layout is not about it: loading one leaves the deck as it is.
    let setup = h.app.deck_setup();
    let screen = crate::layouts::ScreenLayout::of(&h.app.settings);
    crate::layouts::add(&mut h.app.settings.layouts, "Vinyl", screen, setup).unwrap();
    pick(&mut h, 0, DeckType::Track);
    h.app.apply_layout(0);
    assert_eq!(h.app.deck_type(0), DeckType::Track, "not brought back");
    pick(&mut h, 0, DeckType::Timecode);
    assert_eq!(
        h.app.active_layout(),
        Some(0),
        "nor does it change the layout"
    );
    let saved = serde_json::to_string(&h.app.settings.layouts).unwrap();
    assert!(!saved.contains("Timecode"), "{saved}");
}

#[test]
fn old_layouts_and_settings_load_as_before() {
    // Layouts saved earlier hold the decks' types: they are read and left out.
    let old: crate::layouts::DeckSetup = serde_json::from_str(
        r#"{"deck_types": ["Track", "Sample", "LiveInput", "Track"], "sample_sets": [null, null, null, null]}"#,
    )
    .expect("an old layout reads");
    assert_eq!(old, crate::layouts::DeckSetup::default());
    let (s, _) = crate::prefs::Settings::from_json(r#"{"wave_zoom_s": 8.0}"#);
    assert!(s.features.on(Feature::Timecode), "the feature defaults on");
    assert!(s.timecode.decks.iter().all(|d| !d.on), "no deck turns DVS");
}

#[test]
fn a_fresh_dvs_deck_says_to_choose_its_input_and_its_panel_sets_it() {
    let mut h = Harness::new("dvs panel");
    h.app.settings.input_routing.decks[1] = None;
    pick(&mut h, 1, DeckType::Timecode);
    h.frame();
    let setup = h.app.decks[1]
        .dvs
        .clone()
        .expect("a DVS deck has its panel");
    assert!(h.app.decks[0].dvs.is_none(), "a track deck has none");
    if setup.inputs > 0 {
        assert_eq!(
            setup.hint().as_deref(),
            Some("Choose the turntable's input: DVS button > Input")
        );
    }
    // The panel's change reaches the settings Preferences show.
    let mut changed = setup.deck.clone();
    changed.rpm_45 = true;
    changed.on = false;
    // What the panel sends (`DeckEvent::Dvs`).
    h.app.apply_dvs_setup(1, (changed, Some((0, 1))));
    h.frame();
    assert!(h.app.settings.timecode.decks[1].rpm_45);
    assert!(
        h.app.settings.timecode.decks[1].on,
        "on stays the deck type's"
    );
    assert_eq!(h.app.settings.input_routing.decks[1], Some((0, 1)));
    assert_eq!(
        h.app.decks[1].dvs.as_ref().map(|d| d.routing),
        Some(Some((0, 1)))
    );
}

/// A DVS deck's input pair is picked in its DVS panel, a live input's in
/// its own panel: neither strip in the mixer has an input selector, and
/// the DVS deck's strip is a track deck's, with its key.
#[test]
fn a_dvs_deck_s_mixer_strip_has_no_input_selector() {
    let mut h = Harness::new("dvs mixer input");
    pick(&mut h, 1, DeckType::Timecode);
    let state = h.app.engine_state();
    h.app.prepare_mixer(&state);
    assert!(
        !h.app.mixer.live[1],
        "the DVS deck's strip is a track deck's"
    );
    assert!(!h.app.decks[1].live, "a DVS deck is not a live input");
}

/// The mode button is on a DVS deck from the start: before any input is
/// chosen or a record read.
#[test]
fn a_dvs_deck_shows_its_mode_button_before_it_reads_anything() {
    let mut h = Harness::new("dvs mode button");
    h.app.settings.input_routing.decks[2] = None;
    pick(&mut h, 2, DeckType::Timecode);
    h.frame();
    let header = h.app.decks[2].timecode.expect("the mode button shows");
    assert_eq!(header.mode, crate::timecode::Mode::Relative);
    assert!(header.state.is_none(), "nothing read yet");
    h.app.set_timecode_mode(2, None);
    h.frame();
    assert_eq!(
        h.app.decks[2].timecode.map(|t| t.mode),
        Some(crate::timecode::Mode::Internal)
    );
    pick(&mut h, 2, DeckType::Track);
    h.frame();
    assert!(h.app.decks[2].timecode.is_none(), "a track deck has none");
}

/// The deck's DVS panel keeps its width at its longest texts: a detected
/// record's name, the hint, every signal flag, the scope open with its
/// explanation. Nothing grows past the panel's width.
#[test]
fn the_dvs_panel_stays_narrow_at_its_longest_texts() {
    use fades_engine::timecode::{Signal, TimecodeState};
    let mut h = Harness::new("dvs panel width");
    h.app.settings.input_routing.decks[1] = Some((0, 1));
    pick(&mut h, 1, DeckType::Timecode);
    {
        let deck = &mut h.app.settings.timecode.decks[1];
        deck.record.clear();
        "traktor_b".clone_into(&mut deck.detected);
        deck.detected_45 = true;
    }
    h.frame();
    let mut setup = *h.app.decks[1]
        .dvs
        .clone()
        .expect("a DVS deck has its panel");
    setup.inputs = 6;
    setup.peaks = vec![0.0, 0.0, 0.3, 0.3, 0.0, 0.0];
    assert!(setup.hint().is_some(), "the longest hint shows");
    setup.monitor.active = true;
    setup.monitor.state = Some(TimecodeState {
        signal: Signal::Ok,
        pitch: -1.0823,
        quality: 0.99,
        level: 0.11,
        inverted: true,
        past_safe: true,
        ..TimecodeState::default()
    });
    setup.monitor.points = (0..512)
        .map(|i| {
            let a = i as f32 * 0.2;
            [a.sin() * 0.3, a.cos() * 0.3]
        })
        .collect();
    let ctx = eframe::egui::Context::default();
    let mut edited = (setup.deck.clone(), setup.routing);
    let mut width = 0.0;
    let input = eframe::egui::RawInput {
        screen_rect: Some(eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            eframe::egui::vec2(1600.0, 1200.0),
        )),
        ..eframe::egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        ui.vertical(|ui| {
            crate::deck_view::dvs_setup_panel(ui, &setup, 1, &mut edited);
            width = ui.min_rect().width();
        });
    });
    output.textures_delta.clear();
    assert!(
        width <= crate::deck_view::DVS_PANEL_WIDTH + 0.5,
        "the panel grew to {width} px"
    );
}

/// Every DVS setting is made in the deck's DVS panel and remembered: the
/// input pair picked there (the same setting the mixer strip shows), the
/// record, speed, phono, polarity, needle lifted and mode survive a save
/// and a load.
#[test]
fn the_dvs_panel_s_choices_are_remembered_per_deck() {
    let mut h = Harness::new("dvs remembered");
    pick(&mut h, 1, DeckType::Timecode);
    let mut deck = h.app.settings.timecode.decks[1].clone();
    "traktor_b".clone_into(&mut deck.record);
    deck.rpm_45 = true;
    deck.phono = true;
    deck.invert = Some(true);
    deck.lost = crate::timecode::Lost::Stop;
    deck.mode = crate::timecode::Mode::Absolute;
    // What the panel sends (`DeckEvent::Dvs`).
    h.app.apply_dvs_setup(1, (deck.clone(), Some((2, 3))));
    h.frame();
    let text = serde_json::to_string(&h.app.settings).expect("saves");
    let (back, rejected) = crate::prefs::Settings::from_json(&text);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(back.input_routing.decks[1], Some((2, 3)));
    assert_eq!(
        back.timecode.lost,
        crate::timecode::Lost::Stop,
        "every deck's"
    );
    let per_deck = crate::timecode::DeckTimecode {
        lost: crate::timecode::Lost::default(),
        ..deck
    };
    assert_eq!(back.timecode.decks[1], per_deck, "every DVS setting");
    assert_eq!(back.timecode.decks[0], h.app.settings.timecode.decks[0]);
}

/// Settings saved while the scope could be collapsed (`scope_open`) load:
/// the old field is ignored, every other one read.
#[test]
fn old_settings_with_the_scope_switch_load() {
    let (back, rejected) = crate::prefs::Settings::from_json(
        r#"{"timecode": {"decks": [{"on": true, "rpm_45": true, "scope_open": true, "phono": true}]}}"#,
    );
    assert!(rejected.is_empty(), "{rejected:?}");
    let deck = &back.timecode.decks[0];
    assert!(deck.on && deck.rpm_45 && deck.phono);
}

#[test]
fn switching_the_feature_off_turns_the_dvs_decks_to_track_and_on_brings_them_back() {
    let mut h = Harness::new("dvs feature");
    pick(&mut h, 1, DeckType::Timecode);
    h.app.settings.timecode.decks[1].phono = true;
    assert_eq!(h.app.deck_type(1), DeckType::Timecode);

    h.app.settings.features = h.app.settings.features.with(Feature::Timecode, false);
    h.frame();
    assert_eq!(
        h.app.deck_type(1),
        DeckType::Track,
        "a track deck while off"
    );
    assert_eq!(
        h.app.decks[1].deck_type(),
        DeckType::Track,
        "and in its menu"
    );
    assert!(h.app.decks[1].dvs.is_none(), "no DVS panel");
    assert!(h.app.settings.timecode.decks[1].phono, "its settings wait");

    // Off: no DVS deck can be made, from the menu or a mapping.
    pick(&mut h, 2, DeckType::Timecode);
    assert_eq!(h.app.deck_type(2), DeckType::Track, "the menu does nothing");
    let state = h.app.engine_state();
    h.app
        .execute(Action::TimecodeOn { deck: 3 }, Trigger::Press, &state);
    assert_eq!(
        h.app.deck_type(3),
        DeckType::Track,
        "the mapping does nothing"
    );
    assert!(!h.app.settings.features.on(Feature::Timecode), "stays off");

    h.app.settings.features = h.app.settings.features.with(Feature::Timecode, true);
    h.frame();
    assert_eq!(h.app.deck_type(1), DeckType::Timecode, "back as DVS");
    assert!(h.app.settings.timecode.decks[1].phono, "with its settings");
    assert_eq!(h.app.deck_type(2), DeckType::Track);
}
