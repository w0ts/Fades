//! The icons of the deck's, the mixer's and the track list's panels and of the library's left pane,
//! each about 14 x 14 px, centred
//! on `c` (their shapes are described on `Icon`).

use eframe::egui::{
    Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};

/// The stroke of the outlines.
pub(super) const LINE: f32 = 1.4;
/// Where the boxes stand.
const BASELINE: f32 = 6.5;
/// Half the width of the boxes.
const HALF_WIDE: f32 = 7.0;

/// `n + 1` steps from 0 to 1, both ends included.
fn steps(n: u8) -> impl Iterator<Item = f32> {
    (0..=n).map(move |i| f32::from(i) / f32::from(n))
}

pub(super) fn line(painter: &Painter, from: Pos2, to: Pos2, ink: Color32) {
    painter.line_segment([from, to], Stroke::new(LINE, ink));
}

pub(super) fn outline(painter: &Painter, rect: Rect, ink: Color32) {
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(LINE, ink),
        StrokeKind::Inside,
    );
}

/// A rectangle across the icon's width, from `top` to `bottom` (offsets
/// from the centre).
fn across(c: Pos2, top: f32, bottom: f32) -> Rect {
    Rect::from_min_max(
        pos2(c.x - HALF_WIDE, c.y + top),
        pos2(c.x + HALF_WIDE, c.y + bottom),
    )
}

pub fn metronome(painter: &Painter, c: Pos2, ink: Color32) {
    let body = vec![
        pos2(c.x - 5.0, c.y + 7.0),
        pos2(c.x - 2.0, c.y - 7.0),
        pos2(c.x + 2.0, c.y - 7.0),
        pos2(c.x + 5.0, c.y + 7.0),
    ];
    painter.add(Shape::closed_line(body, Stroke::new(LINE, ink)));
    line(
        painter,
        pos2(c.x, c.y + 4.0),
        pos2(c.x + 5.5, c.y - 5.0),
        ink,
    );
}

pub fn metronome_tick(painter: &Painter, c: Pos2, ink: Color32) {
    let body = vec![
        pos2(c.x - 5.5, c.y + 6.0),
        pos2(c.x - 2.0, c.y - 7.0),
        pos2(c.x + 2.0, c.y - 7.0),
        pos2(c.x + 5.5, c.y + 6.0),
    ];
    painter.add(Shape::closed_line(body, Stroke::new(LINE, ink)));
    // The foot it stands on.
    line(
        painter,
        pos2(c.x - 7.0, c.y + 7.0),
        pos2(c.x + 7.0, c.y + 7.0),
        ink,
    );
    // The pendulum from its pivot low in the body, leaning left past the
    // body's edge, its weight a small block high on the arm.
    let pivot = pos2(c.x, c.y + 4.0);
    let tip = pos2(c.x - 5.5, c.y - 6.5);
    line(painter, pivot, tip, ink);
    let weight = pivot.lerp(tip, 0.7);
    painter.rect_filled(Rect::from_center_size(weight, vec2(3.4, 2.6)), 0.0, ink);
}

pub fn fader(painter: &Painter, c: Pos2, ink: Color32) {
    line(painter, pos2(c.x, c.y - 7.0), pos2(c.x, c.y + 7.0), ink);
    painter.rect_filled(
        Rect::from_center_size(pos2(c.x, c.y - 2.0), vec2(10.0, 4.0)),
        0.0,
        ink,
    );
}

pub fn note(painter: &Painter, c: Pos2, ink: Color32) {
    painter.circle_filled(pos2(c.x - 2.0, c.y + 4.0), 3.0, ink);
    let top = pos2(c.x + 0.8, c.y - 7.0);
    line(painter, pos2(c.x + 0.8, c.y + 4.0), top, ink);
    line(painter, top, pos2(c.x + 5.0, c.y - 3.0), ink);
}

pub fn hourglass(painter: &Painter, c: Pos2, ink: Color32) {
    let (w, h) = (4.5, 7.0);
    let glass = vec![
        pos2(c.x - w, c.y - h),
        pos2(c.x + w, c.y - h),
        pos2(c.x - w, c.y + h),
        pos2(c.x + w, c.y + h),
    ];
    painter.add(Shape::closed_line(glass, Stroke::new(LINE, ink)));
    let sand = vec![
        pos2(c.x, c.y + 2.5),
        pos2(c.x + 2.8, c.y + 6.0),
        pos2(c.x - 2.8, c.y + 6.0),
    ];
    painter.add(Shape::convex_polygon(sand, ink, Stroke::NONE));
}

