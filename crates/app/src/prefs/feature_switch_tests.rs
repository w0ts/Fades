//! The feature switches at the top of the General page: they sit side by
//! side and wrap whole onto more lines, never letter by letter.

use eframe::egui::{self, RawInput, Rect, pos2, vec2};

use super::Settings;
use super::pages::{feature_switches, switch_rows};

/// The height the switches take in a window `width` wide.
fn height_at(width: f32) -> f32 {
    let ctx = egui::Context::default();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 2000.0))),
        ..RawInput::default()
    };
    let mut settings = Settings::default();
    let mut height = 0.0;
    let mut out = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            height = ui
                .scope(|ui| feature_switches(ui, &mut settings))
                .response
                .rect
                .height();
        });
    });
    out.textures_delta.clear();
    height
}

#[test]
fn the_switches_wrap_onto_a_few_lines_and_never_stack_letters() {
    let wide = height_at(2400.0);
    let narrow = height_at(520.0);
    assert!(
        narrow > wide,
        "a narrow window needs more lines: {wide} then {narrow}"
    );
    assert!(
        narrow < wide + 6.0 * 30.0,
        "a few lines more, not a column of letters: {wide} then {narrow}"
    );
}

#[test]
fn switches_fill_a_line_and_the_rest_go_to_the_next() {
    let widths = [100.0, 100.0, 100.0, 100.0, 100.0];
    let one = switch_rows(&widths, 1000.0, 10.0);
    assert_eq!((one.len(), one[0].clone()), (1, 0..5));
    // Three fit in 320 (100 + 10 + 100 + 10 + 100).
    assert_eq!(switch_rows(&widths, 320.0, 10.0), [0..3, 3..5]);
    assert_eq!(switch_rows(&widths, 210.0, 10.0), [0..2, 2..4, 4..5]);
}

#[test]
fn a_switch_wider_than_the_line_stands_alone_and_nothing_is_lost() {
    let widths = [50.0, 400.0, 50.0];
    assert_eq!(switch_rows(&widths, 300.0, 10.0), [0..1, 1..2, 2..3]);
    assert_eq!(switch_rows(&[], 300.0, 10.0).len(), 0);
}
