//! The icons of the deck's pad modes, each about 14 x 14 px, centred on
//! `c` (their shapes are described on `Icon`).

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};

use super::PadIcon;
use super::icons::{arc, line};

/// Draws pad mode icon `icon` centred on `c`.
pub fn paint(painter: &Painter, c: Pos2, icon: PadIcon, ink: Color32) {
    match icon {
        PadIcon::HotcuesStems => hot_cues_stems(painter, c, ink),
        PadIcon::Hotcues => hot_cues(painter, c, ink),
        PadIcon::BeatJump => beat_jump(painter, c, ink),
        PadIcon::Loops => loops(painter, c, ink),
        PadIcon::Freeze => freeze(painter, c, ink),
        PadIcon::Move => move_steps(painter, c, ink),
    }
}

/// The stroke of the curved arrows.
const CURVE: f32 = 1.6;

/// A cue marker standing `dx` from the centre: a solid head pointing down
/// into a line to the foot.
fn marker(painter: &Painter, c: Pos2, dx: f32, ink: Color32) {
    let x = c.x + dx;
    line(painter, pos2(x, c.y - 3.0), pos2(x, c.y + 7.0), ink);
    let head = vec![
        pos2(x - 3.0, c.y - 7.0),
        pos2(x + 3.0, c.y - 7.0),
        pos2(x, c.y - 2.5),
    ];
    painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
}

fn head(painter: &Painter, points: [(f32, f32); 3], c: Pos2, ink: Color32) {
    let points = points
        .iter()
        .map(|&(x, y)| pos2(c.x + x, c.y + y))
        .collect();
    painter.add(Shape::convex_polygon(points, ink, Stroke::NONE));
}

pub fn hot_cues(painter: &Painter, c: Pos2, ink: Color32) {
    marker(painter, c, -3.5, ink);
    marker(painter, c, 3.5, ink);
}

pub fn hot_cues_stems(painter: &Painter, c: Pos2, ink: Color32) {
    marker(painter, c, -4.0, ink);
    for y in [-4.0, 0.0, 4.0] {
        let bar = Rect::from_min_max(
            pos2(c.x + 0.5, c.y + y - 0.9),
            pos2(c.x + 7.0, c.y + y + 0.9),
        );
        painter.rect_filled(bar, 0.0, ink);
    }
}

pub fn beat_jump(painter: &Painter, c: Pos2, ink: Color32) {
    let hop = arc(pos2(c.x - 1.0, c.y + 1.5), 5.5, 180.0, 360.0);
    painter.add(Shape::line(hop, Stroke::new(CURVE, ink)));
    head(painter, [(4.5, 5.5), (1.5, 1.0), (7.5, 1.0)], c, ink);
    line(
        painter,
        pos2(c.x - 7.0, c.y + 7.0),
        pos2(c.x + 7.0, c.y + 7.0),
        ink,
    );
}

pub fn loops(painter: &Painter, c: Pos2, ink: Color32) {
    let r = 5.0;
    painter.add(Shape::line(
        arc(c, r, -30.0, 255.0),
        Stroke::new(CURVE, ink),
    ));
    head(
        painter,
        [(3.0, -r), (-1.0, -r - 3.0), (-1.0, -r + 3.0)],
        c,
        ink,
    );
}

pub fn freeze(painter: &Painter, c: Pos2, ink: Color32) {
    let at = |r: f32, deg: f32| {
        let a = deg.to_radians();
        pos2(c.x + r * a.cos(), c.y + r * a.sin())
    };
    for k in 0..3_u8 {
        let a = 90.0 + 60.0 * f32::from(k);
        line(painter, at(7.0, a), at(7.0, a + 180.0), ink);
    }
    let barb = Stroke::new(1.1, ink);
    for k in 0..6_u8 {
        let a = 90.0 + 60.0 * f32::from(k);
        for side in [-22.0, 22.0] {
            painter.line_segment([at(4.0, a), at(6.5, a + side)], barb);
        }
    }
}

pub fn move_steps(painter: &Painter, c: Pos2, ink: Color32) {
    line(
        painter,
        pos2(c.x - 6.5, c.y - 3.5),
        pos2(c.x + 3.0, c.y - 3.5),
        ink,
    );
    head(painter, [(7.0, -3.5), (3.0, -6.5), (3.0, -0.5)], c, ink);
    line(
        painter,
        pos2(c.x - 3.0, c.y + 3.5),
        pos2(c.x + 6.5, c.y + 3.5),
        ink,
    );
    head(painter, [(-7.0, 3.5), (-3.0, 0.5), (-3.0, 6.5)], c, ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, vec2};

    /// Where the icon `paint` draws round `c`, alone in a frame.
    fn bounds(paint: fn(&Painter, Pos2, Color32), c: Pos2) -> Rect {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), c, Color32::WHITE);
        });
        output.textures_delta.clear();
        output.shapes.iter().fold(Rect::NOTHING, |r, s| {
            r.union(s.shape.visual_bounding_rect())
        })
    }

    #[test]
    fn each_pad_mode_icon_fits_its_square() {
        let icons: [fn(&Painter, Pos2, Color32); 6] = [
            hot_cues_stems,
            hot_cues,
            beat_jump,
            loops,
            freeze,
            move_steps,
        ];
        let c = pos2(50.0, 50.0);
        // An icon's 14 px, the strokes' half widths and the arrow heads.
        let square = Rect::from_center_size(c, vec2(17.0, 17.0));
        for (n, paint) in icons.into_iter().enumerate() {
            let drawn = bounds(paint, c);
            assert!(drawn.is_positive(), "icon {n} draws something");
            assert!(square.contains_rect(drawn), "icon {n}: {drawn:?}");
        }
    }
}
