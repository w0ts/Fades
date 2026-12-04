//! How knobs and faders respond to the pointer: the rules, kept apart from
//! the drawing so every control (old widgets and toolkit) moves the same way.

use std::f32::consts::PI;
use std::ops::RangeInclusive;

use eframe::egui::{Response, Ui, Vec2};

/// Pixels of vertical drag that sweep a knob through its whole range.
pub const KNOB_DRAG_PIXELS: f32 = 160.0;
/// Share of the normal speed while Shift is held, for fine moves.
pub const FINE: f32 = 0.2;
/// Knob angle (radians, clockwise from 3 o'clock) at the start of the range.
pub const START_ANGLE: f32 = 0.75 * PI;
/// Angle a knob turns through from the start to the end of its range.
pub const SWEEP: f32 = 1.5 * PI;

/// The value after a drag of `delta` pixels (positive = down) on a control
/// whose whole range spans `span` pixels.
pub fn dragged(value: f32, delta: f32, span: f32, range: &RangeInclusive<f32>, fine: bool) -> f32 {
    let (min, max) = (*range.start(), *range.end());
    let speed = if fine { FINE } else { 1.0 };
    (value - delta / span * (max - min) * speed).clamp(min, max)
}

/// Where `value` sits in `range`, from 0 to 1.
pub fn fraction(value: f32, range: &RangeInclusive<f32>) -> f32 {
    let (min, max) = (*range.start(), *range.end());
    if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The fraction a value arc starts from: the zero of a range that spans
/// both signs (pan, a bipolar filter), else its start.
pub fn arc_origin(range: &RangeInclusive<f32>) -> f32 {
    let (min, max) = (*range.start(), *range.end());
    if min < 0.0 && max > 0.0 {
        -min / (max - min)
    } else {
        0.0
    }
}

/// The knob angle for a fraction of its range.
pub fn angle(fraction: f32) -> f32 {
    START_ANGLE + fraction * SWEEP
}

/// Which pointer movement turns a control up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Up raises (knobs, vertical faders).
    Vertical,
    /// Right raises (crossfader).
    Horizontal,
}

impl Axis {
    /// A pointer movement as a drag delta for [`dragged`] (positive lowers).
    pub fn delta(self, movement: Vec2) -> f32 {
        match self {
            Self::Vertical => movement.y,
            Self::Horizontal => -movement.x,
        }
    }
}

/// Applies the pointer to a control: drag (Shift for fine), double-click
/// back to `default`. Marks the response changed when the value moved.
pub fn interact(
    ui: &Ui,
    response: &mut Response,
    value: &mut f32,
    range: &RangeInclusive<f32>,
    default: f32,
    (span, axis): (f32, Axis),
) {
    let before = *value;
    if response.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        *value = dragged(*value, axis.delta(response.drag_delta()), span, range, fine);
    }
    if response.double_clicked() {
        *value = default;
    }
    *value = value.clamp(*range.start(), *range.end());
    if (*value - before).abs() > f32::EPSILON {
        response.mark_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_up_raises_and_shift_slows_it_down() {
        let r = 0.0..=1.0;
        assert!((dragged(0.5, -80.0, 160.0, &r, false) - 1.0).abs() < 1e-6);
        assert!((dragged(0.5, 80.0, 160.0, &r, false)).abs() < 1e-6);
        assert!((dragged(0.5, -80.0, 160.0, &r, true) - 0.6).abs() < 1e-6);
        assert!((dragged(0.9, -500.0, 160.0, &r, false) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn dragging_scales_with_the_range() {
        let r = -1.0..=1.0;
        assert!((dragged(0.0, -40.0, 160.0, &r, false) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn fractions_and_arc_origins() {
        assert!((fraction(0.0, &(-1.0..=1.0)) - 0.5).abs() < 1e-6);
        assert!((fraction(5.0, &(0.0..=1.0)) - 1.0).abs() < 1e-6);
        assert!(fraction(1.0, &(1.0..=1.0)).abs() < 1e-6);
        assert!((arc_origin(&(-1.0..=1.0)) - 0.5).abs() < 1e-6);
        assert!(arc_origin(&(0.0..=2.0)).abs() < 1e-6);
    }

    #[test]
    fn up_and_right_both_raise() {
        let r = 0.0..=1.0;
        let up = Axis::Vertical.delta(Vec2::new(0.0, -16.0));
        let right = Axis::Horizontal.delta(Vec2::new(16.0, 0.0));
        assert!(dragged(0.5, up, 160.0, &r, false) > 0.5);
        assert!(dragged(0.5, right, 160.0, &r, false) > 0.5);
    }

    #[test]
    fn the_knob_turns_three_quarters_of_a_circle() {
        assert!((angle(0.0) - START_ANGLE).abs() < 1e-6);
        assert!((angle(1.0) - angle(0.0) - 1.5 * PI).abs() < 1e-6);
    }
}