pub fn clock(painter: &Painter, c: Pos2, ink: Color32) {
    painter.circle_stroke(c, 6.5, Stroke::new(LINE, ink));
    line(painter, c, pos2(c.x, c.y - 4.5), ink);
    line(painter, c, pos2(c.x + 3.5, c.y), ink);
}

pub fn beats(painter: &Painter, c: Pos2, ink: Color32) {
    for dx in [-6.5, -3.5, -0.5, 2.5] {
        painter.circle_filled(pos2(c.x + dx, c.y), 1.3, ink);
    }
    line(
        painter,
        pos2(c.x + 6.0, c.y - 6.0),
        pos2(c.x + 6.0, c.y + 6.0),
        ink,
    );
}

pub fn moves(painter: &Painter, c: Pos2, ink: Color32) {
    let (low, high) = (pos2(c.x - 3.5, c.y + 2.5), pos2(c.x + 3.5, c.y - 5.0));
    let path = [
        pos2(c.x - HALF_WIDE, low.y),
        low,
        high,
        pos2(c.x + HALF_WIDE, high.y),
    ];
    for pair in path.windows(2) {
        line(painter, pair[0], pair[1], ink);
    }
    for dot in [low, high] {
        painter.circle_filled(dot, 2.2, ink);
    }
    line(
        painter,
        pos2(c.x - HALF_WIDE, c.y + BASELINE),
        pos2(c.x + HALF_WIDE, c.y + BASELINE),
        ink,
    );
}

pub fn flag(painter: &Painter, c: Pos2, ink: Color32) {
    let top = pos2(c.x - 4.0, c.y - 7.0);
    line(painter, top, pos2(c.x - 4.0, c.y + 7.0), ink);
    let pennant = vec![top, pos2(c.x + 5.0, c.y - 3.5), pos2(c.x - 4.0, c.y)];
    painter.add(Shape::convex_polygon(pennant, ink, Stroke::NONE));
}

pub fn wave(painter: &Painter, c: Pos2, ink: Color32) {
    let points = steps(24)
        .map(|t| {
            let a = t * 4.0 * std::f32::consts::PI;
            pos2(c.x - HALF_WIDE + 2.0 * HALF_WIDE * t, c.y - 5.0 * a.sin())
        })
        .collect();
    painter.add(Shape::line(points, Stroke::new(1.6, ink)));
}

/// Two lanes, each a line with a stem above and one below.
pub fn lane_pairs(painter: &Painter, c: Pos2, ink: Color32) {
    for y in [-4.0, 4.0] {
        painter.rect_filled(across(c, y - 3.0, y + 3.0), 0.0, ink);
    }
}

pub fn wave_in_deck(painter: &Painter, c: Pos2, ink: Color32) {
    outline(painter, across(c, -6.0, BASELINE), ink);
    painter.rect_filled(across(c, -6.0, -1.0).shrink(2.5), 0.0, ink);
}

/// A bar `height` tall over a deck outline under it: the strip above the
/// decks.
pub fn wave_above(painter: &Painter, c: Pos2, ink: Color32, height: f32) {
    let top = -7.0;
    painter.rect_filled(across(c, top, top + height), 0.0, ink);
    outline(painter, across(c, top + height + 2.0, BASELINE), ink);
}

/// A lens over a deck outline: a whole waveform above the decks.
pub fn whole_wave_above(painter: &Painter, c: Pos2, ink: Color32) {
    let (left, right, middle, half) = (c.x - 7.0, c.x + 7.0, c.y - 4.0, 3.0);
    let lens = vec![
        pos2(left, middle),
        pos2(c.x - 2.0, middle - half),
        pos2(c.x + 2.0, middle - half),
        pos2(right, middle),
        pos2(c.x + 2.0, middle + half),
        pos2(c.x - 2.0, middle + half),
    ];
    painter.add(Shape::convex_polygon(lens, ink, Stroke::NONE));
    outline(painter, across(c, 1.0, BASELINE), ink);
}

pub fn bands(painter: &Painter, c: Pos2, ink: Color32) {
    for (dx, height) in [(-4.5, 13.0), (0.0, 9.0), (4.5, 5.0)] {
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x + dx, c.y), vec2(3.4, height)),
            0.0,
            ink,
        );
    }
}

