//! The text blocks of a page, one of each: [`note`] (a dim line under or
//! beside a control), [`hint`] (a small, wrapped explanation), [`caption`]
//! (a faint label over a group), [`heading`] and [`section_title`] (the
//! blue titles), [`chip`] (a short tag), [`share_bar`] (a share of a total).
//! Colours come from `toolkit::ink`, sizes from `toolkit::Type`; views do not
//! write the `RichText::new(..).weak()` idiom (the `ui_scan` test counts it).

use eframe::egui::{Color32, Label, Response, Sense, Stroke, Ui, Vec2, vec2};

use super::ink::{Ink, rich};
use super::{Space, Type};
use crate::theme;
use crate::widgets::hud_label;

/// A dim line of text: a state, a reason, what a control does.
pub fn note(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(rich(text, Ink::Dim))
}

/// A small dim explanation that wraps to the room it has.
pub fn hint(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.add(Label::new(rich(text, Ink::Dim).size(Type::SMALL)).wrap())
}

/// A [`hint`] set in from the left edge by `indent`.
pub fn hint_indented(ui: &mut Ui, indent: f32, text: impl Into<String>) {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        hint(ui, text);
    });
}

/// A faint label over a group of controls. `text` is already translated.
pub fn caption(ui: &mut Ui, text: &str) {
    hud_label(ui, text, Type::SMALL, Ink::Faint.color());
}

/// A section's title in a page: larger, spaced out and in the mode blue,
/// with a blue line under it, so the sections stand apart. `text` is
/// already translated.
pub fn section_title(ui: &mut Ui, text: &str) -> Response {
    let t = theme::get(ui.ctx());
    let response = hud_label(ui, text, Type::BODY, Ink::Accent.color());
    let y = response.rect.bottom() + Space::XS;
    let x = response.rect.left()..=ui.max_rect().right();
    ui.painter()
        .hline(x, y, Stroke::new(1.0, t.accent.gamma_multiply(0.5)));
    ui.add_space(Space::S);
    response
}

/// A heading inside a section: in the mode blue, a step softer than a
/// section's title. `text` is already translated.
pub fn heading(ui: &mut Ui, text: &str) -> Response {
    hud_label(ui, text, Type::CAPTION, Ink::Accent.color())
}

/// A short tag: `colour` at 16 % over the background, no outline. `text`
/// is already translated.
pub fn chip(ui: &mut Ui, text: &str, colour: Color32) {
    let p = super::palette();
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), super::sans(Type::CAPTION), p.text);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(10.0, 4.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, colour.gamma_multiply(0.16));
    ui.painter()
        .galley(rect.min + vec2(5.0, 2.0), galley, p.text);
}

/// A bar of `size` filled to `share` (0 to 1) in `colour`, on the well.
pub fn share_bar(ui: &mut Ui, size: Vec2, share: f32, colour: Color32) -> Response {
    let t = theme::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 1.0, t.well);
    let mut filled = rect;
    filled.set_width(rect.width() * share.clamp(0.0, 1.0));
    ui.painter().rect_filled(filled, 1.0, colour);
    response
}
