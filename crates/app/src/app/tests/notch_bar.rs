//! The app's bar in full screen on a screen with a camera housing: in the
//! strip beside it when its groups fit there, nothing under the housing,
//! and the decks in the row it leaves; in the window when they do not.

use super::Harness;
use crate::app::notch::Notch;
use eframe::egui;

/// A 16-inch laptop's built-in screen, as the system reports it, with the
/// strip a window in full screen leaves above it.
fn sixteen_inch() -> Notch {
    Notch::of_screen(1728.0, (771.5, 771.5), 33.0).expect("a housing")
}

/// The app in a window `width` wide, in full screen beside `notch` if any,
/// every optional control of the bar shown.
fn shown(width: f32, notch: Option<Notch>) -> Harness {
    let mut h = super::layout::themed("notch-bar");
    h.screen = egui::vec2(width, 1084.0);
    h.app.settings.clock_source_link = true;
    h.app.settings.midi_clock_send = true;
    if let Some(notch) = notch {
        h.app.full_screen.strip_for_test(notch);
    }
    for _ in 0..4 {
        h.frame();
    }
    h
}

/// The controls the bar draws in a strip window of its own.
fn in_strip(h: &mut Harness, width: f32, notch: Notch) -> Vec<egui::Rect> {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::theme::fonts());
    crate::theme::apply(&ctx);
    let state = h.app.engine_state();
    for _ in 0..3 {
        let size = egui::vec2(width, notch.height);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..egui::RawInput::default()
        };
        let app = &mut h.app;
        let mut output = ctx.run_ui(input, |ui| {
            let around = app.around_camera(ui, notch, width).expect("it fits");
            app.strip_contents(ui, &state, around);
        });
        output.textures_delta.clear();
    }
    ctx.viewport(|v| {
        let rects = &v.prev_pass.widgets;
        rects
            .layer_ids()
            .flat_map(|layer| rects.get_layer(layer).copied().collect::<Vec<_>>())
            .filter(|w| w.rect.width() < width * 0.9)
            .filter(|w| w.sense.senses_click() || w.sense.senses_drag())
            .map(|w| w.rect)
            .collect()
    })
}

#[test]
fn the_bar_takes_the_strip_with_nothing_under_the_camera() {
    let notch = sixteen_inch();
    let mut h = shown(1728.0, Some(notch));
    let controls = in_strip(&mut h, 1728.0, notch);
    assert!(controls.len() >= 12, "the bar's controls: {controls:?}");
    for r in &controls {
        assert!(
            r.right() <= notch.left || r.left() >= notch.right,
            "{r:?} under the camera"
        );
        assert!(
            (r.center().y - notch.height / 2.0).abs() <= 0.5,
            "{r:?} off the strip's centre line"
        );
    }
    assert!(
        controls.iter().any(|r| r.right() <= notch.left),
        "none left"
    );
    assert!(
        controls.iter().any(|r| r.left() >= notch.right),
        "none right"
    );
}

#[test]
fn the_decks_take_the_row_the_bar_leaves() {
    let strip = shown(1728.0, Some(sixteen_inch()));
    let windowed = shown(1728.0, None);
    let bar = crate::app::bar_rows::ROW + 2.0 * f32::from(crate::app::bar_rows::MARGIN);
    let moved = windowed.app.decks_top - strip.app.decks_top;
    assert!((moved - bar).abs() < 1.5, "the decks move up by {moved}");
}

#[test]
fn a_bar_too_wide_for_the_strip_stays_in_the_window() {
    // As wide a housing on a screen 1200 points wide.
    let notch = Notch::of_screen(1200.0, (507.5, 507.5), 33.0);
    let full = shown(1200.0, Some(notch.expect("a housing")));
    let windowed = shown(1200.0, None);
    assert_eq!(full.app.decks_top, windowed.app.decks_top);
}