pub fn spectrum(painter: &Painter, c: Pos2, ink: Color32) {
    let bars = [
        (-6.25, 4.0),
        (-3.75, 9.0),
        (-1.25, 13.0),
        (1.25, 10.0),
        (3.75, 6.0),
        (6.25, 3.0),
    ];
    for (dx, height) in bars {
        painter.rect_filled(
            Rect::from_min_max(
                pos2(c.x + dx - 0.8, c.y + BASELINE - height),
                pos2(c.x + dx + 0.8, c.y + BASELINE),
            ),
            0.0,
            ink,
        );
    }
}

pub fn mono(painter: &Painter, c: Pos2, ink: Color32) {
    let lens = vec![
        pos2(c.x - 7.0, c.y),
        pos2(c.x - 3.0, c.y - 5.0),
        pos2(c.x + 3.0, c.y - 5.0),
        pos2(c.x + 7.0, c.y),
        pos2(c.x + 3.0, c.y + 5.0),
        pos2(c.x - 3.0, c.y + 5.0),
    ];
    painter.add(Shape::convex_polygon(lens, ink, Stroke::NONE));
}

pub fn spectrogram(painter: &Painter, c: Pos2, ink: Color32) {
    for (dy, half) in [(-5.6, 2.5), (-2.8, 5.0), (0.0, 7.0), (2.8, 5.0), (5.6, 2.5)] {
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x, c.y + dy), vec2(2.0 * half, 1.6)),
            0.0,
            ink,
        );
    }
}

pub fn full_spectrogram(painter: &Painter, c: Pos2, ink: Color32) {
    // Solid where loud: low notes along the bottom row, a burst rising.
    let solid = [
        [false, true, false, false],
        [false, true, true, false],
        [true, true, true, true],
    ];
    for (row, cells) in solid.iter().enumerate() {
        for (column, &on) in cells.iter().enumerate() {
            let centre = pos2(
                c.x - 5.25 + 3.5 * column as f32,
                c.y - 4.0 + 4.0 * row as f32,
            );
            let cell = Rect::from_center_size(centre, vec2(2.8, 3.2));
            if on {
                painter.rect_filled(cell, 0.0, ink);
            } else {
                painter.rect_stroke(cell, 0.0, Stroke::new(0.8, ink), StrokeKind::Inside);
            }
        }
    }
}

/// An outlined box `height` tall standing on the baseline.
pub fn deck_box(painter: &Painter, c: Pos2, ink: Color32, height: f32) {
    outline(painter, across(c, BASELINE - height, BASELINE), ink);
}

pub fn record(painter: &Painter, c: Pos2, ink: Color32) {
    painter.circle_stroke(c, 6.5, Stroke::new(LINE, ink));
    painter.circle_filled(c, 2.5, ink);
}

pub fn turntable(painter: &Painter, c: Pos2, ink: Color32) {
    let platter = pos2(c.x - 1.5, c.y + 1.0);
    painter.circle_stroke(platter, 5.5, Stroke::new(LINE, ink));
    painter.circle_filled(platter, 1.2, ink);
    // The arm: from its pivot at the top right down onto the record.
    let pivot = pos2(c.x + 6.0, c.y - 6.0);
    painter.circle_filled(pivot, 1.3, ink);
    line(painter, pivot, pos2(c.x + 6.0, c.y + 1.0), ink);
    line(
        painter,
        pos2(c.x + 6.0, c.y + 1.0),
        pos2(c.x + 2.0, c.y + 3.5),
        ink,
    );
}

pub fn pads(painter: &Painter, c: Pos2, ink: Color32) {
    for (dx, dy) in [(-3.4, -3.4), (3.4, -3.4), (-3.4, 3.4), (3.4, 3.4)] {
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x + dx, c.y + dy), vec2(5.6, 5.6)),
            0.0,
            ink,
        );
    }
}

pub fn mic(painter: &Painter, c: Pos2, ink: Color32) {
    painter.rect_filled(
        Rect::from_center_size(pos2(c.x, c.y - 3.5), vec2(5.0, 8.0)),
        CornerRadius::same(2),
        ink,
    );
    let r = 4.5;
    let cup = steps(12)
        .map(|t| {
            let a = std::f32::consts::PI * t;
            pos2(c.x + r * a.cos(), c.y - 2.0 + r * a.sin())
        })
        .collect();
    painter.add(Shape::line(cup, Stroke::new(LINE, ink)));
    line(painter, pos2(c.x, c.y + 2.5), pos2(c.x, c.y + 6.5), ink);
    line(
        painter,
        pos2(c.x - 3.0, c.y + 6.5),
        pos2(c.x + 3.0, c.y + 6.5),
        ink,
    );
}

