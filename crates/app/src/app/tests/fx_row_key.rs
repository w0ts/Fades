//! The FX row's show/hide action (comma on the stock keyboard): the same
//! switch as the mixer panel's "FX row", so the row goes and comes back
//! and the setting is kept.

use eframe::egui::{self, Rect};
use fades_control::{Action, Input, MappingSet};

use super::Harness;

/// Whether the FX row was drawn in the next frame.
fn row_drawn(h: &mut Harness) -> bool {
    h.app.fx.drawn_units = [Rect::NOTHING; fades_engine::FX_UNITS];
    h.frame();
    h.app.fx.drawn_units[0].is_positive()
}

#[test]
fn the_action_turns_the_fx_row_over() {
    let mut h = Harness::new("fx-row-action");
    h.app.settings.show_fx = true;
    assert!(row_drawn(&mut h), "shown to start with");
    h.press(Action::FxRowToggle);
    assert!(!h.app.settings.show_fx);
    assert!(!row_drawn(&mut h), "hidden");
    h.press(Action::FxRowToggle);
    assert!(h.app.settings.show_fx);
    assert!(row_drawn(&mut h), "shown again");
}

#[test]
fn comma_shows_and_hides_the_fx_row() {
    let mut h = Harness::new("fx-row-comma");
    assert!(
        MappingSet::default_keyboard()
            .iter()
            .any(|m| m.input == Input::Key(",".into()) && m.action == Action::FxRowToggle),
        "comma is mapped"
    );
    h.app.settings.show_fx = true;
    let set = MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    };
    h.app.controls = Some(crate::controls::Controls::detached_with(set));
    h.frame();
    h.tap_key(egui::Key::Comma);
    assert!(!h.app.settings.show_fx, "one press hides it");
    assert!(!row_drawn(&mut h));
    h.tap_key(egui::Key::Comma);
    assert!(h.app.settings.show_fx, "the next shows it");
    assert!(row_drawn(&mut h));
}
