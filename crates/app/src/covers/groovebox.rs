//! An Overbridge deck's cover: a groovebox drawn in the deck's colour, a
//! box with a small screen, two knobs and a row of eight pads, its cable
//! plugged in at the top. Every part is a share of the cover's side, so
//! it draws at any size.

use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};

/// The pads lit, as steps of a pattern.
const LIT: [bool; 8] = [true, false, false, true, true, false, true, false];

/// Where each part of the drawing goes in a cover `rect`.
#[derive(Debug, Clone, PartialEq)]
struct Parts {
    body: Rect,
    screen: Rect,
    /// The trace on the screen, left to right.
    trace: Vec<Pos2>,
    knobs: [Pos2; 2],
    knob_radius: f32,
    pads: [Rect; 8],
    /// The cable, from the box's top up to the plug.
    cable: [Pos2; 2],
    plug: Rect,
    line: f32,
}

/// The point at shares `(x, y)` of the square `rect`.
fn at(rect: Rect, x: f32, y: f32) -> Pos2 {
    rect.min + vec2(x, y) * rect.width().min(rect.height())
}

fn span(rect: Rect, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) -> Rect {
    Rect::from_min_max(at(rect, x0, y0), at(rect, x1, y1))
}

fn parts(rect: Rect) -> Parts {
    let side = rect.width().min(rect.height());
    let screen = span(rect, (0.22, 0.38), (0.52, 0.53));
    let trace = [0.5, 0.25, 0.7, 0.35, 0.6, 0.45, 0.5]
        .iter()
        .enumerate()
        .map(|(i, &y)| {
            let x = 0.1 + 0.8 * i as f32 / 6.0;
            pos2(
                screen.left() + x * screen.width(),
                screen.top() + y * screen.height(),
            )
        })
        .collect();
    let (left, right, gap) = (0.2_f32, 0.8_f32, 0.02_f32);
    let pad = (right - left - 7.0 * gap) / 8.0;
    let pads = std::array::from_fn(|i| {
        let x = left + i as f32 * (pad + gap);
        span(rect, (x, 0.61), (x + pad, 0.61 + pad))
    });
    Parts {
        body: span(rect, (0.14, 0.3), (0.86, 0.78)),
        screen,
        trace,
        knobs: [at(rect, 0.63, 0.455), at(rect, 0.76, 0.455)],
        knob_radius: 0.05 * side,
        pads,
        cable: [at(rect, 0.72, 0.3), at(rect, 0.72, 0.19)],
        plug: span(rect, (0.68, 0.1), (0.76, 0.19)),
        line: (0.028 * side).max(1.0),
    }
}

/// Paints the groovebox in `rect` on the cover's wash, in `ink`.
pub fn paint(painter: &Painter, rect: Rect, ink: Color32) {
    let p = parts(rect);
    let stroke = Stroke::new(p.line, ink);
    let round = 1.5 * p.line;
    let inside = eframe::egui::StrokeKind::Inside;
    painter.rect_stroke(p.body, round, stroke, inside);
    painter.rect_filled(p.screen, p.line * 0.5, ink.gamma_multiply(0.25));
    painter.rect_stroke(p.screen, p.line * 0.5, stroke, inside);
    painter.line(p.trace, Stroke::new(p.line * 0.7, ink));
    for knob in p.knobs {
        painter.circle_stroke(knob, p.knob_radius, stroke);
        let tick = knob + vec2(0.5, -0.85) * p.knob_radius;
        painter.line_segment([knob, tick], stroke);
    }
    for (pad, lit) in p.pads.iter().zip(LIT) {
        if lit {
            painter.rect_filled(*pad, p.line * 0.5, ink);
        } else {
            painter.rect_stroke(*pad, p.line * 0.5, Stroke::new(p.line * 0.7, ink), inside);
        }
    }
    painter.line_segment(p.cable, stroke);
    painter.rect_filled(p.plug, p.line * 0.5, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_groovebox_s_parts_sit_inside_the_box_and_the_cover() {
        let cover = Rect::from_min_size(pos2(10.0, 20.0), vec2(58.0, 58.0));
        let p = parts(cover);
        assert!(cover.contains_rect(p.body));
        assert!(cover.contains_rect(p.plug));
        assert!(p.body.contains_rect(p.screen));
        for pad in p.pads {
            assert!(p.body.contains_rect(pad), "{pad:?}");
            assert!(!pad.intersects(p.screen));
        }
        for pair in p.pads.windows(2) {
            assert!(pair[0].right() < pair[1].left(), "pads apart");
        }
        for knob in p.knobs {
            let ring = Rect::from_center_size(knob, vec2(2.0, 2.0) * p.knob_radius);
            assert!(p.body.contains_rect(ring));
            assert!(!ring.intersects(p.screen));
        }
        assert!(p.trace.iter().all(|t| p.screen.contains(*t)));
        assert_eq!(p.cable[0].y, p.body.top(), "the cable leaves the box's top");
        assert!(
            (p.cable[1].y - p.plug.bottom()).abs() < 1e-3,
            "into the plug"
        );
    }

    #[test]
    fn the_groovebox_scales_with_the_cover() {
        let small = parts(Rect::from_min_size(Pos2::ZERO, vec2(24.0, 24.0)));
        let big = parts(Rect::from_min_size(Pos2::ZERO, vec2(96.0, 96.0)));
        assert!((big.body.width() - 4.0 * small.body.width()).abs() < 1e-3);
        assert!(small.line >= 1.0, "a line stays visible");
    }
}
