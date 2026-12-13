//! A waveform's columns as one mesh of plain rectangles. Drawn as line
//! segments, each column cost the graphics processor eight vertices and
//! thirty indices (the line and its anti-aliased edges); a rectangle on the
//! pixels the line fills costs four and six, and fills the same pixels
//! wherever a point is a whole number of pixels (only on a screen zoomed to
//! a fraction of a pixel do the line's half-lit edge pixels go).

use eframe::egui::emath::GuiRounding;
use eframe::egui::{Color32, Mesh, Painter, Rect, Shape, pos2};

/// The width of a waveform's column, in points.
const WIDTH: f32 = 1.0;

/// Where a stroke `width` points wide puts its centre: on a pixel's centre
/// when it is an odd number of pixels wide, on the edge between two when
/// even (as egui does).
fn stroke_centre(at: f32, width: f32, ppp: f32) -> f32 {
    let odd = width <= 1.0 / ppp || (ppp * width * 0.5 + 0.25).fract() > 0.5;
    if odd {
        at.round_to_pixel_center(ppp)
    } else {
        at.round_to_pixels(ppp)
    }
}

/// The pixels a vertical line `width` points wide at `x`, from `y0` to
/// `y1`, fills as egui draws it at `pixels_per_point`: its centre moved
/// onto the pixels and its ends, a quarter pixel in, to pixel centres;
/// then edged with a pixel of colour fading to nothing by the next pixel
/// centre, so it fills whole the pixels between its ends. Returned as the
/// rectangle on pixel edges around them; `None` when it fills none.
pub fn line_pixels(
    x: f32,
    (y0, y1): (f32, f32),
    width: f32,
    pixels_per_point: f32,
) -> Option<Rect> {
    let ppp = pixels_per_point;
    let (half, quarter) = (0.5 * width, 0.25 / ppp);
    // The pixel whose centre is nearest, and that pixel's edges.
    let pixel = |at: f32| (at * ppp - 0.5).round() as i64;
    let edge = |pixel: i64| pixel as f32 / ppp;
    let x = stroke_centre(x, width, ppp);
    let (top, bottom) = (y0.min(y1), y0.max(y1));
    let (a, b) = (pixel(top + quarter), pixel(bottom - quarter));
    if a != b {
        return Some(Rect::from_min_max(
            pos2(x - half, edge(a.min(b))),
            pos2(x + half, edge(a.max(b) + 1)),
        ));
    }
    // Both ends on one pixel: egui then rounds it as a horizontal line, a
    // quarter pixel out on each side of its centre.
    let y = stroke_centre((a as f32 + 0.5) / ppp, width, ppp);
    let (left, right) = (pixel(x - quarter), pixel(x + quarter));
    (left != right).then(|| {
        Rect::from_min_max(
            pos2(edge(left.min(right)), y - half),
            pos2(edge(left.max(right) + 1), y + half),
        )
    })
}

/// Columns a point wide, gathered into one mesh.
#[derive(Debug)]
pub struct Spans {
    mesh: Mesh,
    pixels_per_point: f32,
}

impl Spans {
    pub fn new(pixels_per_point: f32) -> Self {
        Self {
            mesh: Mesh::default(),
            pixels_per_point: pixels_per_point.max(0.5),
        }
    }

    /// A column at `x` from `y0` to `y1`, as a line segment a point wide
    /// would draw it.
    pub fn line(&mut self, x: f32, ys: (f32, f32), colour: Color32) {
        if let Some(rect) = line_pixels(x, ys, WIDTH, self.pixels_per_point) {
            self.mesh.add_colored_rect(rect, colour);
        }
    }

    /// A column's `layer` at `x`, on a waveform whose centre line is at
    /// `mid` and whose full level is `half` points from it.
    pub fn layer(&mut self, x: f32, (mid, half): (f32, f32), layer: super::Layer) {
        let ys = (mid - layer.top * half, mid - layer.bottom * half);
        if layer.centre == layer.edge {
            self.line(x, ys, layer.centre);
        } else {
            self.shaded_line(x, ys, mid, (layer.centre, layer.edge));
        }
    }

    /// As [`Self::line`], its colour `centre` at `y_centre` fading to `edge`
    /// at both ends: the same pixels, two rectangles of the mesh instead of
    /// one.
    fn shaded_line(
        &mut self,
        x: f32,
        ys: (f32, f32),
        y_centre: f32,
        (centre, edge): (Color32, Color32),
    ) {
        let Some(rect) = line_pixels(x, ys, WIDTH, self.pixels_per_point) else {
            return;
        };
        let mid = y_centre.clamp(rect.top(), rect.bottom());
        let mesh = &mut self.mesh;
        let first = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
        for (y, colour) in [(rect.top(), edge), (mid, centre), (rect.bottom(), edge)] {
            mesh.colored_vertex(pos2(rect.left(), y), colour);
            mesh.colored_vertex(pos2(rect.right(), y), colour);
        }
        for row in [first, first + 2] {
            mesh.add_triangle(row, row + 1, row + 2);
            mesh.add_triangle(row + 1, row + 2, row + 3);
        }
    }

    /// Draws the columns with `painter`, above what it drew before.
    pub fn paint(self, painter: &Painter) {
        if !self.mesh.is_empty() {
            painter.add(Shape::mesh(self.mesh));
        }
    }

    #[cfg(test)]
    pub fn mesh(&self) -> &Mesh {
        &self.mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Pos2, Stroke};

