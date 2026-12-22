//! An Overbridge deck's cover: the Elektron mark (the square mark alone,
//! never the word), drawn in the deck's colour. The mark is a slanted
//! frame with a wedge filling the top of its right side down to a step.
//! It is Elektron's trademark, shown only to say which box the deck plays
//! (AGENTS.md, NOTICE). Every point is a share of the mark's height, so it
//! draws at any size.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, vec2};

/// How far the top leans right over the bottom, per unit of height.
const LEAN: f32 = 0.205;
/// The width of each row of the frame, per unit of height.
const WIDTH: f32 = 1.205;
/// The frame's thickness: the bars' height and the sides' width.
const BAR: f32 = 0.11;
/// The wedge's step: its height from the top and its left end.
const STEP_Y: f32 = 0.67;
const STEP_X: f32 = 0.705;
/// The mark's width as a share of the cover's side.
const FILL: f32 = 0.72;

/// The mark's pieces in a cover `rect`: the frame's four bars and the
/// wedge, each a convex polygon listed clockwise.
#[derive(Debug, Clone, PartialEq)]
struct Pieces {
    bars: [[Pos2; 4]; 4],
    wedge: [Pos2; 3],
}

fn pieces(rect: Rect) -> Pieces {
    let side = rect.width().min(rect.height());
    let unit = FILL * side / (LEAN + WIDTH);
    let origin = rect.center() - vec2(LEAN + WIDTH, 1.0) * unit * 0.5;
    let at = |x: f32, y: f32| origin + vec2(x, y) * unit;
    let left = |y: f32| LEAN * (1.0 - y);
    let right = |y: f32| left(y) + WIDTH;
    let band = |top: f32, bottom: f32| {
        [
            at(left(top), top),
            at(right(top), top),
            at(right(bottom), bottom),
            at(left(bottom), bottom),
        ]
    };
    let (inner_top, inner_bottom) = (BAR, 1.0 - BAR);
    let side_bar = |x: &dyn Fn(f32) -> f32| {
        [
            at(x(inner_top), inner_top),
            at(x(inner_top) + BAR, inner_top),
            at(x(inner_bottom) + BAR, inner_bottom),
            at(x(inner_bottom), inner_bottom),
        ]
    };
    let inner_right = |y: f32| right(y) - BAR;
    Pieces {
        bars: [
            band(0.0, BAR),
            band(inner_bottom, 1.0),
            side_bar(&left),
            side_bar(&inner_right),
        ],
        wedge: [
            at(inner_right(inner_top), inner_top),
            at(inner_right(STEP_Y), STEP_Y),
            at(STEP_X, STEP_Y),
        ],
    }
}

/// Paints the mark in `rect` on the cover's wash, in `ink`.
pub fn paint(painter: &Painter, rect: Rect, ink: Color32) {
    let p = pieces(rect);
    for bar in p.bars {
        painter.add(Shape::convex_polygon(bar.to_vec(), ink, Stroke::NONE));
    }
    painter.add(Shape::convex_polygon(p.wedge.to_vec(), ink, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn all(p: &Pieces) -> Vec<Pos2> {
        p.bars.iter().flatten().chain(&p.wedge).copied().collect()
    }

    #[test]
    fn the_mark_sits_in_the_middle_of_the_cover() {
        let cover = Rect::from_min_size(pos2(10.0, 20.0), vec2(58.0, 58.0));
        let p = pieces(cover);
        let points = all(&p);
        assert!(points.iter().all(|q| cover.contains(*q)));
        let bounds = Rect::from_points(&points);
        assert!((bounds.center() - cover.center()).length() < 1e-3);
        assert!((bounds.width() - FILL * 58.0).abs() < 1e-3);
        assert!(bounds.width() > bounds.height(), "wider than tall");
    }

    #[test]
    fn the_frame_leans_right_and_the_wedge_hangs_from_its_top_right_corner() {
        let p = pieces(Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0)));
        let [top, bottom, left, right] = p.bars;
        assert!(top[0].x > bottom[3].x, "the top sits further right");
        assert_eq!(top[2], right[1], "the right side meets the top bar");
        assert_eq!(top[3], left[0], "the left side meets the top bar");
        assert_eq!(bottom[0], left[3]);
        assert_eq!(p.wedge[0], right[0], "the wedge starts at the inner corner");
        assert!(
            p.wedge[1].y > p.wedge[0].y && p.wedge[1].y < bottom[0].y,
            "the step is above the bottom bar"
        );
        assert_eq!(p.wedge[1].y, p.wedge[2].y, "the step is level");
        assert!(p.wedge[2].x > left[1].x, "it stops short of the left side");
    }

    #[test]
    fn the_mark_scales_with_the_cover() {
        let small = pieces(Rect::from_min_size(Pos2::ZERO, vec2(24.0, 24.0)));
        let big = pieces(Rect::from_min_size(Pos2::ZERO, vec2(96.0, 96.0)));
        for (s, b) in all(&small).into_iter().zip(all(&big)) {
            assert!((b - 4.0 * s).length() < 1e-3);
        }
    }
}
