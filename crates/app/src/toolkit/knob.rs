//! A hardware-like knob: a raised cap with a white pointer, an optional
//! value arc in colour around it, and a small label underneath.

use std::ops::RangeInclusive;

use eframe::egui::{Align2, Color32, Response, Sense, Shape, Stroke, Ui, Widget, pos2, vec2};

use super::{arc, drag, palette, sans};

const RING: f32 = 2.0;
/// The knob's proportions, as shares of its diameter: the ring's width, the
/// cap's radius, the pointer's width.
const RING_SHARE: f32 = 0.09;
const BODY_SHARE: f32 = 0.335;
const POINTER_SHARE: f32 = 0.07;
const RING_TRACK: Color32 = Color32::from_rgb(0x4A, 0x4A, 0x4C);
const BODY_RIM: Color32 = Color32::from_rgb(0x44, 0x44, 0x46);
const BODY: Color32 = Color32::from_rgb(0x3C, 0x3C, 0x3E);
const BODY_HOT: Color32 = Color32::from_rgb(0x48, 0x48, 0x4A);
const POINTER: Color32 = Color32::from_rgb(0xDC, 0xDC, 0xDC);
/// Room on each side of the knob, so neighbouring knobs do not touch.
const SIDE: f32 = 5.0;

/// How a knob's name is shown under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caption {
    Full,
    /// Smaller, for short mixers.
    Compact,
    /// No name (shown elsewhere, or none needed).
    None,
}

impl Caption {
    /// Text size and the height reserved under the knob.
    pub const fn size(self) -> (f32, f32) {
        match self {
            Self::Full => (9.0, 12.0),
            Self::Compact => (7.5, 10.0),
            Self::None => (0.0, 2.0),
        }
    }
}

/// A knob's diameter unless it sets its own.
pub const DIAMETER: f32 = 30.0;

/// The width a knob of `diameter` takes, for layouts that reserve room.
pub const fn width(diameter: f32) -> f32 {
    diameter + 2.0 * SIDE
}

pub struct Knob<'a> {
    value: &'a mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    label: &'a str,
    arc: Option<Color32>,
    /// How much of the arc is lit, as a meter; all of it when none.
    meter: Option<f32>,
    diameter: f32,
    caption: Caption,
    readout: Option<super::value::Readout<'a>>,
    step: Option<Step<'a>>,
}

/// The value one step down (`up` false) or up from a value.
pub type Step<'a> = Box<dyn Fn(f32, bool) -> f32 + 'a>;

/// Knobs smaller than this have no − and +.
const STEP_MIN_DIAMETER: f32 = 24.0;

/// One percent of the range up or down, onto whole percents: the step of
/// a knob that does not set its own.
pub fn percent_step(value: f32, range: &RangeInclusive<f32>, up: bool) -> f32 {
    let span = (range.end() - range.start()).max(f32::EPSILON);
    let at = (value - range.start()) / span * 100.0;
    let next = if up {
        (at + 1e-3).floor() + 1.0
    } else {
        (at - 1e-3).ceil() - 1.0
    };
    range.start() + next / 100.0 * span
}

impl<'a> Knob<'a> {
    pub fn new(
        value: &'a mut f32,
        range: RangeInclusive<f32>,
        default: f32,
        label: &'a str,
    ) -> Self {
        Self {
            value,
            range,
            default,
            label,
            arc: None,
            meter: None,
            diameter: DIAMETER,
            caption: Caption::Full,
            readout: None,
            step: None,
        }
    }

    /// Small − and + at the top corners; each click moves one `step`.
    pub fn steps(mut self, step: impl Fn(f32, bool) -> f32 + 'a) -> Self {
        self.step = Some(Box::new(step));
        self
    }

    /// How the value reads while the knob turns; a percentage otherwise.
    pub fn readout(mut self, readout: impl Fn(f32) -> String + 'a) -> Self {
        self.readout = Some(Box::new(readout));
        self
    }

    /// Draws the value as an arc in `color` (effects, gain).
    pub fn arc(mut self, color: Color32) -> Self {
        self.arc = Some(color);
        self
    }

    /// The arc doubles as a meter: dim, and lit up to `share` of it (0 to
    /// 1), so a full meter reaches the value.
    pub fn meter(mut self, share: Option<f32>) -> Self {
        self.meter = share;
        self
    }

    pub fn caption(mut self, caption: Caption) -> Self {
        self.caption = caption;
        self
    }

    pub fn diameter(mut self, diameter: f32) -> Self {
        self.diameter = diameter;
        self
    }
}

