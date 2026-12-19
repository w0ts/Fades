//! Preferences' DVS page through the whole app: it shows its sections; a
//! deck's setting edited on the page shows in the deck's DVS panel and one
//! edited in the panel shows on the page (both edit the same settings); a
//! tuning change reaches the engine; an input's calibration is reset from
//! the page.

use eframe::egui::{self, Pos2, Rect, epaint::ClippedShape};
use fades_engine::Command;
use fades_engine::timecode::Correction;

use super::Harness;
use super::cues::{click, frame_with, text_at};
use super::layout::themed;
use crate::prefs::Page;
use crate::status::DeckType;

fn whole(h: &Harness) -> Rect {
    Rect::from_min_size(Pos2::ZERO, h.screen)
}

/// Where `text` is drawn, once.
fn one(shapes: &[ClippedShape], h: &Harness, text: &str) -> Rect {
    let found = text_at(shapes, text, whole(h));
    assert_eq!(found.len(), 1, "{text}: {found:?}");
    found[0]
}

/// Deck A a DVS deck on IN 1-2, its input calibrated, the DVS page open as
/// the compact screen draws it.
fn page() -> Harness {
    let mut h = themed("dvs page");
    let mut picked = [None; fades_engine::DECKS];
    picked[0] = Some(DeckType::Timecode);
    h.app.apply_deck_types(picked);
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.app.settings.timecode.calibrations = h.app.settings.timecode.calibrations.set_by_hand(
        (0, 1),
        Correction {
            balance_db: 4.0,
            phase_deg: 30.0,
        },
    );
    h.app.settings.compact_hub = true;
    h.app.prefs.show_page(Page::Dvs);
    h.frame();
    h.frame();
    h
}

#[test]
fn the_dvs_page_shows_its_sections() {
    let mut h = page();
    let shapes = frame_with(&mut h, Vec::new());
    for text in [
        "EVERY DECK",
        "Knock Tolerance",
        "Needle Lift",
        "Needle Drop Distance",
        "Smoothing",
        "Needle Lifted",
        "CALIBRATION",
        "IN 1-2",
        "Balance",
        "Phase",
        "DECKS",
        "DECK A",
        "Record",
        "Polarity",
    ] {
        assert!(!text_at(&shapes, text, whole(&h)).is_empty(), "{text}");
    }
}

#[test]
fn a_deck_setting_edited_on_the_page_shows_in_the_panel_and_back() {
    let mut h = page();
    assert!(!h.app.settings.timecode.decks[0].rpm_45);
    let shapes = frame_with(&mut h, Vec::new());
    let rpm = one(&shapes, &h, "45 rpm");
    click(&mut h, rpm.center(), egui::PointerButton::Primary);
    h.frame();
    assert!(h.app.settings.timecode.decks[0].rpm_45, "the page set it");
    let panel = h.app.decks[0].dvs.as_deref().expect("a DVS deck");
    assert!(panel.deck.rpm_45, "the deck's panel shows it");

    // The panel's edit (what it sends): the page shows it.
    let mut edited = panel.deck.clone();
    edited.record = "traktor_b".into();
    h.app.apply_dvs_setup(0, (edited, Some((0, 1))));
    let shapes = frame_with(&mut h, Vec::new());
    one(&shapes, &h, "Traktor Scratch, side B");
}

#[test]
fn an_input_s_calibration_is_reset_from_the_page() {
    let mut h = page();
    let shapes = frame_with(&mut h, Vec::new());
    let reset = one(&shapes, &h, "Reset");
    click(&mut h, reset.center(), egui::PointerButton::Primary);
    h.frame();
    assert!(
        h.app
            .settings
            .timecode
            .calibrations
            .get(Some((0, 1)))
            .is_none()
    );
    assert_eq!(h.app.settings.timecode.calibrations.all(), &[]);
}

#[test]
fn a_tuning_change_reaches_the_engine_and_defaults_bring_it_back() {
    let mut h = page();
    h.app.settings.timecode.decks[0].record = "traktor_a".into();
    // The deck's decoder was asked for by the page's frames.
    h.app.settings.timecode.tuning.knock_hold_s = 1.0;
    h.app.settings.timecode.tuning.smoothing = 1.0;
    let state = h.app.engine_state();
    h.app.outbox.clear();
    h.app.poll_timecode(&state);
    let tuning = h.app.outbox.iter().find_map(|c| match c {
        Command::TimecodeSettings(0, s) => Some(s.tuning),
        _ => None,
    });
    let tuning = tuning.expect("the new tuning sent");
    assert_eq!(tuning.knock_hold_s, 1.0);
    assert!((tuning.slow_s - 0.09).abs() < 1e-12, "{tuning:?}");

    // Defaults, on the page.
    let shapes = frame_with(&mut h, Vec::new());
    let defaults = one(&shapes, &h, "Defaults");
    click(&mut h, defaults.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(
        h.app.settings.timecode.tuning,
        crate::timecode::tuning::DvsTuning::default()
    );
}