    /// The colour egui gives each pixel centre of `size` (in pixels, top
    /// left at the origin) for `mesh`, with nothing behind it: how much of
    /// the colour reaches that pixel, from the mesh's triangles, by their
    /// vertices' colours (each a solid colour here, or fading to none at
    /// the anti-aliased edges).
    /// Twice the signed area of the triangle `from`, `to`, `at`.
    fn cross(from: Pos2, to: Pos2, at: Pos2) -> f32 {
        (to - from).x * (at - from).y - (to - from).y * (at - from).x
    }

    fn coverage(mesh: &Mesh, size: (usize, usize), ppp: f32) -> Vec<u8> {
        let mut out = vec![0u8; size.0 * size.1];
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let corners = triangle.map(|n| mesh.vertices[n as usize]);
            let pixels = corners.map(|v| Pos2::new(v.pos.x * ppp, v.pos.y * ppp));
            let area = cross(pixels[0], pixels[1], pixels[2]);
            if area.abs() < 1e-6 {
                continue;
            }
            for row in 0..size.1 {
                for col in 0..size.0 {
                    let centre = Pos2::new(col as f32 + 0.5, row as f32 + 0.5);
                    let weights: [f32; 3] = std::array::from_fn(|k| {
                        cross(pixels[(k + 1) % 3], pixels[(k + 2) % 3], centre) / area
                    });
                    if weights.iter().all(|w| *w >= -1e-4) {
                        let alpha: f32 = (0..3)
                            .map(|k| weights[k] * f32::from(corners[k].color.a()))
                            .sum();
                        let cell = &mut out[row * size.0 + col];
                        *cell = (*cell).max(alpha.round() as u8);
                    }
                }
            }
        }
        out
    }

    fn as_line(x: f32, ys: (f32, f32), ppp: f32) -> Mesh {
        let ctx = egui::Context::default();
        // A first pass loads the fonts the tessellator asks for.
        let mut pass = ctx.run_ui(egui::RawInput::default(), |_| {});
        pass.textures_delta.clear();
        let shape = egui::epaint::ClippedShape {
            clip_rect: Rect::EVERYTHING,
            shape: Shape::line_segment(
                [pos2(x, ys.0), pos2(x, ys.1)],
                Stroke::new(1.0, Color32::WHITE),
            ),
            transform_after_tessellation: egui::emath::TSTransform::default(),
        };
        let mut mesh = Mesh::default();
        for primitive in ctx.tessellate(vec![shape], ppp) {
            if let egui::epaint::Primitive::Mesh(m) = primitive.primitive {
                mesh.append(m);
            }
        }
        mesh
    }

    fn as_span(x: f32, ys: (f32, f32), ppp: f32) -> Mesh {
        let mut spans = Spans::new(ppp);
        spans.line(x, ys, Color32::WHITE);
        spans.mesh().clone()
    }

    /// Every pixel lit whole or not at all.
    fn crisp(cover: &[u8]) -> bool {
        cover.iter().all(|a| *a == 0 || *a == 255)
    }

    #[test]
    fn a_column_fills_the_pixels_its_line_filled_on_whole_pixel_screens() {
        for ppp in [1.0, 2.0, 3.0] {
            for x in [10.0, 10.25, 10.5, 11.0, 11.7] {
                let fixed = [
                    (4.0, 20.0),
                    (3.3, 17.8),
                    (20.0, 4.0),
                    (7.9, 8.6),
                    (5.0, 5.1),
                ];
                let spread = (0..40u8).map(|k| {
                    let y0 = 3.0 + f32::from(k) * 0.37;
                    (y0, y0 + f32::from(k % 7) * 0.41 + 0.05)
                });
                for ys in fixed.into_iter().chain(spread) {
                    let size = ((24.0 * ppp) as usize, (24.0 * ppp) as usize);
                    let line = coverage(&as_line(x, ys, ppp), size, ppp);
                    let span = coverage(&as_span(x, ys, ppp), size, ppp);
                    let at = |c: &[u8], full: bool| -> Vec<(usize, usize, u8)> {
                        c.iter()
                            .enumerate()
                            .filter(|(_, a)| if full { **a == 255 } else { **a > 0 })
                            .map(|(i, a)| (i % size.0, i / size.0, *a))
                            .collect()
                    };
                    assert_eq!(
                        at(&line, true),
                        at(&span, true),
                        "ppp {ppp}, x {x}, {ys:?}: line lights {:?}",
                        at(&line, false)
                    );
                    assert!(
                        crisp(&line),
                        "the line lights no pixel by half: ppp {ppp}, x {x}, {ys:?}"
                    );
                    assert!(crisp(&span));
                }
            }
        }
    }

    #[test]
    fn a_column_costs_four_vertices_and_six_indices() {
        let span = as_span(10.0, (4.0, 20.0), 2.0);
        assert_eq!((span.vertices.len(), span.indices.len()), (4, 6));
        let line = as_line(10.0, (4.0, 20.0), 2.0);
        assert!(line.vertices.len() >= 8 && line.indices.len() >= 18);
    }

    #[test]
    fn a_line_too_short_for_a_pixel_draws_nothing_either_way() {
        assert_eq!(line_pixels(10.0, (5.2, 5.3), 1.0, 1.0), None);
        let line = as_line(10.0, (5.2, 5.3), 1.0);
        assert!(coverage(&line, (24, 24), 1.0).iter().all(|a| *a == 0));
    }
}
