//! The X/Y scope of a timecode deck's input: left against right. A clean
//! record draws a ring; one dead channel a line; the channels out of
//! phase an ellipse; a low level a small ring.

use eframe::egui::{Color32, Rect, Sense, Stroke, Ui, pos2, vec2};

/// Frames kept: at 44.1 kHz, about 23 ms, a few dozen cycles of the tone.
pub const POINTS: usize = 1024;

/// The newest input frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scope {
    points: Vec<[f32; 2]>,
    /// Where the next frame goes once the ring is full.
    next: usize,
}

impl Scope {
    /// Stereo frames, interleaved, oldest first.
    pub fn feed(&mut self, stereo: &[f32]) {
        for &frame in stereo.as_chunks::<2>().0 {
            if self.points.len() < POINTS {
                self.points.push(frame);
            } else {
                self.points[self.next] = frame;
                self.next = (self.next + 1) % POINTS;
            }
        }
    }

    pub fn points(&self) -> &[[f32; 2]] {
        &self.points
    }
}

/// The largest magnitude, for the scale (at least a floor, so silence
/// stays a dot).
fn peak_of(points: &[[f32; 2]]) -> f32 {
    points
        .iter()
        .flatten()
        .fold(0.0f32, |m, v| m.max(v.abs()))
        .max(0.01)
}

/// The scope at `size`, scaled to its peak (the level is printed apart).
pub fn draw(ui: &mut Ui, points: &[[f32; 2]], size: f32, color: Color32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter_at(rect);
    let t = crate::theme::get(ui.ctx());
    painter.rect_filled(rect, 2.0, t.well);
    let c = rect.center();
    let axis = Stroke::new(1.0, t.well_dim.gamma_multiply(0.3));
    painter.line_segment([pos2(rect.left(), c.y), pos2(rect.right(), c.y)], axis);
    painter.line_segment([pos2(c.x, rect.top()), pos2(c.x, rect.bottom())], axis);
    let half = size * 0.45 / peak_of(points);
    for &[l, r] in points {
        let p = pos2(c.x + l * half, c.y - r * half);
        painter.circle_filled(p, 0.8, color);
    }
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_frames() {
        let mut scope = Scope::default();
        let input: Vec<f32> = (0..2 * (POINTS + 10)).map(|i| i as f32).collect();
        scope.feed(&input);
        assert_eq!(scope.points().len(), POINTS);
        let newest = (2 * (POINTS + 9)) as f32;
        assert!(
            scope
                .points()
                .iter()
                .any(|p| p[0].to_bits() == newest.to_bits())
        );
        assert!(
            !scope
                .points()
                .iter()
                .any(|p| p[0].to_bits() == 0.0f32.to_bits()),
            "the oldest went"
        );
    }

    #[test]
    fn silence_has_a_floor() {
        let mut scope = Scope::default();
        scope.feed(&[0.0; 64]);
        assert!((peak_of(scope.points()) - 0.01).abs() < 1e-6);
    }
}
