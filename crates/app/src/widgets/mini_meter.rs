//! A small level meter: thin solid bars rising from the bottom, green then
//! yellow then red at the mixer meters' places and on their dB scale. For
//! places too small for the segmented meter (an input list's entries, a
//! button).

use eframe::egui::{Painter, Rect, Response, Sense, Ui, pos2, vec2};

use crate::live_input::analyser::meter_fraction;
use crate::theme::{self, Theme};

/// One bar's width and the gap between bars, in points.
pub const BAR: f32 = 2.0;
pub const GAP: f32 = 1.0;
/// Where the yellow and the red start, as shares of the height: the
/// segmented meter's places.
const YELLOW: f32 = 0.8;
const RED: f32 = 15.0 / 16.0;
/// How bright the unlit part of a bar is.
const UNLIT: f32 = 0.12;

/// The width of `bars` bars side by side.
pub fn width(bars: usize) -> f32 {
    if bars == 0 {
        0.0
    } else {
        (BAR + GAP) * bars as f32 - GAP
    }
}

/// The lit share of each colour (green, yellow, red) of a bar showing
/// `fraction` of its height: `(from, to)` from the bottom, empty when
/// `from == to`.
pub fn lit_spans(fraction: f32) -> [(f32, f32); 3] {
    let f = fraction.clamp(0.0, 1.0);
    [
        (0.0, f.min(YELLOW)),
        (YELLOW, f.clamp(YELLOW, RED)),
        (RED, f.max(RED)),
    ]
}

/// A small meter, one thin bar per level (linear, 1 is full scale),
/// `height` points tall.
pub fn mini_meter(ui: &mut Ui, levels: &[f32], height: f32) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(width(levels.len()), height), Sense::hover());
    paint(ui.painter(), rect, levels, &theme::get(ui.ctx()));
    response
}

/// Paints the small meter's bars into `rect`, from its left edge.
pub fn paint(painter: &Painter, rect: Rect, levels: &[f32], t: &Theme) {
    let h = rect.height();
    for (i, &level) in levels.iter().enumerate() {
        let x0 = rect.left() + (BAR + GAP) * i as f32;
        let bar = Rect::from_min_max(pos2(x0, rect.top()), pos2(x0 + BAR, rect.bottom()));
        painter.rect_filled(bar, 0.0, t.meter[0].gamma_multiply(UNLIT));
        for ((from, to), colour) in lit_spans(meter_fraction(level)).into_iter().zip(t.meter) {
            if to > from {
                let piece = Rect::from_min_max(
                    pos2(bar.left(), rect.bottom() - to * h),
                    pos2(bar.right(), rect.bottom() - from * h),
                );
                painter.rect_filled(piece, 0.0, colour);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_lights_green_then_yellow_then_red() {
        assert_eq!(lit_spans(0.5), [(0.0, 0.5), (0.8, 0.8), (RED, RED)]);
        assert_eq!(lit_spans(0.9), [(0.0, 0.8), (0.8, 0.9), (RED, RED)]);
        assert_eq!(lit_spans(1.0), [(0.0, 0.8), (0.8, RED), (RED, 1.0)]);
        assert_eq!(lit_spans(-1.0), [(0.0, 0.0), (0.8, 0.8), (RED, RED)]);
    }

    #[test]
    fn bars_sit_side_by_side_one_point_apart() {
        assert_eq!(width(0), 0.0);
        assert_eq!(width(1), BAR);
        assert_eq!(width(2), 2.0 * BAR + GAP);
    }
}
