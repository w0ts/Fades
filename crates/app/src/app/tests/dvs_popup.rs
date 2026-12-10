//! The DVS button's panel through the whole app, with real clicks: it
//! stays open while its switches and lists are used, and closes on a click
//! outside it.

use eframe::egui::{self, Pos2, Rect, epaint::ClippedShape};

use super::Harness;
use super::cues::{click, frame_with, text_at};
use super::layout::themed;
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

fn is_open(shapes: &[ClippedShape], h: &Harness) -> bool {
    !text_at(shapes, "Needle Lifted", whole(h)).is_empty()
}

fn dvs_deck() -> Harness {
    let mut h = themed("dvs-popup");
    let mut picked = [None; fades_engine::DECKS];
    picked[0] = Some(DeckType::Timecode);
    h.app.apply_deck_types(picked);
    h.frame();
    h.frame();
    h
}

#[test]
fn the_dvs_panel_stays_open_while_its_settings_change() {
    let mut h = dvs_deck();
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "closed at first");
    let button = super::dvs_transport::dvs_button_rect("dvs popup button");
    click(&mut h, button.center(), egui::PointerButton::Primary);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(is_open(&shapes, &h), "the button opens it");

    // A switch: the value changes, the panel stays.
    let phono = one(&shapes, &h, "Phono");
    click(&mut h, phono.center(), egui::PointerButton::Primary);
    h.frame();
    assert!(h.app.settings.timecode.decks[0].phono, "phono on");
    let shapes = frame_with(&mut h, Vec::new());
    assert!(is_open(&shapes, &h), "a switch keeps it open");

    // A list: open it, pick an entry; the value changes, the panel stays.
    let record = one(&shapes, &h, "Detect from the signal");
    click(&mut h, record.center(), egui::PointerButton::Primary);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(is_open(&shapes, &h), "opening a list keeps it open");
    let entry = one(&shapes, &h, "Traktor Scratch, side B");
    click(&mut h, entry.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(h.app.settings.timecode.decks[0].record, "traktor_b");
    let shapes = frame_with(&mut h, Vec::new());
    assert!(is_open(&shapes, &h), "a list's pick keeps it open");

    // A click outside: it closes.
    let outside = Pos2::new(h.screen.x - 5.0, h.screen.y - 5.0);
    click(&mut h, outside, egui::PointerButton::Primary);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "a click outside closes it");
}

fn escape() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn esc_closes_a_list_first_then_the_panel_and_the_button_closes_it_too() {
    let mut h = dvs_deck();
    h.frame();
    let button = super::dvs_transport::dvs_button_rect("dvs popup button");
    click(&mut h, button.center(), egui::PointerButton::Primary);
    let shapes = frame_with(&mut h, Vec::new());
    let record = one(&shapes, &h, "Detect from the signal");
    click(&mut h, record.center(), egui::PointerButton::Primary);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(
        !text_at(&shapes, "Traktor Scratch, side B", whole(&h)).is_empty(),
        "list open"
    );

    frame_with(&mut h, vec![escape()]);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(
        text_at(&shapes, "Traktor Scratch, side B", whole(&h)).is_empty(),
        "Esc closed the list"
    );
    assert!(is_open(&shapes, &h), "and kept the panel");
    frame_with(&mut h, vec![escape()]);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "a second Esc closes the panel");

    // The button opens it again, and a second click closes it.
    click(&mut h, button.center(), egui::PointerButton::Primary);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(is_open(&shapes, &h));
    click(&mut h, button.center(), egui::PointerButton::Primary);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "the button's second click closes it");
}