pub fn four_decks(painter: &Painter, c: Pos2, ink: Color32) {
    for (n, dx) in [-6.0, -2.0, 2.0, 6.0].into_iter().enumerate() {
        let deck = Rect::from_center_size(pos2(c.x + dx, c.y), vec2(3.2, 11.0));
        if n < 2 {
            painter.rect_filled(deck, 0.0, ink);
        } else {
            let thin = Stroke::new(1.0, ink);
            painter.rect_stroke(deck, CornerRadius::ZERO, thin, StrokeKind::Inside);
        }
    }
}

// The icons of the track list's panel.

pub(super) fn poly(painter: &Painter, c: Pos2, points: &[(f32, f32)], ink: Color32, closed: bool) {
    let points: Vec<Pos2> = points
        .iter()
        .map(|&(x, y)| pos2(c.x + x, c.y + y))
        .collect();
    let stroke = Stroke::new(LINE, ink);
    painter.add(if closed {
        Shape::closed_line(points, stroke)
    } else {
        Shape::line(points, stroke)
    });
}

/// Points round a circle of radius `r` about `centre`, from angle `from`
/// to `to` (degrees, clockwise from the right).
pub(super) fn arc(centre: Pos2, r: f32, from: f32, to: f32) -> Vec<Pos2> {
    steps(16)
        .map(|t| {
            let a = (from + (to - from) * t).to_radians();
            pos2(centre.x + r * a.cos(), centre.y + r * a.sin())
        })
        .collect()
}

pub fn trash(painter: &Painter, c: Pos2, ink: Color32) {
    line(
        painter,
        pos2(c.x - 6.0, c.y - 4.5),
        pos2(c.x + 6.0, c.y - 4.5),
        ink,
    );
    poly(
        painter,
        c,
        &[(-2.0, -4.5), (-2.0, -6.5), (2.0, -6.5), (2.0, -4.5)],
        ink,
        false,
    );
    poly(
        painter,
        c,
        &[(-4.5, -2.5), (4.5, -2.5), (3.5, 7.0), (-3.5, 7.0)],
        ink,
        true,
    );
}

pub fn minus(painter: &Painter, c: Pos2, ink: Color32) {
    painter.rect_filled(Rect::from_center_size(c, vec2(12.0, 2.2)), 0.0, ink);
}

pub fn plus(painter: &Painter, c: Pos2, ink: Color32) {
    minus(painter, c, ink);
    painter.rect_filled(Rect::from_center_size(c, vec2(2.2, 12.0)), 0.0, ink);
}

pub fn play(painter: &Painter, c: Pos2, ink: Color32) {
    let h = 7.0;
    painter.add(Shape::convex_polygon(
        vec![
            pos2(c.x - h * 0.7, c.y - h),
            pos2(c.x + h, c.y),
            pos2(c.x - h * 0.7, c.y + h),
        ],
        ink,
        Stroke::NONE,
    ));
}

/// An upright bar with a solid triangle against it, pointing to it: `dir`
/// -1 points left (back to the start), 1 right (on to the end).
pub fn to_edge(painter: &Painter, c: Pos2, ink: Color32, dir: f32) {
    let h = 6.0;
    painter.rect_filled(
        Rect::from_center_size(pos2(c.x + dir * h, c.y), vec2(2.5, h * 2.0)),
        0.0,
        ink,
    );
    painter.add(Shape::convex_polygon(
        vec![
            pos2(c.x - dir * h, c.y - h),
            pos2(c.x + dir * h * 0.6, c.y),
            pos2(c.x - dir * h, c.y + h),
        ],
        ink,
        Stroke::NONE,
    ));
}

pub fn pause(painter: &Painter, c: Pos2, ink: Color32) {
    for dx in [-4.0, 4.0] {
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x + dx, c.y), vec2(4.0, 14.0)),
            0.0,
            ink,
        );
    }
}

