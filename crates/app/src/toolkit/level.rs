//! A thin level control: a slot filled in a colour up to the value, with a
//! line across at the value. Vertical (stem faders in the mixer) or
//! horizontal (stem lanes in the deck). Drag to change, double-click for
//! the default.

use std::ops::RangeInclusive;

use eframe::egui::{Color32, Rect, Response, Sense, Stroke, Ui, Vec2, Widget, pos2, vec2};

use super::{drag, palette};

const RANGE: RangeInclusive<f32> = 0.0..=1.0;

/// How strong the colour of the filled part is, and of what a meter in it
/// leaves unlit.
const LIT: f32 = 0.85;
pub(super) const UNLIT: f32 = 0.35;

pub struct Level<'a> {
    value: &'a mut f32,
    default: f32,
    colour: Color32,
    size: Vec2,
    horizontal: bool,
    /// The height to react over, when taller than the drawn slot.
    hit_height: f32,
    /// How much of the filled part is lit, as a meter; all of it when none.
    meter: Option<f32>,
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
            hit_height: 0.0,
            meter: None,
        }
    }

    /// The filled part doubles as a meter: dim, and lit up to `share` of it
    /// (0 to 1), so a full meter reaches the value.
    pub fn meter(mut self, share: Option<f32>) -> Self {
        self.meter = share;
        self
    }

    /// Reacts over `height` (centred on the slot) when that is taller than
    /// the slot: a thin line stays easy to hit. What is drawn is the same.
    pub fn hit_height(mut self, height: f32) -> Self {
        self.hit_height = height;
        self
    }

    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }
}

/// The rect a level reacts over: `slot` as wide, `hit_height` tall (never
/// less than the slot's own height), centred on it.
pub fn hit_rect(slot: Rect, hit_height: f32) -> Rect {
    Rect::from_center_size(
        slot.center(),
        vec2(slot.width(), slot.height().max(hit_height)),
    )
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
        let area = hit_rect(
            Rect::from_min_size(pos2(0.0, 0.0), self.size),
            self.hit_height,
        )
        .size();
        let (hit, mut response) = ui.allocate_exact_size(area, Sense::click_and_drag());
        let rect = Rect::from_center_size(hit.center(), self.size);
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
        let lit = self.colour.gamma_multiply(LIT);
        match self.meter {
            Some(share) => {
                painter.rect_filled(fill, 2.0, self.colour.gamma_multiply(UNLIT));
                painter.rect_filled(filled(fill, share, self.horizontal), 2.0, lit);
            }
            None => {
                painter.rect_filled(fill, 2.0, lit);
            }
        }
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
    fn the_hit_area_is_as_tall_as_asked_and_centred_on_the_slot() {
        let slot = Rect::from_min_max(pos2(0.0, 10.0), pos2(50.0, 16.0));
        let hit = hit_rect(slot, 18.0);
        assert!((hit.height() - 18.0).abs() < 1e-4 && (hit.width() - 50.0).abs() < 1e-4);
        assert!((hit.center() - slot.center()).length() < 1e-4);
        assert!(
            (hit_rect(slot, 2.0).height() - 6.0).abs() < 1e-4,
            "never less"
        );
    }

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
