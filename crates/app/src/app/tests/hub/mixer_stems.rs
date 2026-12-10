//! The tablet hub's Mixer page has room for the EQ, the filter and the four
//! stem volumes of every channel at once, so it shows all of them, with no
//! STEM switch. Where the room is short the strips keep their switch.

use eframe::egui;

use super::super::cues::frame_with;
use super::super::layout::frame_with_texts;
use super::Harness;
use crate::mixer_layout::StemPlace;

fn mixer_page(name: &str, screen: egui::Vec2, decks: usize) -> Harness {
    let mut h = super::sized(name, screen);
    h.app.settings.deck_count = decks;
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    h.app.decks[0].give_stems();
    h.frame();
    h.frame();
    h
}

/// Where the labels `text` were drawn, left to right.
fn labels(h: &mut Harness, text: &str) -> Vec<egui::Rect> {
    let mut found: Vec<egui::Rect> = frame_with_texts(h)
        .into_iter()
        .filter(|(t, _)| t == text)
        .map(|(_, rect)| rect)
        .collect();
    found.sort_by(|a, b| a.left().total_cmp(&b.left()));
    found
}

/// Drags the knob above `label` down by `by` points.
fn drag_down(h: &mut Harness, label: egui::Rect, by: f32) {
    let from = label.center() - egui::vec2(0.0, 22.0);
    let button = |at, pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame_with(h, vec![egui::Event::PointerMoved(from)]);
    frame_with(h, vec![button(from, true)]);
    for step in 1..=10 {
        let at = from + egui::vec2(0.0, by * f64::from(step).min(10.0) as f32 / 10.0);
        frame_with(h, vec![egui::Event::PointerMoved(at)]);
    }
    frame_with(h, vec![button(from + egui::vec2(0.0, by), false)]);
    h.frame();
}

#[test]
fn every_strip_shows_its_eq_and_its_stem_volumes_together() {
    let mut h = mixer_page("mixer-stems-both", egui::vec2(1180.0, 820.0), 2);
    assert_eq!(h.app.mixer.stem_place, StemPlace::Beside, "room for both");
    for eq in ["HI", "MID", "LO"] {
        assert_eq!(labels(&mut h, eq).len(), 2, "{eq} on both strips");
    }
    for stem in ["DRUM", "BASS", "OTHR", "VOX"] {
        assert_eq!(labels(&mut h, stem).len(), 2, "{stem} on both strips");
    }
    assert!(
        labels(&mut h, "STEM").is_empty(),
        "no switch where both are there"
    );
}

#[test]
fn the_stem_volumes_of_a_track_with_stems_turn_and_those_without_stay_still() {
    let mut h = mixer_page("mixer-stems-inert", egui::vec2(1180.0, 820.0), 2);
    let drums = labels(&mut h, "DRUM");
    drag_down(&mut h, drums[1], 60.0);
    assert!(
        h.app.decks[1].stem_controls[0].volume > 0.99,
        "B has no stems: its knob is greyed and still"
    );
    drag_down(&mut h, drums[0], 60.0);
    assert!(
        h.app.decks[0].stem_controls[0].volume < 0.9,
        "A's knob turned the stem volume, as the deck's own controls do"
    );
}

#[test]
fn the_pages_strips_stay_inside_the_card_at_the_least_tablet_size() {
    for (name, screen, decks) in [
        ("mixer-stems-4", egui::vec2(1180.0, 820.0), 4),
        ("mixer-stems-4-tall", egui::vec2(820.0, 1180.0), 4),
    ] {
        let mut h = mixer_page(name, screen, decks);
        let drawn = h.app.drawn_rows[0].mixer.expect("mixer");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, screen);
        assert!(
            screen.contains_rect(drawn.card),
            "{name}: the card is on screen"
        );
        assert!(
            drawn.strips.right() <= drawn.card.right() + 0.5,
            "{name}: the strips {:?} end inside the card {:?}",
            drawn.strips,
            drawn.card
        );
        if h.app.mixer.stem_place == StemPlace::Beside {
            for rect in labels(&mut h, "VOX") {
                assert!(
                    drawn.card.contains_rect(rect),
                    "{name}: a stem label {rect:?} is inside the card {:?}",
                    drawn.card
                );
            }
        } else {
            assert_eq!(
                labels(&mut h, "STEM").len(),
                decks,
                "{name}: without the room the strips keep their switch"
            );
        }
    }
}

#[test]
fn another_screen_keeps_the_stem_switch() {
    let mut h = mixer_page("mixer-stems-switch", egui::vec2(1180.0, 820.0), 2);
    h.app.hub_slide = Some(crate::hub::Slide::Fx);
    h.frame();
    h.app.hub_slide = None;
    h.app.settings.hub_main = true;
    h.frame();
    assert_eq!(h.app.mixer.stem_place, StemPlace::Switch);
}
