//! The icons of the library's left pane that only it uses, about 14 x 14 px,
//! centred on `c`, drawn like the others (their shapes are described on
//! `Icon`).

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use super::icons::{LINE, arc, line, outline, poly};

pub fn crate_of_records(painter: &Painter, c: Pos2, ink: Color32) {
    outline(
        painter,
        Rect::from_min_max(pos2(c.x - 7.0, c.y), pos2(c.x + 7.0, c.y + 6.5)),
        ink,
    );
    for dx in [-3.5, 0.0, 3.5] {
        line(painter, pos2(c.x + dx, c.y - 6.5), pos2(c.x + dx, c.y), ink);
    }
}

/// Three lines of a list, the last one short.
fn list_lines(painter: &Painter, c: Pos2, ink: Color32) {
    for (y, right) in [(-5.5, 6.0), (-2.0, 6.0), (1.5, 0.0)] {
        line(
            painter,
            pos2(c.x - 7.0, c.y + y),
            pos2(c.x + right, c.y + y),
            ink,
        );
    }
}

pub fn playlist(painter: &Painter, c: Pos2, ink: Color32) {
    list_lines(painter, c, ink);
    painter.circle_filled(pos2(c.x + 3.0, c.y + 5.0), 2.2, ink);
    line(
        painter,
        pos2(c.x + 5.0, c.y + 5.0),
        pos2(c.x + 5.0, c.y - 0.5),
        ink,
    );
}

pub fn smartlist(painter: &Painter, c: Pos2, ink: Color32) {
    list_lines(painter, c, ink);
    let ring = pos2(c.x + 3.5, c.y + 4.0);
    painter.circle_stroke(ring, 2.8, Stroke::new(LINE, ink));
    painter.circle_filled(ring, 1.0, ink);
}

pub fn loop_arrow(painter: &Painter, c: Pos2, ink: Color32) {
    let (r, end) = (5.5_f32, 320.0_f32);
    painter.add(Shape::line(arc(c, r, 20.0, end), Stroke::new(LINE, ink)));
    let a = end.to_radians();
    let tip = pos2(c.x + r * a.cos(), c.y + r * a.sin());
    // Along the circle, and across it.
    let (along, across) = (vec2(-a.sin(), a.cos()), vec2(a.cos(), a.sin()));
    let head = vec![
        tip + along * 2.5,
        tip - along * 1.0 + across * 2.5,
        tip - along * 1.0 - across * 2.5,
    ];
    painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
}

pub fn computer(painter: &Painter, c: Pos2, ink: Color32) {
    outline(
        painter,
        Rect::from_min_max(pos2(c.x - 5.5, c.y - 6.0), pos2(c.x + 5.5, c.y + 2.5)),
        ink,
    );
    let base = Rect::from_min_max(pos2(c.x - 7.0, c.y + 4.5), pos2(c.x + 7.0, c.y + 6.5));
    painter.rect_filled(base, 0.5, ink);
}

/// A box with a row of four steps and a display line above them.
pub fn sequencer(painter: &Painter, c: Pos2, ink: Color32) {
    outline(
        painter,
        Rect::from_min_max(pos2(c.x - 7.0, c.y - 5.0), pos2(c.x + 7.0, c.y + 5.0)),
        ink,
    );
    for step in 0..4 {
        let x = c.x - 5.0 + 3.0 * step as f32;
        let lit = Rect::from_min_max(pos2(x, c.y + 0.5), pos2(x + 2.0, c.y + 2.5));
        painter.rect_filled(lit, 0.0, ink);
    }
    line(
        painter,
        pos2(c.x - 5.0, c.y - 2.0),
        pos2(c.x + 1.0, c.y - 2.0),
        ink,
    );
}

pub fn calendar(painter: &Painter, c: Pos2, ink: Color32) {
    outline(
        painter,
        Rect::from_min_max(pos2(c.x - 6.5, c.y - 5.0), pos2(c.x + 6.5, c.y + 6.5)),
        ink,
    );
    line(
        painter,
        pos2(c.x - 6.5, c.y - 1.5),
        pos2(c.x + 6.5, c.y - 1.5),
        ink,
    );
    for dx in [-3.5, 3.5] {
        line(
            painter,
            pos2(c.x + dx, c.y - 7.0),
            pos2(c.x + dx, c.y - 3.5),
            ink,
        );
    }
}

pub fn sparkle(painter: &Painter, c: Pos2, ink: Color32) {
    let star = [
        (-1.5, -6.5),
        (0.0, -2.0),
        (4.5, -0.5),
        (0.0, 1.0),
        (-1.5, 6.5),
        (-3.0, 1.0),
        (-7.5, -0.5),
        (-3.0, -2.0),
    ];
    poly(painter, c, &star, ink, true);
    painter.circle_filled(pos2(c.x + 5.0, c.y - 5.0), 1.3, ink);
}