impl Knob<'_> {
    /// The − and + corners: a click steps the value. True while the
    /// pointer is on one, so the knob shows its value.
    fn step_buttons(&mut self, ui: &Ui, rect: eframe::egui::Rect, response: &mut Response) -> bool {
        let mut over = false;
        for (corner, up) in [
            (rect.left_top(), false),
            (rect.right_top() - vec2(10.0, 0.0), true),
        ] {
            let area = eframe::egui::Rect::from_min_size(corner - vec2(2.0, 2.0), vec2(12.0, 12.0));
            let id = response.id.with(("step", up));
            let step = ui.interact(area, id, Sense::click());
            over |= step.hovered();
            if step.clicked()
                && let Some(next) = &self.step
            {
                *self.value = next(*self.value, up).clamp(*self.range.start(), *self.range.end());
                response.mark_changed();
            }
        }
        over
    }
}

impl Widget for Knob<'_> {
    fn ui(mut self, ui: &mut Ui) -> Response {
        let p = palette();
        if self.diameter < STEP_MIN_DIAMETER {
            self.step = None;
        } else if self.step.is_none() {
            let range = self.range.clone();
            self.step = Some(Box::new(move |v, up| percent_step(v, &range, up)));
        }
        let (label_size, label_height) = self.caption.size();
        let width = width(self.diameter);
        let (rect, mut response) = ui.allocate_exact_size(
            vec2(width, self.diameter + label_height),
            Sense::click_and_drag(),
        );
        drag::interact(
            ui,
            &mut response,
            self.value,
            &self.range,
            self.default,
            (drag::KNOB_DRAG_PIXELS, drag::Axis::Vertical),
        );
        let stepping = self.step.is_some() && self.step_buttons(ui, rect, &mut response);

        let painter = ui.painter_at(rect.expand(2.0));
        let centre = pos2(rect.center().x, rect.top() + self.diameter / 2.0);
        let ring = (self.diameter * RING_SHARE).max(RING);
        let radius = self.diameter / 2.0 - ring / 2.0;
        let frac = drag::fraction(*self.value, &self.range);
        painter.add(Shape::line(
            arc(centre, radius, drag::angle(0.0), drag::angle(1.0)),
            Stroke::new(ring, RING_TRACK),
        ));
        if let Some(color) = self.arc {
            let zero = drag::arc_origin(&self.range);
            if (frac - zero).abs() > 0.002 {
                let (from, to) = (zero.min(frac), zero.max(frac));
                let part = |to, color| {
                    painter.add(Shape::line(
                        arc(centre, radius, drag::angle(from), drag::angle(to)),
                        Stroke::new(ring, color),
                    ));
                };
                match self.meter {
                    Some(share) => {
                        part(to, color.gamma_multiply(super::level::UNLIT));
                        if share > 0.0 {
                            part(eframe::egui::lerp(from..=to, share.min(1.0)), color);
                        }
                    }
                    None => part(to, color),
                }
            }
        }
        let active = response.hovered() || response.dragged();
        // A flat mid-grey cap with a slightly lighter rim, a dark gap to
        // the ring, and a short bright pointer from the rim inwards.
        let body = self.diameter * BODY_SHARE;
        painter.circle_filled(centre, body, BODY_RIM);
        painter.circle_filled(centre, body * 0.88, if active { BODY_HOT } else { BODY });
        let dir = vec2(drag::angle(frac).cos(), drag::angle(frac).sin());
        painter.line_segment(
            [centre + dir * (body * 0.25), centre + dir * (body - 0.5)],
            Stroke::new((self.diameter * POINTER_SHARE).max(2.0), POINTER),
        );
        let value = *self.value;
        let text = self
            .readout
            .as_ref()
            .map_or_else(|| super::value::percent(value, &self.range), |r| r(value));
        // While it moves, the knob shows its value where its name is.
        let moving = response.dragged() || response.is_pointer_button_down_on() || stepping;
        if self.caption != Caption::None && !self.label.is_empty() {
            let (shown, ink) = if moving {
                (text.clone(), p.text_dim)
            } else {
                (crate::i18n::tr(self.label).to_uppercase(), p.text)
            };
            painter.text(
                pos2(rect.center().x, rect.bottom()),
                Align2::CENTER_BOTTOM,
                shown,
                sans(label_size),
                ink,
            );
        } else if moving {
            super::value::show(ui, rect, &text);
        }
        if self.step.is_some() {
            for (x, glyph) in [(rect.left() + 3.0, "−"), (rect.right() - 3.0, "+")] {
                painter.text(
                    pos2(x, rect.top() + 3.0),
                    Align2::CENTER_CENTER,
                    glyph,
                    sans(10.0),
                    p.text_dim,
                );
            }
        }
        response.on_hover_text(format!("{}: {text}", crate::i18n::tr(self.label)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_step_is_one_whole_percent() {
        assert!((percent_step(0.5, &(0.0..=1.0), true) - 0.51).abs() < 1e-5);
        assert!((percent_step(0.505, &(0.0..=1.0), false) - 0.50).abs() < 1e-5);
        assert!(
            (percent_step(0.0, &(-1.0..=1.0), true) - 0.02).abs() < 1e-5,
            "1% of a range of 2"
        );
    }
}
