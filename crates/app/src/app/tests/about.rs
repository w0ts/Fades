//! The About box opens from Preferences' button (and the macOS menu) and
//! closes with Esc.

use super::Harness;

#[test]
fn the_about_box_shows_and_closes_with_escape() {
    let mut h = Harness::new("about");
    h.app.about.open = true;
    h.ui_frame();
    assert!(h.app.about.open, "stays open while shown");
    h.tap_key(eframe::egui::Key::Escape);
    assert!(!h.app.about.open, "Esc closes it");
}
