//! A meter: a label and the current value over a bar, with the last
//! minute as a line under it. The colour follows the zone the value is in
//! (ok, warn, danger), from the palette's roles.

use eframe::egui::{Align2, Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::ink::Ink;
use super::level::filled;
use super::{Palette, Space, Type, digits, palette, sans};

/// How loaded something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Ok,
    Warn,
    Danger,
}

/// A load above this share is a warning.
const WARN_FROM: f32 = 0.7;
/// A load above this share is in danger.
const DANGER_FROM: f32 = 0.9;

impl Zone {
    /// The zone of a load, 0 (idle) to 1 (full).
    pub fn of(fraction: f32) -> Self {
        if fraction >= DANGER_FROM {
            Self::Danger
        } else if fraction >= WARN_FROM {
            Self::Warn
        } else {
            Self::Ok
        }
    }

    pub fn colour(self, p: &Palette) -> Color32 {
        match self {
            Self::Ok => p.play,
            Self::Warn => p.sound,
            Self::Danger => p.danger,
        }
    }
}

const BAR_HEIGHT: f32 = Space::L;
const LINE_HEIGHT: f32 = Space::PAGE + Space::L;
const LINE_WIDTH: f32 = 1.5;

/// The height of a meter without its history line.
pub const COMPACT_HEIGHT: f32 = Type::CAPTION + Space::XS + Space::S + BAR_HEIGHT;

/// What a meter shows. `text` and `label` are already translated.
pub struct Meter<'a, H: ExactSizeIterator<Item = f32>> {
    pub label: &'a str,
    pub text: &'a str,
    /// The value as a share of the full scale, 0 to 1.
    pub fraction: f32,
    /// The history, oldest first, in the same share of the scale.
    pub history: H,
}

impl<H: ExactSizeIterator<Item = f32>> Meter<'_, H> {
    /// The height of a meter.
    pub const HEIGHT: f32 =
        Type::CAPTION + Space::XS + Space::S + BAR_HEIGHT + Space::S + LINE_HEIGHT;

    /// Draws the label, the value and the bar only, where the history line
    /// has no room (a phone's column).
    pub fn show_compact(self, ui: &mut Ui, width: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, COMPACT_HEIGHT), Sense::hover());
        let colour = Zone::of(self.fraction).colour(palette());
        compact(ui, rect, (self.label, self.text), (self.fraction, colour));
    }

    /// Draws the meter in a slot of `width`.
    pub fn show(self, ui: &mut Ui, width: f32) {
        let p = palette();
        let head = Type::CAPTION + Space::XS;
        let size = vec2(width, Self::HEIGHT);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter_at(rect);
        let colour = Zone::of(self.fraction).colour(p);
        painter.text(
            rect.left_top(),
            Align2::LEFT_TOP,
            self.label,
            sans(Type::CAPTION),
            Ink::Dim.color(),
        );
        painter.text(
            rect.right_top(),
            Align2::RIGHT_TOP,
            self.text,
            digits(Type::CAPTION),
            Ink::Text.color(),
        );
        let bar = Rect::from_min_size(
            pos2(rect.left(), rect.top() + head + Space::S),
            vec2(width, BAR_HEIGHT),
        );
        painter.rect_filled(bar, 1.0, p.well);
        painter.rect_filled(filled(bar, self.fraction, true), 1.0, colour);
        let line = Rect::from_min_size(
            pos2(rect.left(), bar.bottom() + Space::S),
            vec2(width, LINE_HEIGHT),
        );
        painter.rect_filled(line, 1.0, p.well);
        let points = line_points(line, self.history);
        if points.len() >= 2 {
            painter.add(Shape::line(points, Stroke::new(LINE_WIDTH, colour)));
        }
    }
}