pub fn qr(painter: &Painter, c: Pos2, ink: Color32) {
    for (dx, dy) in [(-4.5, -4.5), (4.5, -4.5), (-4.5, 4.5)] {
        let at = pos2(c.x + dx, c.y + dy);
        painter.rect_stroke(
            Rect::from_center_size(at, vec2(5.0, 5.0)),
            0.0,
            Stroke::new(LINE, ink),
            StrokeKind::Inside,
        );
        painter.rect_filled(Rect::from_center_size(at, vec2(1.8, 1.8)), 0.0, ink);
    }
    painter.rect_filled(
        Rect::from_center_size(pos2(c.x + 4.0, c.y + 4.0), vec2(3.0, 3.0)),
        0.0,
        ink,
    );
}

pub fn copy(painter: &Painter, c: Pos2, ink: Color32) {
    poly(
        painter,
        c,
        &[(1.5, -6.0), (-5.5, -6.0), (-5.5, 1.5), (-1.5, 1.5)],
        ink,
        false,
    );
    poly(
        painter,
        c,
        &[(-1.5, -2.5), (5.5, -2.5), (5.5, 6.0), (-1.5, 6.0)],
        ink,
        true,
    );
}

pub fn order(painter: &Painter, c: Pos2, ink: Color32) {
    for (y, length) in [(-4.5, 6.0), (0.0, 10.0), (4.5, 14.0)] {
        painter.line_segment(
            [pos2(c.x - 7.0, c.y + y), pos2(c.x - 7.0 + length, c.y + y)],
            Stroke::new(1.8, ink),
        );
    }
}

pub fn undo(painter: &Painter, c: Pos2, ink: Color32) {
    let r = 5.5;
    painter.add(Shape::line(arc(c, r, -90.0, 180.0), Stroke::new(1.6, ink)));
    let head = vec![
        pos2(c.x - 3.5, c.y - r),
        pos2(c.x + 0.5, c.y - r - 3.0),
        pos2(c.x + 0.5, c.y - r + 3.0),
    ];
    painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
}

pub fn sliders(painter: &Painter, c: Pos2, ink: Color32) {
    for (y, knob) in [(-5.0, -3.0), (0.0, 3.0), (5.0, -0.5)] {
        painter.line_segment(
            [pos2(c.x - 7.0, c.y + y), pos2(c.x + 7.0, c.y + y)],
            Stroke::new(1.2, ink),
        );
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x + knob, c.y + y), vec2(3.0, 4.0)),
            0.0,
            ink,
        );
    }
}

fn padlock_body(painter: &Painter, c: Pos2, ink: Color32) {
    painter.rect_filled(
        Rect::from_center_size(pos2(c.x, c.y + 3.0), vec2(11.0, 8.0)),
        CornerRadius::same(1),
        ink,
    );
}

pub fn lock(painter: &Painter, c: Pos2, ink: Color32) {
    padlock_body(painter, c, ink);
    let mut shackle = vec![pos2(c.x - 3.5, c.y - 1.0)];
    shackle.extend(arc(pos2(c.x, c.y - 3.0), 3.5, 180.0, 360.0));
    shackle.push(pos2(c.x + 3.5, c.y - 1.0));
    painter.add(Shape::line(shackle, Stroke::new(1.6, ink)));
}

pub fn unlock(painter: &Painter, c: Pos2, ink: Color32) {
    padlock_body(painter, c, ink);
    let mut shackle = vec![pos2(c.x, c.y - 1.0)];
    shackle.extend(arc(pos2(c.x + 3.5, c.y - 4.0), 3.5, 180.0, 360.0));
    painter.add(Shape::line(shackle, Stroke::new(1.6, ink)));
}

pub fn magnifier(painter: &Painter, c: Pos2, ink: Color32) {
    painter.circle_stroke(pos2(c.x - 1.5, c.y - 1.5), 4.5, Stroke::new(1.6, ink));
    painter.line_segment(
        [pos2(c.x + 1.8, c.y + 1.8), pos2(c.x + 6.5, c.y + 6.5)],
        Stroke::new(2.4, ink),
    );
}

pub fn tag(painter: &Painter, c: Pos2, ink: Color32) {
    let shape = [
        (-7.0, 0.0),
        (-3.0, -5.0),
        (7.0, -5.0),
        (7.0, 5.0),
        (-3.0, 5.0),
    ];
    poly(painter, c, &shape, ink, true);
    painter.circle_filled(pos2(c.x - 2.5, c.y), 1.3, ink);
}

