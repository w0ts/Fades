//! The mixer's right-click panel through the whole app: a right-click on
//! the mixer's card opens it, and its buttons change the settings
//! Preferences keeps, and with them the layout.

use eframe::egui::{self, Pos2, Rect, epaint::ClippedShape};

use super::Harness;
use super::cues::{click, frame_with, text_at};
use super::layout::themed;

const ITEMS: [&str; 4] = ["Crossfader", "FX row", "2 FX units", "4 FX units"];

/// Where `item` of the open panel is.
fn item(shapes: &[ClippedShape], h: &Harness, item: &str) -> Rect {
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let found = text_at(shapes, item, whole);
    assert_eq!(found.len(), 1, "{item}");
    found[0]
}

/// Opens the panel with a right-click on the card's margin, where no
/// control is.
fn open(h: &mut Harness) -> Vec<ClippedShape> {
    let card = h.app.drawn_rows[0].mixer.expect("the mixer was drawn").card;
    let background = card.left_top() + egui::vec2(4.0, 4.0);
    click(h, background, egui::PointerButton::Secondary);
    frame_with(h, Vec::new())
}

fn is_open(shapes: &[ClippedShape], h: &Harness) -> bool {
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    !text_at(shapes, "2 FX units", whole).is_empty()
}

#[test]
fn a_right_click_on_the_mixer_opens_its_layout_panel_and_hides_the_crossfader() {
    let mut h = themed("mixer-menu");
    h.app.settings.show_crossfader = true;
    h.app.settings.fx_units = 2;
    h.frame();
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "closed before the right-click");

    let shapes = open(&mut h);
    let [crossfader, fx_row, two, _] = ITEMS.map(|i| item(&shapes, &h, i));
    assert!(
        crossfader.max.x < two.min.x && fx_row.max.x < two.min.x,
        "columns side by side, the crossfader first"
    );

    // The crossfader switch: the setting, the layout, the panel stays.
    click(&mut h, crossfader.center(), egui::PointerButton::Primary);
    assert!(!h.app.settings.show_crossfader);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(is_open(&shapes, &h), "a switch keeps the panel open");
    let plan = h.app.layout_plan(h.screen.x);
    assert!(
        plan.rows.iter().all(|row| !row.mixer.crossfader),
        "no room for the crossfader"
    );
    click(&mut h, crossfader.center(), egui::PointerButton::Primary);
    assert!(h.app.settings.show_crossfader, "shown again");
    let plan = h.app.layout_plan(h.screen.x);
    assert!(plan.rows.last().is_some_and(|row| row.mixer.crossfader));
}

#[test]
fn the_panel_picks_the_fx_units_and_the_meters_headroom() {
    let mut h = themed("mixer-menu-units");
    h.app.settings.fx_units = 2;
    h.app.settings.headroom_on_meters = false;
    h.app.settings.headroom_db = -6.0;
    h.app.send_mixer_settings();
    h.frame();
    h.frame();

    // A choice: taken, and the panel closes.
    let shapes = open(&mut h);
    let four = item(&shapes, &h, "4 FX units");
    click(&mut h, four.center(), egui::PointerButton::Primary);
    assert_eq!(h.app.settings.fx_units, 4);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!is_open(&shapes, &h), "a choice closes the panel");
    assert_eq!(h.app.mixer.facts().fx_units, 4, "the strips follow");

    // The FX row switch: the setting, the panel stays.
    let shapes = open(&mut h);
    let fx_row = item(&shapes, &h, "FX row");
    let shown = h.app.settings.show_fx;
    click(&mut h, fx_row.center(), egui::PointerButton::Primary);
    assert_eq!(h.app.settings.show_fx, !shown);
}
