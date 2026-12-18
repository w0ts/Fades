//! The waveform zoom through the hand's paths: the − / + at the top right
//! of a deck's big view (in the deck or in the strip above the decks),
//! clicked, Ctrl + wheel over the waveform, and the keyboard's − / = / + with
//! the stock keyboard mapping.

use eframe::egui;

use super::Harness;
use super::cues::{click, frame_with};
use super::layout::{frame_with_texts, themed};
use crate::deck_view::{BigView, DeckSize, StemPlace, WaveAbove, ZoomKind};

fn zooms(h: &Harness) -> (f64, f64) {
    (h.app.settings.wave_zoom_s, h.app.settings.strip_zoom_s)
}

/// A notch of the wheel at `at` with `modifiers` held.
fn wheel(h: &mut Harness, at: egui::Pos2, y: f32, modifiers: egui::Modifiers) {
    let notch = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, y),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers,
    };
    frame_with(h, vec![egui::Event::PointerMoved(at)]);
    frame_with(h, vec![notch]);
    h.frame();
}

#[test]
fn ctrl_and_the_wheel_zoom_the_waveform_under_the_pointer() {
    let mut h = themed("zoom-wheel");
    let ids = h.tracks(&["a"]);
    h.app.load_from_library(0, ids[0]);
    h.until("A loaded", |app| {
        app.decks[0].track_id().is_some() && !app.decks[0].is_busy()
    });
    for wave in [WaveAbove::Off, WaveAbove::Big] {
        for view in [BigView::Waveform, BigView::StemLanes] {
            let a = &mut h.app.decks[0];
            let parts = a.parts().with_big_view(view).with_position(wave);
            a.set_layout(DeckSize::Full, parts);
            h.frame();
            h.frame();
            let a = &h.app.decks[0];
            let area = match wave {
                WaveAbove::Off => a.wave_drawn,
                _ => a.strip_rect(),
            };
            let at = area.expect("a big view").center();
            let of = |h: &Harness| match wave {
                WaveAbove::Off => zooms(h).0,
                _ => zooms(h).1,
            };
            let before = of(&h);
            wheel(&mut h, at, 7.0, egui::Modifiers::NONE);
            assert_eq!(of(&h), before, "{wave:?}, {view:?}: the wheel alone");
            wheel(&mut h, at, 7.0, egui::Modifiers::CTRL);
            let closer = of(&h);
            assert!(closer < before, "{wave:?}, {view:?}: in");
            wheel(&mut h, at, -7.0, egui::Modifiers::CTRL);
            assert!((of(&h) - before).abs() < 1e-6, "{wave:?}, {view:?}: out");
        }
    }
}

#[test]
fn the_zoom_buttons_zoom_in_every_place_of_the_big_view() {
    let mut h = themed("zoom-buttons");
    let ids = h.tracks(&["a"]);
    h.app.load_from_library(0, ids[0]);
    h.until("A loaded", |app| {
        app.decks[0].track_id().is_some() && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has A", |s| s.decks[0].loaded);
    let mut problems = Vec::new();
    for wave in WaveAbove::ALL {
        for view in [BigView::Waveform, BigView::StemLanes] {
            for place in StemPlace::ALL {
                let a = &mut h.app.decks[0];
                let parts = a.parts().with_big_view(view).with_stem_place(place);
                a.set_layout(DeckSize::Full, parts.with_position(wave));
                h.frame();
                h.frame();
                let texts = frame_with_texts(&mut h);
                let a = &h.app.decks[0];
                let area = match wave {
                    WaveAbove::Off => a.wave_drawn,
                    _ => a.strip_rect(),
                };
                let what = format!("{wave:?}, {view:?}, controls {place:?}");
                let Some(area) = area else {
                    problems.push(format!("{what}: no big view drawn"));
                    continue;
                };
                for (label, zoom_in) in [("−", false), ("+", true)] {
                    let Some(button) = texts
                        .iter()
                        .find(|(t, r)| t == label && area.contains(r.center()))
                        .map(|&(_, r)| r)
                    else {
                        problems.push(format!("{what}: {label} not drawn"));
                        continue;
                    };
                    let before = zooms(&h);
                    click(&mut h, button.center(), egui::PointerButton::Primary);
                    h.frame();
                    let after = zooms(&h);
                    // The deck's close-up, or the strips' zoom.
                    let (was, now) = if wave == WaveAbove::Off {
                        (before.0, after.0)
                    } else {
                        (before.1, after.1)
                    };
                    if (now < was) != zoom_in || (now - was).abs() < 1e-9 {
                        problems.push(format!("{what}: {label} took {was} to {now}"));
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_strips_above_the_decks_carry_one_pair_of_zoom_buttons() {
    let mut h = themed("zoom-one-pair");
    let ids = h.tracks(&["a", "b"]);
    for (deck, id) in ids.iter().enumerate() {
        h.app.load_from_library(deck, *id);
    }
    h.until("A and B loaded", |app| {
        (0..2).all(|d| app.decks[d].track_id().is_some() && !app.decks[d].is_busy())
    });
    for view in [BigView::Waveform, BigView::StemLanes] {
        for deck in &mut h.app.decks {
            let parts = deck
                .parts()
                .with_big_view(view)
                .with_position(WaveAbove::Big);
            deck.set_layout(DeckSize::Full, parts);
        }
        h.frame();
        h.frame();
        let texts = frame_with_texts(&mut h);
        let strips: Vec<egui::Rect> = h
            .app
            .decks
            .iter()
            .filter_map(crate::deck_view::DeckView::strip_rect)
            .collect();
        assert!(
            strips.len() >= 2,
            "{view:?}: the strips are drawn: {strips:?}"
        );
        for label in ["−", "+"] {
            let drawn = texts
                .iter()
                .filter(|(t, r)| t == label && strips.iter().any(|s| s.contains(r.center())))
                .count();
            assert_eq!(drawn, 1, "{view:?}: one {label} for all the strips");
        }
    }
}

#[test]
fn the_zoom_keys_zoom_through_the_keyboard() {
    let mut h = Harness::new("zoom-keys");
    h.frame();
    let start = zooms(&h);
    h.tap_key(egui::Key::Equals);
    h.frame();
    let zoomed_in = zooms(&h);
    assert!(zoomed_in.0 < start.0 && zoomed_in.1 < start.1, "= zooms in");
    h.tap_key(egui::Key::Minus);
    h.frame();
    assert_eq!(zooms(&h), start, "- zooms back out");
    h.tap_key(egui::Key::Plus);
    h.frame();
    assert_eq!(zooms(&h), zoomed_in, "+ zooms in");
    for deck in &h.app.decks {
        let shown = deck.zoom_of(ZoomKind::Deck);
        assert!((shown - zoomed_in.0).abs() < 1e-9, "every deck shows it");
    }
}
