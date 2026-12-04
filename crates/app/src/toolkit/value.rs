//! While a control moves, its value shows in a small tag above it.

use std::ops::RangeInclusive;

use eframe::egui::{
    Align2, CornerRadius, LayerId, Order, Rect, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::{palette, sans};

/// How a control writes its value.
pub type Readout<'a> = Box<dyn Fn(f32) -> String + 'a>;

/// The value as a percentage: signed for a range around zero.
pub fn percent(value: f32, range: &RangeInclusive<f32>) -> String {
    let (start, end) = (*range.start(), *range.end());
    if start < 0.0 && end > 0.0 {
        let share = if value < 0.0 {
            value / -start
        } else {
            value / end
        };
        format!("{:+.0}%", share * 100.0)
    } else {
        let span = (end - start).max(f32::EPSILON);
        format!("{:.0}%", (value - start) / span * 100.0)
    }
}

/// A level in decibels: `+3.0 dB`, `-∞ dB` for silence.
pub fn decibels(db: f32) -> String {
    if db.is_finite() {
        format!("{db:+.1} dB")
    } else {
        "-∞ dB".to_owned()
    }
}

/// A gain factor in decibels.
pub fn gain(factor: f32) -> String {
    decibels(20.0 * factor.max(0.0).log10())
}

/// A frequency: `300 Hz`, `1.2 kHz`.
pub fn hertz(hz: f64) -> String {
    if hz < 1000.0 {
        format!("{hz:.0} Hz")
    } else {
        format!("{:.1} kHz", hz / 1000.0)
    }
}

/// Draws `text` in a tag just above `control`, over everything else.
pub fn show(ui: &Ui, control: Rect, text: &str) {
    let p = palette();
    let layer = LayerId::new(Order::Tooltip, ui.auto_id_with("control value"));
    let painter = ui.ctx().layer_painter(layer);
    let galley = painter.layout_no_wrap(text.to_owned(), sans(11.0), p.text);
    let size = galley.size() + vec2(10.0, 6.0);
    let above = pos2(control.center().x, control.top() - 3.0 - size.y / 2.0);
    let at = if above.y - size.y / 2.0 < ui.ctx().content_rect().top() {
        pos2(control.center().x, control.bottom() + 3.0 + size.y / 2.0)
    } else {
        above
    };
    let tag = Rect::from_center_size(at, size);
    painter.rect_filled(tag, CornerRadius::same(3), p.window);
    painter.rect_stroke(
        tag,
        CornerRadius::same(3),
        Stroke::new(1.0, p.text_faint),
        StrokeKind::Inside,
    );
    painter.text(
        tag.center(),
        Align2::CENTER_CENTER,
        text,
        sans(11.0),
        p.text,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_are_signed_around_zero() {
        assert_eq!(percent(0.5, &(0.0..=1.0)), "50%");
        assert_eq!(percent(-0.25, &(-1.0..=1.0)), "-25%");
        assert_eq!(percent(1.0, &(-1.0..=1.0)), "+100%");
        assert_eq!(percent(0.0, &(-1.0..=1.0)), "+0%");
    }

    #[test]
    fn frequencies_switch_to_kilohertz() {
        assert_eq!(hertz(300.4), "300 Hz");
        assert_eq!(hertz(1_234.0), "1.2 kHz");
    }

    #[test]
    fn levels_read_in_decibels() {
        assert_eq!(decibels(3.04), "+3.0 dB");
        assert_eq!(decibels(f32::NEG_INFINITY), "-∞ dB");
        assert_eq!(gain(1.0), "+0.0 dB");
        assert_eq!(gain(0.0), "-∞ dB");
        assert_eq!(gain(0.5), "-6.0 dB");
    }
}