/// The `label` and the value `text` over a bar filled to `fraction` with
/// `colour`, from the top of `rect` ([`COMPACT_HEIGHT`] tall).
fn compact(ui: &Ui, rect: Rect, (label, text): (&str, &str), (fraction, colour): (f32, Color32)) {
    let p = palette();
    let painter = ui.painter_at(rect);
    painter.text(
        rect.left_top(),
        Align2::LEFT_TOP,
        label,
        sans(Type::CAPTION),
        Ink::Dim.color(),
    );
    painter.text(
        rect.right_top(),
        Align2::RIGHT_TOP,
        text,
        digits(Type::CAPTION),
        Ink::Text.color(),
    );
    let top = rect.top() + Type::CAPTION + Space::XS + Space::S;
    let bar = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), BAR_HEIGHT));
    painter.rect_filled(bar, 1.0, p.well);
    painter.rect_filled(filled(bar, fraction, true), 1.0, colour);
}

/// How far some work is, drawn as the compact meters are, in a place a
/// finger can tap: the share done (a full line, half as bright, when that is
/// not known).
pub fn progress(
    ui: &mut Ui,
    (label, text): (&str, &str),
    done: Option<f32>,
    width: f32,
) -> Response {
    let size = vec2(width, COMPACT_HEIGHT + 2.0 * Space::M);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let accent = palette().lit;
    let bar = done.map_or((1.0, accent.gamma_multiply(0.5)), |done| (done, accent));
    compact(ui, rect.shrink2(vec2(0.0, Space::M)), (label, text), bar);
    response
}

/// The characters a meter's value is made of.
const VALUE_CHARS: &str = "0123456789 .,%\u{2014}-kMGB/s";
/// The longest value, in characters.
const VALUE_LEN: usize = 8;

/// Makes the glyphs of every value a meter can show, once per screen scale,
/// so they are not made one by one while the values move. A glyph is made
/// for each quarter pixel it can start on, and where it starts follows its
/// place in the value: each character is laid out at each place.
pub fn warm(ui: &Ui) {
    let id = ui.make_persistent_id("meter glyphs made");
    let scale = ui.ctx().pixels_per_point();
    if ui.data(|d| d.get_temp::<f32>(id)) == Some(scale) {
        return;
    }
    for place in 0..VALUE_LEN {
        for c in VALUE_CHARS.chars() {
            // Only the glyphs it makes matter, not the layout itself.
            drop(ui.painter().layout_no_wrap(
                format!("{}{c}", " ".repeat(place)),
                digits(Type::CAPTION),
                Ink::Text.color(),
            ));
        }
    }
    ui.data_mut(|d| d.insert_temp(id, scale));
}

/// Where the history's points lie in `rect`: the newest at the right
/// edge, 0 at the bottom and 1 at the top.
fn line_points(rect: Rect, history: impl ExactSizeIterator<Item = f32>) -> Vec<Pos2> {
    let count = history.len();
    let inner = rect.shrink(Space::XS);
    history
        .enumerate()
        .map(|(i, v)| {
            let across = if count > 1 {
                i as f32 / (count - 1) as f32
            } else {
                1.0
            };
            pos2(
                inner.left() + inner.width() * across,
                inner.bottom() - inner.height() * v.clamp(0.0, 1.0),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_follow_the_load() {
        assert_eq!(Zone::of(0.0), Zone::Ok);
        assert_eq!(Zone::of(0.69), Zone::Ok);
        assert_eq!(Zone::of(0.7), Zone::Warn);
        assert_eq!(Zone::of(0.89), Zone::Warn);
        assert_eq!(Zone::of(0.9), Zone::Danger);
        assert_eq!(Zone::of(1.0), Zone::Danger);
    }

    #[test]
    fn the_newest_point_is_at_the_right_edge() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        let points = line_points(rect, [0.0_f32, 0.5, 1.0].into_iter());
        assert_eq!(points.len(), 3);
        let inner = rect.shrink(Space::XS);
        assert_eq!(points[0].x, inner.left());
        assert_eq!(points[2].x, inner.right());
        assert_eq!(points[0].y, inner.bottom());
        assert_eq!(points[2].y, inner.top());
    }

    #[test]
    fn a_value_off_the_scale_stays_in_the_slot() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        let points = line_points(rect, [-3.0_f32, 9.0].into_iter());
        assert!(points.iter().all(|p| rect.contains(*p)));
    }
}
