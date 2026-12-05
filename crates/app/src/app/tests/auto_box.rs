//! The box a click on Next's AUTO button opens, through the whole app: it
//! shows the modes with the new one ticked, a mode clicked in it is picked,
//! and Escape, a click elsewhere or its time running out close it.

use eframe::egui::{self, Pos2, Rect};

use super::Harness;
use super::cues::{click, frame_with, text_at};
use crate::automation::Mode;
use crate::browser::auto_button::SHOW_S;
use crate::i18n::tr;

const TITLE: &str = "Automation for the tracks loaded from Next";

fn screen(h: &Harness) -> Rect {
    Rect::from_min_size(Pos2::ZERO, h.screen)
}

/// Clicks AUTO; the box is open after it.
fn click_auto(h: &mut Harness) {
    let auto = h.app.browser.auto_button.rect().expect("AUTO was drawn");
    click(h, auto.center(), egui::PointerButton::Primary);
    h.frame();
    assert!(
        h.app.browser.auto_button.box_open(),
        "a click opens the box"
    );
}

#[test]
fn a_click_on_auto_moves_on_and_shows_the_modes_until_escape() {
    let mut h = Harness::new("auto-box");
    h.tracks(&["Alpha", "Beta"]);
    h.app.browser.open_matching();
    h.frame();
    h.frame();
    let start = h.app.settings.automation.mode;

    click_auto(&mut h);
    let next = start.next();
    assert_eq!(h.app.settings.automation.mode, next);
    let shapes = frame_with(&mut h, Vec::new());
    let all = screen(&h);
    assert!(!text_at(&shapes, tr(TITLE), all).is_empty(), "the box");
    for mode in Mode::ALL {
        assert!(
            !text_at(&shapes, tr(mode.name()), all).is_empty(),
            "{mode:?}"
        );
    }
    assert_eq!(text_at(&shapes, "✓", all).len(), 1, "one mode ticked");

    h.tap_key(egui::Key::Escape);
    assert!(!h.app.browser.auto_button.box_open(), "Escape closes it");
    assert_eq!(h.app.settings.automation.mode, next, "and keeps the mode");
}

#[test]
fn a_mode_clicked_in_the_box_is_picked_and_the_box_closes() {
    let mut h = Harness::new("auto-box-pick");
    h.tracks(&["Alpha", "Beta"]);
    h.app.browser.open_matching();
    h.frame();
    h.frame();
    click_auto(&mut h);
    let shapes = frame_with(&mut h, Vec::new());
    let auto_dj = text_at(&shapes, tr(Mode::AutoDj.name()), screen(&h));
    let auto_dj = auto_dj.first().expect("Auto DJ in the box");
    click(&mut h, auto_dj.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(h.app.settings.automation.mode, Mode::AutoDj);
    assert!(!h.app.browser.auto_button.box_open());
}

#[test]
fn a_click_elsewhere_or_its_time_running_out_closes_the_box() {
    let mut h = Harness::new("auto-box-close");
    h.tracks(&["Alpha", "Beta"]);
    h.app.browser.open_matching();
    h.frame();
    h.frame();
    click_auto(&mut h);
    let far = Pos2::new(h.screen.x - 5.0, h.screen.y - 5.0);
    click(&mut h, far, egui::PointerButton::Primary);
    assert!(!h.app.browser.auto_button.box_open(), "a click elsewhere");

    click_auto(&mut h);
    // egui moves its clock on by a 60th of a second a frame here: 120
    // frames are 2 s.
    const { assert!(SHOW_S < 2.0) };
    for _ in 0..120 {
        h.frame();
    }
    assert!(!h.app.browser.auto_button.box_open(), "its time ran out");
}
