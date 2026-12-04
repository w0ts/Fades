//! The FX row's right-click panel through the whole app: a right-click on
//! the FX row or on the app's bar opens it; it picks 2 or 4 FX units and
//! each unit's mode, which the units no longer carry a button for.

use eframe::egui::{self, Pos2, Rect, epaint::ClippedShape};
use fades_engine::FxMode;

use super::Harness;
use super::cues::{click, frame_with, text_at};
use super::layout::themed;

/// The mode buttons the units carried, as they were written on them.
const OLD_MODE_BUTTONS: [&str; 3] = ["GROUP", "SINGLE", "DRUM MACHINE"];

fn whole(h: &Harness) -> Rect {
    Rect::from_min_size(Pos2::ZERO, h.screen)
}

/// The widgets of the last frame that take clicks or drags.
fn controls(h: &Harness) -> Vec<Rect> {
    h.ctx.viewport(|v| {
        let rects = &v.prev_pass.widgets;
        rects
            .layer_ids()
            .flat_map(|layer| rects.get_layer(layer).copied().collect::<Vec<_>>())
            .filter(|w| w.sense.senses_click() || w.sense.senses_drag())
            .map(|w| w.interact_rect)
            .collect()
    })
}

/// A point of `area` that no control smaller than `area` covers: the
/// background of the band or row holding it.
fn empty_spot(h: &Harness, area: Rect) -> Pos2 {
    let controls: Vec<Rect> = controls(h)
        .into_iter()
        .filter(|r| !r.contains_rect(area))
        .collect();
    (0..40)
        .flat_map(|i| (0..8).map(move |j| (i, j)))
        .map(|(i, j)| {
            area.min
                + egui::vec2(
                    area.width() * i as f32 / 40.0,
                    area.height() * j as f32 / 8.0,
                )
        })
        .find(|p| controls.iter().all(|r| !r.contains(*p)))
        .expect("an empty spot")
}

/// Opens the panel with a right-click at `at`.
fn open_at(h: &mut Harness, at: Pos2) -> Vec<ClippedShape> {
    click(h, at, egui::PointerButton::Secondary);
    frame_with(h, Vec::new())
}

/// Opens the panel with a right-click on the FX row's right card, where
/// no control is.
fn open(h: &mut Harness) -> Vec<ClippedShape> {
    let card = h.app.fx.drawn[1].card.shrink(2.0);
    let at = empty_spot(h, card);
    open_at(h, at)
}

fn is_open(shapes: &[ClippedShape], h: &Harness) -> bool {
    !text_at(shapes, "4 FX units", whole(h)).is_empty()
}

/// Where each text `item` of the open panel is, left to right.
fn items(shapes: &[ClippedShape], h: &Harness, item: &str) -> Vec<Rect> {
    let mut found = text_at(shapes, item, whole(h));
    found.sort_by(|a, b| a.left().total_cmp(&b.left()));
    found
}

fn harness(name: &str) -> Harness {
    let mut h = themed(name);
    h.app.settings.show_fx = true;
    h.app.settings.fx_units = 2;
    for _ in 0..3 {
        h.frame();
    }
    h
}

#[test]
fn the_fx_units_carry_no_mode_button() {
    let mut h = harness("fx-menu-no-button");
    let shapes = frame_with(&mut h, Vec::new());
    for (side, name) in h.app.fx.drawn.into_iter().zip(["FX1", "FX2"]) {
        assert_eq!(text_at(&shapes, name, side.card).len(), 1, "{name} drawn");
        for text in OLD_MODE_BUTTONS {
            assert!(
                text_at(&shapes, text, side.card).is_empty(),
                "{text} on an FX unit"
            );
        }
    }
}

#[test]
fn a_right_click_on_the_fx_row_sets_a_unit_s_mode_and_the_fx_units() {
    let mut h = harness("fx-menu-row");
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "closed before the right-click");

    // FX 2's Single: the second of the two units' columns.
    let shapes = open(&mut h);
    assert!(is_open(&shapes, &h), "opens");
    let single = items(&shapes, &h, "Single");
    assert_eq!(single.len(), 2, "a column per unit");
    let two = items(&shapes, &h, "2 FX units")[0];
    assert!(two.max.x < single[0].min.x, "the units' columns after");
    click(&mut h, single[1].center(), egui::PointerButton::Primary);
    assert_eq!(h.app.fx.modes()[1], FxMode::Single);
    assert_eq!(h.app.fx.modes()[0], FxMode::Group, "FX 1 keeps its mode");
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "a choice closes the panel");

    // Back to Group, lit where it was picked.
    let shapes = open(&mut h);
    let group = items(&shapes, &h, "Group");
    click(&mut h, group[1].center(), egui::PointerButton::Primary);
    assert_eq!(h.app.fx.modes()[1], FxMode::Group);

    // 4 FX units: a column for each of the four.
    let shapes = open(&mut h);
    let four = items(&shapes, &h, "4 FX units")[0];
    click(&mut h, four.center(), egui::PointerButton::Primary);
    assert_eq!(h.app.settings.fx_units, 4);
    for _ in 0..3 {
        h.frame();
    }
    let shapes = open(&mut h);
    assert_eq!(items(&shapes, &h, "Single").len(), 4, "a column per unit");
}

#[test]
fn a_right_click_on_the_app_s_bar_opens_the_same_panel() {
    let mut h = harness("fx-menu-bar");
    let band = Rect::from_min_size(Pos2::ZERO, egui::vec2(h.screen.x, 40.0));
    let grab = controls(&h)
        .into_iter()
        .find(|r| r.width() > h.screen.x * 0.9 && band.contains_rect(*r))
        .expect("the bar's grab band");
    let at = empty_spot(&h, grab.shrink(1.0));
    let shapes = open_at(&mut h, at);
    assert!(is_open(&shapes, &h), "opens from the bar");
    assert_eq!(items(&shapes, &h, "Single").len(), 2);
}
