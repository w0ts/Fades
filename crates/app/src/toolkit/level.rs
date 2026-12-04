//! A thin level control: a slot filled in a colour up to the value, with a
//! line across at the value. Vertical (stem faders in the mixer) or
//! horizontal (stem lanes in the deck). Drag to change, double-click for
//! the default.

use std::ops::RangeInclusive;

use eframe::egui::{Color32, Rect, Response, Sense, Stroke, Ui, Vec2, Widget, pos2};

use super::{drag, palette};

const RANGE: RangeInclusive<f32> = 0.0..=1.0;

pub struct Level<'a> {
    value: &'a mut f32,
    default: f32,
    colour: Color32,
    size: Vec2,
    horizontal: bool,
}

impl<'a> Level<'a> {
    /// A vertical level of `size`, from 0 to 1.
    pub fn new(value: &'a mut f32, default: f32, colour: Color32, size: Vec2) -> Self {
        Self {
            value,
            default,
            colour,
            size,
            horizontal: false,
        }
    }

    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }
}

/// The part of `slot` filled for `fraction`, from the bottom or the left.
pub fn filled(slot: Rect, fraction: f32, horizontal: bool) -> Rect {
    let f = fraction.clamp(0.0, 1.0);
    if horizontal {
        Rect::from_min_max(
            slot.min,
            pos2(slot.left() + slot.width() * f, slot.bottom()),
        )
    } else {
        Rect::from_min_max(
            pos2(slot.left(), slot.bottom() - slot.height() * f),
            slot.max,
        )
    }
}

impl Widget for Level<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let p = palette();
        let (rect, mut response) = ui.allocate_exact_size(self.size, Sense::click_and_drag());
        let (span, axis) = if self.horizontal {
            (rect.width(), drag::Axis::Horizontal)
        } else {
            (rect.height(), drag::Axis::Vertical)
        };
        drag::interact(
            ui,
            &mut response,
            self.value,
            &RANGE,
            self.default,
            (span, axis),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, p.window);
        let fill = filled(rect, *self.value, self.horizontal);
        painter.rect_filled(fill, 2.0, self.colour.gamma_multiply(0.85));
        let line = if self.horizontal {
            [
                pos2(fill.right(), rect.top()),
                pos2(fill.right(), rect.bottom()),
            ]
        } else {
            [
                pos2(rect.left(), fill.top()),
                pos2(rect.right(), fill.top()),
            ]
        };
        painter.line_segment(line, Stroke::new(2.0, p.text));
        if response.dragged() || response.is_pointer_button_down_on() {
            super::value::show(ui, rect, &super::value::percent(*self.value, &RANGE));
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_from_the_bottom_or_the_left() {
        let slot = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 100.0));
        let up = filled(slot, 0.25, false);
        assert!((up.top() - 75.0).abs() < 1e-4 && (up.bottom() - 100.0).abs() < 1e-4);
        let across = filled(slot, 0.5, true);
        assert!((across.right() - 5.0).abs() < 1e-4 && across.left().abs() < 1e-4);
        assert!((filled(slot, 2.0, false).top()).abs() < 1e-4, "clamped");
    }
}
