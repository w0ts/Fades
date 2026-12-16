//! The app's bar while the app covers a screen with a camera housing: in
//! the strip beside the housing when its groups fit there, nothing under
//! the housing; under the strip when they do not.

use super::Harness;
use crate::app::notch::Notch;
use eframe::egui;

/// A 16-inch laptop's built-in screen, as the system reports it.
fn sixteen_inch() -> Notch {
    Notch::of_screen(1728.0, (771.5, 771.5), 32.0).expect("a housing")
}

/// A screen 1200 points wide with a housing as wide as the 16-inch one's:
/// too narrow for the bar's groups beside it.
fn narrow() -> Notch {
    Notch::of_screen(1200.0, (507.5, 507.5), 32.0).expect("a housing")
}

/// The bar with one row and its room above and below.
fn bar_height() -> f32 {
    crate::app::bar_rows::ROW + 2.0 * f32::from(crate::app::bar_rows::MARGIN)
}

/// The app in a window `width` wide, covering the screen with `notch` if
/// any, every optional control of the bar shown: the harness and the
/// controls that start above `bottom`.
fn shown(width: f32, notch: Option<Notch>, bottom: f32) -> (Harness, Vec<egui::Rect>) {
    let mut h = super::layout::themed("notch-bar");
    h.screen = egui::vec2(width, 1117.0);
    h.app.settings.clock_source_link = true;
    h.app.settings.midi_clock_send = true;
    if let Some(notch) = notch {
        h.app.full_screen.cover_for_test(notch);
    }
    for _ in 0..4 {
        h.frame();
    }
    let controls = h.ctx.viewport(|v| {
        let rects = &v.prev_pass.widgets;
        rects
            .layer_ids()
            .flat_map(|layer| rects.get_layer(layer).copied().collect::<Vec<_>>())
            .filter(|w| w.rect.top() < bottom && w.rect.width() < width * 0.9)
            .filter(|w| w.sense.senses_click() || w.sense.senses_drag())
            .map(|w| w.rect)
            .collect()
    });
    (h, controls)
}

/// The app covering a screen `width` wide with `notch`: the harness and the
/// controls that start in the strip beside the housing.
fn covering(width: f32, notch: Notch) -> (Harness, Vec<egui::Rect>) {
    shown(width, Some(notch), notch.height)
}

#[test]
fn the_bar_takes_the_strip_beside_the_housing_with_nothing_under_it() {
    let notch = sixteen_inch();
    let (h, controls) = covering(1728.0, notch);
    assert_eq!(h.app.bar_rows, 1);
    assert!(controls.len() >= 12, "the bar's controls: {controls:?}");
    let under: Vec<_> = controls
        .iter()
        .filter(|r| r.right() > notch.left && r.left() < notch.right)
        .collect();
    assert!(under.is_empty(), "under the housing: {under:?}");
    assert!(
        controls.iter().any(|r| r.right() <= notch.left),
        "none left"
    );
    assert!(
        controls.iter().any(|r| r.left() >= notch.right),
        "none right"
    );
    for r in &controls {
        assert!(
            r.bottom() <= notch.height + 0.5,
            "{r:?} below the {} point strip, decks at {}",
            notch.height,
            h.app.decks_top
        );
        assert!(
            (r.center().y - notch.height / 2.0).abs() <= 0.5,
            "{r:?} off the strip's centre line"
        );
    }
    // What is under the bar moves up by the bar's height: it starts at
    // the strip's foot as it does at the bar's foot in a window.
    let (windowed, _) = shown(1728.0, None, 0.0);
    assert!(
        (h.app.decks_top - notch.height - (windowed.app.decks_top - bar_height())).abs() < 0.5,
        "the decks start at {} under a {} point strip, at {} under a {} point bar",
        h.app.decks_top,
        notch.height,
        windowed.app.decks_top,
        bar_height()
    );
}

#[test]
fn the_main_knob_goes_right_of_the_housing() {
    let notch = sixteen_inch();
    let (h, _) = covering(1728.0, notch);
    let knob = egui::vec2(crate::toolkit::knob::width(20.0), 22.0);
    let knobs: Vec<egui::Rect> = h.ctx.viewport(|v| {
        let rects = &v.prev_pass.widgets;
        rects
            .layer_ids()
            .flat_map(|layer| rects.get_layer(layer).copied().collect::<Vec<_>>())
            .filter(|w| w.sense.senses_drag() && (w.rect.size() - knob).length() < 0.5)
            .map(|w| w.rect)
            .collect()
    });
    assert_eq!(knobs.len(), 1, "the main knob: {knobs:?}");
    assert!(knobs[0].left() >= notch.right, "{knobs:?}");
}

#[test]
fn a_bar_too_wide_for_the_strip_goes_under_it() {
    let notch = narrow();
    // With every control shown (SET always is) the bar wraps to two rows
    // at this width: take the controls of both.
    let two_rows = crate::app::bar_rows::height(2) + 2.0 * f32::from(crate::app::bar_rows::MARGIN);
    let (h, controls) = shown(1200.0, Some(notch), notch.height + two_rows);
    let widths = h.app.bar_widths;
    assert!(controls.len() >= 12, "the bar's controls: {controls:?}");
    for r in &controls {
        assert!(r.top() >= notch.height, "{r:?} in the strip, {widths:?}");
    }
}
