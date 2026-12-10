//! Learn mode's black and white: everything the frame painted so far loses
//! its colour, so the yellow of the mapped controls, drawn after, is the
//! only colour left.

use std::sync::Arc;

use eframe::egui::epaint::{ColorMode, PathStroke, Stroke, TextShape};
use eframe::egui::{self, Color32, LayerId, Shape};

/// `colour` in grey, as bright as it was (Rec. 709 weights), its alpha kept.
pub(crate) fn grey(colour: Color32) -> Color32 {
    let [red, green, blue, alpha] = colour.to_array();
    let light = 0.2126 * f32::from(red) + 0.7152 * f32::from(green) + 0.0722 * f32::from(blue);
    // Premultiplied: the weights add up to 1, so `light` never passes `alpha`.
    let light = light.round().clamp(0.0, f32::from(alpha)) as u8;
    Color32::from_rgba_premultiplied(light, light, light, alpha)
}

fn grey_stroke(s: &mut Stroke) {
    s.color = grey(s.color);
}

fn grey_path_stroke(s: &mut PathStroke) {
    if let ColorMode::Solid(c) = &mut s.color {
        *c = grey(*c);
    }
}

fn grey_text(t: &mut TextShape) {
    // The glyphs keep their colours in the laid-out text: one grey for the
    // whole text (its first section's), as nearly every label has one.
    let first = t
        .galley
        .job
        .sections
        .first()
        .map_or(t.fallback_color, |s| s.format.color);
    let shown = t.override_text_color.unwrap_or(first);
    t.override_text_color = Some(grey(shown));
    t.fallback_color = grey(t.fallback_color);
    grey_stroke(&mut t.underline);
}

/// `shape` without colour.
pub(crate) fn grey_shape(shape: &mut Shape) {
    match shape {
        Shape::Noop | Shape::Callback(_) => {}
        Shape::Vec(shapes) => shapes.iter_mut().for_each(grey_shape),
        Shape::Circle(c) => {
            c.fill = grey(c.fill);
            grey_stroke(&mut c.stroke);
        }
        Shape::Ellipse(e) => {
            e.fill = grey(e.fill);
            grey_stroke(&mut e.stroke);
        }
        Shape::LineSegment { stroke, .. } => grey_stroke(stroke),
        Shape::Path(p) => {
            p.fill = grey(p.fill);
            grey_path_stroke(&mut p.stroke);
        }
        Shape::Band(b) => {
            b.fill = grey(b.fill);
            grey_stroke(&mut b.stroke);
        }
        Shape::Rect(r) => {
            r.fill = grey(r.fill);
            grey_stroke(&mut r.stroke);
        }
        Shape::Text(t) => grey_text(t),
        Shape::Mesh(mesh) => {
            for v in &mut Arc::make_mut(mesh).vertices {
                v.color = grey(v.color);
            }
        }
        Shape::QuadraticBezier(q) => {
            q.fill = grey(q.fill);
            grey_path_stroke(&mut q.stroke);
        }
        Shape::CubicBezier(c) => {
            c.fill = grey(c.fill);
            grey_path_stroke(&mut c.stroke);
        }
    }
}

/// Takes the colour out of everything painted so far this frame: every
/// window and popup (the layers egui keeps in order) and the panels'
/// background layer.
pub(crate) fn grey_frame(ctx: &egui::Context) {
    let mut layers: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
    layers.push(LayerId::background());
    ctx.graphics_mut(|g| {
        for layer in layers {
            let Some(list) = g.get_mut(layer) else {
                continue;
            };
            for i in 0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |s| grey_shape(&mut s.shape));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Rect, vec2};

    use super::*;

    #[test]
    fn grey_keeps_the_brightness_and_the_alpha() {
        assert_eq!(grey(Color32::WHITE), Color32::WHITE);
        assert_eq!(grey(Color32::BLACK), Color32::BLACK);
        assert_eq!(grey(Color32::TRANSPARENT), Color32::TRANSPARENT);
        let blue = grey(Color32::from_rgb(0x2F, 0x7B, 0xFF));
        assert_eq!((blue.r(), blue.g()), (blue.g(), blue.b()), "no colour left");
        assert_eq!(blue.a(), 255);
        // Green looks brighter than blue of the same strength.
        assert!(grey(Color32::from_rgb(0, 200, 0)).r() > grey(Color32::from_rgb(0, 0, 200)).r());
        let faint = grey(Color32::from_rgba_premultiplied(40, 10, 0, 50));
        assert_eq!(faint.a(), 50);
        assert!(faint.r() <= 50);
    }

    #[test]
    fn every_kind_of_shape_loses_its_colour() {
        let red = Color32::from_rgb(220, 30, 30);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0));
        let mut shapes = Shape::Vec(vec![
            Shape::rect_filled(rect, 0.0, red),
            Shape::circle_stroke(Pos2::ZERO, 3.0, Stroke::new(1.0, red)),
            Shape::line_segment([Pos2::ZERO, Pos2::new(1.0, 1.0)], Stroke::new(1.0, red)),
            Shape::convex_polygon(
                vec![Pos2::ZERO, Pos2::new(5.0, 0.0), Pos2::new(0.0, 5.0)],
                red,
                Stroke::NONE,
            ),
        ]);
        grey_shape(&mut shapes);
        let Shape::Vec(list) = &shapes else {
            unreachable!()
        };
        let colours: Vec<Color32> = list
            .iter()
            .map(|s| match s {
                Shape::Rect(r) => r.fill,
                Shape::Circle(c) => c.stroke.color,
                Shape::LineSegment { stroke, .. } => stroke.color,
                Shape::Path(p) => p.fill,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(colours.iter().all(|&c| c == grey(red)), "{colours:?}");
    }
}
