//! A long-throw fader: a thin slot, scale ticks and a raised cap with a
//! centre line. Vertical (channel, tempo) or horizontal (crossfader).

use std::ops::RangeInclusive;

use eframe::egui::{Color32, CornerRadius, Rect, Response, Sense, Stroke, Ui, Widget, pos2, vec2};

use super::{drag, palette};

const CAP_LENGTH: f32 = 13.0;
const CAP_WIDTH: f32 = 34.0;
/// How wide a vertical fader is (how tall a horizontal one).
pub const WIDTH: f32 = CAP_WIDTH;
/// The slot the cap runs in: near black with grey edges, the full length,
/// so the rail reads on the dark panels whatever the value.
const SLOT: f32 = 6.0;
/// The lit line inside the slot, from the start of the range to the cap.
const LIT: f32 = 2.0;
/// The slot's edges.
const SLOT_EDGE: Color32 = Color32::from_rgb(0x4A, 0x4A, 0x50);
/// A light grey cap, like a moulded fader knob, and its grip ridges.
/// The cap: its face, its lighter rim, the lit band across its middle and
/// the fine grooves on each side of the band.
const CAP_RIM: Color32 = Color32::from_rgb(0x4B, 0x4B, 0x4D);
const CAP_BAND: Color32 = Color32::from_rgb(0x68, 0x68, 0x6A);
const CAP_BAND_HOT: Color32 = Color32::from_rgb(0x80, 0x80, 0x82);
const GROOVE: Color32 = Color32::from_rgb(0x36, 0x36, 0x38);
const TICKS: usize = 10;

pub struct Fader<'a> {
    value: &'a mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    length: f32,
    horizontal: bool,
    lit: Option<eframe::egui::Color32>,
    ticks: bool,
    readout: Option<super::value::Readout<'a>>,
}

impl<'a> Fader<'a> {
    /// A vertical fader `length` pixels tall.
    pub fn new(value: &'a mut f32, range: RangeInclusive<f32>, default: f32, length: f32) -> Self {
        Self {
            value,
            range,
            default,
            length,
            horizontal: false,
            lit: None,
            ticks: true,
            readout: None,
        }
    }

    /// How the value reads while the fader moves; a percentage otherwise.
    pub fn readout(mut self, readout: impl Fn(f32) -> String + 'a) -> Self {
        self.readout = Some(Box::new(readout));
        self
    }

    /// Lights the slot from the start of the range up to the cap.
    pub fn lit(mut self, colour: eframe::egui::Color32) -> Self {
        self.lit = Some(colour);
        self
    }

    /// Without the scale ticks beside the slot.
    pub fn no_ticks(mut self) -> Self {
        self.ticks = false;
        self
    }

    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }
}

impl Widget for Fader<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let p = palette();
        let size = if self.horizontal {
            vec2(self.length, CAP_WIDTH)
        } else {
            vec2(CAP_WIDTH, self.length)
        };
        let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let travel = self.length - CAP_LENGTH;
        let axis = if self.horizontal {
            drag::Axis::Horizontal
        } else {
            drag::Axis::Vertical
        };
        drag::interact(
            ui,
            &mut response,
            self.value,
            &self.range,
            self.default,
            (travel, axis),
        );

        let painter = ui.painter_at(rect.expand(1.0));
        let frac = drag::fraction(*self.value, &self.range);
        // Position along the travel: 0 at the start of the range.
        let along = |f: f32| -> eframe::egui::Pos2 {
            let half = CAP_LENGTH / 2.0;
            if self.horizontal {
                pos2(rect.left() + half + travel * f, rect.center().y)
            } else {
                pos2(rect.center().x, rect.bottom() - half - travel * f)
            }
        };
        for i in (0..=TICKS).filter(|_| self.ticks) {
            let at = along(i as f32 / TICKS as f32);
            let long = if i % 5 == 0 { 6.0 } else { 3.5 };
            for side in [0.0, 1.0] {
                let (a, b) = if self.horizontal {
                    let y = if side > 0.0 {
                        rect.top()
                    } else {
                        rect.bottom()
                    };
                    let into = if side > 0.0 { long } else { -long };
                    (pos2(at.x, y), pos2(at.x, y + into))
                } else {
                    let x = if side > 0.0 {
                        rect.right()
                    } else {
                        rect.left()
                    };
                    let into = if side > 0.0 { -long } else { long };
                    (pos2(x, at.y), pos2(x + into, at.y))
                };
                painter.line_segment([a, b], Stroke::new(1.0, p.text_faint));
            }
        }
        let slot = Rect::from_two_pos(along(0.0), along(1.0)).expand(SLOT / 2.0);
        painter.rect(
            slot,
            CornerRadius::same(1),
            Color32::BLACK,
            Stroke::new(1.0, SLOT_EDGE),
            eframe::egui::StrokeKind::Inside,
        );
        if let Some(colour) = self.lit {
            let lit = Rect::from_two_pos(along(0.0), along(frac)).expand(LIT / 2.0);
            painter.rect_filled(lit, CornerRadius::ZERO, colour);
        }
        let cap_size = if self.horizontal {
            vec2(CAP_LENGTH, CAP_WIDTH - 4.0)
        } else {
            vec2(CAP_WIDTH - 4.0, CAP_LENGTH)
        };
        let cap = Rect::from_center_size(along(frac), cap_size);
        let active = response.hovered() || response.dragged();
        paint_cap(&painter, cap, self.horizontal, active);
        let value = *self.value;
        let text = self
            .readout
            .as_ref()
            .map_or_else(|| super::value::percent(value, &self.range), |r| r(value));
        if response.dragged() || response.is_pointer_button_down_on() {
            super::value::show(ui, cap, &text);
        }
        response.on_hover_text(text)
    }
}

/// The cap: light grey, lit a little at one end, with grip ridges across.
fn paint_cap(painter: &eframe::egui::Painter, cap: Rect, horizontal: bool, active: bool) {
    // A part of the cap from `from` to `to` (shares of its length along the
    // travel), inset by `inset` points across it.
    let part = |from: f32, to: f32, inset: f32| {
        if horizontal {
            Rect::from_min_max(
                pos2(cap.left() + cap.width() * from, cap.top() + inset),
                pos2(cap.left() + cap.width() * to, cap.bottom() - inset),
            )
        } else {
            Rect::from_min_max(
                pos2(cap.left() + inset, cap.top() + cap.height() * from),
                pos2(cap.right() - inset, cap.top() + cap.height() * to),
            )
        }
    };
    // Light rim, dark groove, bright band, dark groove, light rim.
    painter.rect_filled(cap, CornerRadius::same(1), CAP_RIM);
    painter.rect_filled(part(0.15, 0.85, 1.0), CornerRadius::ZERO, GROOVE);
    painter.rect_filled(
        part(0.31, 0.69, 1.0),
        CornerRadius::ZERO,
        if active { CAP_BAND_HOT } else { CAP_BAND },
    );
}
