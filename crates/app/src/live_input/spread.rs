//! The stereo spread of a live input, after its gain: each frame as a
//! point with the mid (left plus right) upwards and the side (right minus
//! left) across. A mono input draws a vertical line, a wide stereo one a
//! cloud, a left-only input leans left, channels out of phase lie flat.

use std::f32::consts::FRAC_1_SQRT_2;

use eframe::egui::{Painter, Rect, Stroke, pos2};

use super::zone::Zone;
use crate::theme::Theme;

/// The smallest scale: quieter than this the points stay near the
/// middle (silence a dot, not a cloud blown up from the noise).
pub const FLOOR: f32 = 0.05;
/// The share of the half side the loudest point reaches.
const REACH: f32 = 0.9;

/// Where frame `[l, r]` lands: `[side, mid]`, at full scale for a
/// full-scale mono frame.
pub fn point([l, r]: [f32; 2]) -> [f32; 2] {
    [(r - l) * FRAC_1_SQRT_2, (l + r) * FRAC_1_SQRT_2]
}

/// The scale the points are drawn at: their largest reach from the
/// middle, at least [`FLOOR`]; a value that is not a number is left out.
pub fn scale(frames: &[[f32; 2]]) -> f32 {
    frames
        .iter()
        .flat_map(|&f| point(f))
        .filter(|v| v.is_finite())
        .fold(FLOOR, |m, v| m.max(v.abs()))
}

/// The frames as points in `rect` (a square) over the guides: the mono
/// line, the side line and the two channels' diagonals. Each point takes
/// the colour of its frame's louder channel ([`Zone`]).
pub fn draw(painter: &Painter, rect: Rect, frames: &[[f32; 2]], t: &Theme) {
    painter.rect_filled(rect, 2.0, t.well);
    let c = rect.center();
    let half = rect.width().min(rect.height()) / 2.0;
    let guide = Stroke::new(1.0, t.well_dim.gamma_multiply(0.3));
    painter.line_segment([pos2(rect.left(), c.y), pos2(rect.right(), c.y)], guide);
    painter.line_segment([pos2(c.x, rect.top()), pos2(c.x, rect.bottom())], guide);
    let diagonal = Stroke::new(1.0, t.well_dim.gamma_multiply(0.15));
    let d = half * FRAC_1_SQRT_2;
    painter.line_segment([pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], diagonal);
    painter.line_segment([pos2(c.x + d, c.y - d), pos2(c.x - d, c.y + d)], diagonal);
    let size = half * REACH / scale(frames);
    for &frame in frames {
        let [side, mid] = point(frame);
        if side.is_finite() && mid.is_finite() {
            let colour = Zone::of_level(frame[0].abs().max(frame[1].abs())).colour(t);
            painter.circle_filled(pos2(c.x + side * size, c.y - mid * size), 0.8, colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_stands_up_and_one_side_leans_its_way() {
        let [side, mid] = point([0.5, 0.5]);
        assert!(side.abs() < 1e-6, "mono: no side");
        assert!((mid - 0.5 * std::f32::consts::SQRT_2).abs() < 1e-6);
        let [side, mid] = point([0.5, 0.0]);
        assert!(side < 0.0 && mid > 0.0, "left only leans left");
        let [side, mid] = point([0.0, 0.5]);
        assert!(side > 0.0 && mid > 0.0, "right only leans right");
        let [side, mid] = point([0.5, -0.5]);
        assert!(mid.abs() < 1e-6 && side < 0.0, "out of phase lies flat");
    }

    #[test]
    fn the_scale_follows_the_loudest_point_above_a_floor() {
        assert!((scale(&[]) - FLOOR).abs() < 1e-6, "silence keeps the floor");
        assert!((scale(&[[0.001, 0.0]]) - FLOOR).abs() < 1e-6);
        let loud = scale(&[[0.5, 0.5], [0.1, -0.1]]);
        assert!((loud - 0.5 * std::f32::consts::SQRT_2).abs() < 1e-6);
        assert!((scale(&[[f32::NAN, 0.0]]) - FLOOR).abs() < 1e-6);
    }
}