pub fn bolt(painter: &Painter, c: Pos2, ink: Color32) {
    let zigzag = [(2.5, -7.0), (-3.0, 0.5), (3.0, -0.5), (-2.5, 7.0)];
    let points = zigzag
        .iter()
        .map(|&(x, y)| pos2(c.x + x, c.y + y))
        .collect();
    painter.add(Shape::line(points, Stroke::new(1.8, ink)));
}

pub fn image(painter: &Painter, c: Pos2, ink: Color32) {
    outline(painter, across(c, -5.5, 5.5), ink);
    let mountain = vec![
        pos2(c.x - 5.0, c.y + 4.0),
        pos2(c.x - 1.0, c.y - 1.5),
        pos2(c.x + 3.0, c.y + 4.0),
    ];
    painter.add(Shape::convex_polygon(mountain, ink, Stroke::NONE));
    painter.circle_filled(pos2(c.x + 3.0, c.y - 2.0), 1.5, ink);
}

pub fn folder(painter: &Painter, c: Pos2, ink: Color32) {
    let shape = [
        (-7.0, -5.0),
        (-2.0, -5.0),
        (-0.5, -3.0),
        (7.0, -3.0),
        (7.0, 6.0),
        (-7.0, 6.0),
    ];
    poly(painter, c, &shape, ink, true);
}

pub fn file(painter: &Painter, c: Pos2, ink: Color32) {
    let page = [
        (-5.0, -7.0),
        (2.0, -7.0),
        (5.0, -4.0),
        (5.0, 7.0),
        (-5.0, 7.0),
    ];
    poly(painter, c, &page, ink, true);
    poly(
        painter,
        c,
        &[(2.0, -7.0), (2.0, -4.0), (5.0, -4.0)],
        ink,
        false,
    );
}

pub fn pencil(painter: &Painter, c: Pos2, ink: Color32) {
    painter.line_segment(
        [pos2(c.x + 5.5, c.y - 5.5), pos2(c.x - 2.5, c.y + 2.5)],
        Stroke::new(3.5, ink),
    );
    let tip = vec![
        pos2(c.x - 3.8, c.y + 1.2),
        pos2(c.x - 1.2, c.y + 3.8),
        pos2(c.x - 6.0, c.y + 6.0),
    ];
    painter.add(Shape::convex_polygon(tip, ink, Stroke::NONE));
}

pub fn star(painter: &Painter, c: Pos2, ink: Color32) {
    let point = |r: f32, deg: f32| {
        let a = deg.to_radians();
        pos2(c.x + r * a.cos(), c.y + 0.5 + r * a.sin())
    };
    let corners: Vec<f32> = steps(5).take(5).map(|t| -90.0 + 360.0 * t).collect();
    let inner: Vec<Pos2> = corners.iter().map(|&a| point(2.9, a + 36.0)).collect();
    painter.add(Shape::convex_polygon(inner.clone(), ink, Stroke::NONE));
    for (k, &a) in corners.iter().enumerate() {
        let before = inner[(k + 4) % 5];
        let tip = vec![before, point(7.0, a), inner[k]];
        painter.add(Shape::convex_polygon(tip, ink, Stroke::NONE));
    }
}

pub fn download(painter: &Painter, c: Pos2, ink: Color32) {
    line(painter, pos2(c.x, c.y - 7.0), pos2(c.x, c.y + 0.5), ink);
    let head = vec![
        pos2(c.x - 3.5, c.y - 0.5),
        pos2(c.x + 3.5, c.y - 0.5),
        pos2(c.x, c.y + 3.5),
    ];
    painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
    let tray = [(-6.5, 2.5), (-6.5, 6.5), (6.5, 6.5), (6.5, 2.5)];
    poly(painter, c, &tray, ink, false);
}

/// The share sheet's icon: an arrow rising out of an open box.
pub fn share(painter: &Painter, c: Pos2, ink: Color32) {
    line(painter, pos2(c.x, c.y - 4.5), pos2(c.x, c.y + 3.0), ink);
    let head = vec![
        pos2(c.x - 3.5, c.y - 4.0),
        pos2(c.x + 3.5, c.y - 4.0),
        pos2(c.x, c.y - 8.0),
    ];
    painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
    let tray = [
        (-3.5, -1.0),
        (-6.5, -1.0),
        (-6.5, 6.5),
        (6.5, 6.5),
        (6.5, -1.0),
        (3.5, -1.0),
    ];
    poly(painter, c, &tray, ink, false);
}

