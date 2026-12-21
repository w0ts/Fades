//! A small round mark for one crossing of a choice grid: a ring, filled
//! when it is the row's choice. One of several, like a radio button, at a
//! size that lets twenty of them stand in a row.

use eframe::egui::{FontId, Response, Role, Sense, Stroke, Ui, Widget, WidgetInfo, vec2};

use super::Type;
use super::ink::Ink;
use crate::theme;

/// The cell a dot stands in, and the ring's radius in it.
pub const CELL: f32 = 18.0;
const RADIUS: f32 = 5.5;
/// The fill inside a chosen ring.
const FILL: f32 = 3.5;

/// See the module. `name` (already translated) is what the dot is for:
/// read out by screen readers and shown on hover.
pub struct Dot<'a> {
    on: bool,
    name: &'a str,
}

impl<'a> Dot<'a> {
    pub fn new(on: bool, name: &'a str) -> Self {
        Self { on, name }
    }
}

/// A column's name over its dots: in a cell exactly as wide as a dot's,
/// centred on it.
pub fn column_label(ui: &mut Ui, text: &str) -> Response {
    let ink = Ink::Dim.color();
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(Type::MICRO), ink);
    let (rect, response) = ui.allocate_exact_size(vec2(CELL, galley.size().y), Sense::hover());
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, ink);
    response
}

impl Widget for Dot<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(vec2(CELL, CELL), Sense::click());
        let enabled = ui.is_enabled();
        response
            .widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, self.on, self.name));
        let ink = match (self.on, response.hovered() && enabled) {
            (true, _) => Ink::Accent,
            (false, true) => Ink::Text,
            (false, false) => Ink::Faint,
        }
        .color();
        let painter = ui.painter();
        let c = rect.center();
        painter.circle_stroke(c, RADIUS, Stroke::new(theme::BORDER * 1.5, ink));
        if self.on {
            painter.circle_filled(c, FILL, ink);
        }
        response.on_hover_text(self.name)
    }
}