pub fn drive(painter: &Painter, c: Pos2, ink: Color32) {
    let body = Rect::from_min_max(pos2(c.x - 4.0, c.y - 2.0), pos2(c.x + 4.0, c.y + 7.0));
    painter.rect_filled(body, 1.0, ink);
    let plug = Rect::from_min_max(pos2(c.x - 2.8, c.y - 7.0), pos2(c.x + 2.8, c.y - 2.0));
    outline(painter, plug, ink);
    for dx in [-0.9, 0.9] {
        let hole = Rect::from_center_size(pos2(c.x + dx, c.y - 4.6), vec2(1.0, 1.4));
        painter.rect_filled(hole, 0.0, ink);
    }
}

// The icons of the mixer's panel.

pub fn crossfader(painter: &Painter, c: Pos2, ink: Color32) {
    line(painter, pos2(c.x - 7.0, c.y), pos2(c.x + 7.0, c.y), ink);
    painter.rect_filled(
        Rect::from_center_size(pos2(c.x - 2.0, c.y), vec2(4.0, 10.0)),
        0.0,
        ink,
    );
}

/// A ring at each of `at` (offsets from the centre).
pub fn units(painter: &Painter, c: Pos2, ink: Color32, at: &[(f32, f32)]) {
    for &(dx, dy) in at {
        painter.circle_stroke(pos2(c.x + dx, c.y + dy), 2.8, Stroke::new(LINE, ink));
    }
}

/// Two rings overlapping side by side: left and right.
pub fn stereo(painter: &Painter, c: Pos2, ink: Color32) {
    for dx in [-2.5, 2.5] {
        painter.circle_stroke(pos2(c.x + dx, c.y), 4.0, Stroke::new(LINE, ink));
    }
}

// The icons of the deck's panel tabs.

pub fn move_arrows(painter: &Painter, c: Pos2, ink: Color32) {
    line(painter, pos2(c.x - 5.0, c.y), pos2(c.x + 5.0, c.y), ink);
    for side in [-1.0, 1.0] {
        let tip = pos2(c.x + side * 7.0, c.y);
        let head = vec![
            tip,
            pos2(c.x + side * 3.0, c.y - 4.0),
            pos2(c.x + side * 3.0, c.y + 4.0),
        ];
        painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
    }
}

pub fn cue_marker(painter: &Painter, c: Pos2, ink: Color32) {
    line(painter, pos2(c.x, c.y - 2.0), pos2(c.x, c.y + 7.0), ink);
    let head = vec![
        pos2(c.x - 5.0, c.y - 7.0),
        pos2(c.x + 5.0, c.y - 7.0),
        pos2(c.x, c.y - 1.0),
    ];
    painter.add(Shape::convex_polygon(head, ink, Stroke::NONE));
}

pub fn beat_grid(painter: &Painter, c: Pos2, ink: Color32) {
    line(
        painter,
        pos2(c.x - 7.0, c.y + 6.0),
        pos2(c.x + 7.0, c.y + 6.0),
        ink,
    );
    for (i, dx) in [-5.5_f32, -1.8, 1.8, 5.5].into_iter().enumerate() {
        let top = if i == 0 { -7.0 } else { -3.0 };
        line(
            painter,
            pos2(c.x + dx, c.y + top),
            pos2(c.x + dx, c.y + 6.0),
            ink,
        );
    }
}

pub fn chevron(painter: &Painter, c: Pos2, ink: Color32, side: f32) {
    let to = |x: f32, y: f32| pos2(c.x + side * x, c.y + y);
    line(painter, to(-2.5, -6.0), to(2.5, 0.0), ink);
    line(painter, to(2.5, 0.0), to(-2.5, 6.0), ink);
}

pub fn chevron_down(painter: &Painter, c: Pos2, ink: Color32) {
    line(
        painter,
        pos2(c.x - 6.0, c.y - 2.5),
        pos2(c.x, c.y + 2.5),
        ink,
    );
    line(
        painter,
        pos2(c.x, c.y + 2.5),
        pos2(c.x + 6.0, c.y - 2.5),
        ink,
    );
}

pub fn cards(painter: &Painter, c: Pos2, ink: Color32) {
    outline(
        painter,
        Rect::from_min_max(pos2(c.x - 3.0, c.y - 7.0), pos2(c.x + 7.0, c.y + 3.0)),
        ink,
    );
    outline(
        painter,
        Rect::from_min_max(pos2(c.x - 7.0, c.y - 3.0), pos2(c.x + 3.0, c.y + 7.0)),
        ink,
    );
}
