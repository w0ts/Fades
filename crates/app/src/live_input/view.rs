//! Draws a live input deck's view: the trim knob, the level meter (peak
//! bars as on the mixer, an RMS line across them, a clip light), then the
//! spectrum and the scope with their switches.

use eframe::egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::analyser::{self, BANDS, Spectrum};
use super::{Drawn, LiveView, TRIM_MAX_DB, TRIM_MIN_DB, TRIM_STEP_DB};
use crate::deck_view::DeckView;
use crate::i18n::tr;
use crate::theme::{self, Theme};
use crate::toolkit::{self, Knob, knob::Caption};

/// The meter's two bars with their gap, as `widgets::meter` draws them.
const METER_WIDTH: f32 = 10.0;
const CLIP_LIGHT: f32 = 5.0;
const SWITCH_TEXT: f32 = 9.0;
const SWITCH_HEIGHT: f32 = 15.0;
/// The scope's share of the width when both show.
const SCOPE_SHARE: f32 = 0.38;
/// The place a folded deck's caption takes above its view.
const CAPTION: f32 = 18.0;

impl DeckView {
    /// The live input's view, `height` tall across the width left: in the
    /// deck's big view, or in its overview row when it has none.
    pub(crate) fn live_input_view(&mut self, ui: &mut Ui, height: f32) {
        let size = vec2(ui.available_width(), height);
        let deck = self.index;
        match self.live_view.as_deref_mut() {
            Some(view) => show(ui, view, deck, size),
            None => {
                ui.allocate_exact_size(size, Sense::hover());
            }
        }
    }
}

/// The view in the place a live C or D leaves in its row (`place`), under
/// the place's caption: where that caption goes.
pub(crate) fn folded(deck: &mut DeckView, ui: &mut Ui, place: Rect) -> Pos2 {
    let index = deck.index;
    let Some(view) = deck.live_view.as_deref_mut() else {
        return place.center();
    };
    let area = Rect::from_min_max(pos2(place.left(), place.top() + CAPTION), place.max).shrink(6.0);
    if area.height() < 30.0 {
        return place.center();
    }
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        show(ui, view, index, area.size());
    });
    pos2(place.center().x, place.top() + CAPTION / 2.0)
}

fn show(ui: &mut Ui, view: &mut LiveView, deck: usize, size: Vec2) {
    view.analyse();
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let t = theme::get(ui.ctx());
    let inner = rect.shrink(if rect.height() < 60.0 { 2.0 } else { 4.0 });
    let knob = trim_knob(ui, view, inner);
    let meter = Rect::from_min_size(
        pos2(knob.right() + 2.0, inner.top()),
        vec2(METER_WIDTH, inner.height()),
    );
    level_meter(ui, view, meter, &t);
    let area = Rect::from_min_max(pos2(meter.right() + 6.0, inner.top()), inner.max);
    view.drawn = Some(Drawn {
        knob,
        meter,
        spectrum: None,
        scope: None,
    });
    if area.width() < 24.0 {
        return;
    }
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, t.well);
    let colour = t.deck(deck);
    let show = view.settings.show;
    let (spectrum_rect, scope_rect) = match (show.spectrum(), show.scope()) {
        (true, true) => {
            let split = area.right() - area.width() * SCOPE_SHARE;
            (
                Some(Rect::from_min_max(
                    area.min,
                    pos2(split - 2.0, area.bottom()),
                )),
                Some(Rect::from_min_max(pos2(split + 2.0, area.top()), area.max)),
            )
        }
        (true, false) => (Some(area), None),
        _ => (None, Some(area)),
    };
    if let Some(r) = spectrum_rect {
        draw_spectrum(&painter, r, view.spectrum(), colour, &t);
    }
    if let Some(r) = scope_rect {
        if spectrum_rect.is_some() {
            painter.rect_filled(
                Rect::from_min_max(pos2(r.left() - 2.0, r.top()), pos2(r.left(), r.bottom())),
                0.0,
                t.base,
            );
        }
        draw_scope(&painter, r, view.scope_trace(), colour, &t);
    }
    if view.shown().silent() {
        painter.text(
            area.center(),
            Align2::CENTER_CENTER,
            tr("NO SIGNAL"),
            FontId::monospace(10.0),
            t.text_faint,
        );
    }
    switches(ui, view, area);
    view.drawn = Some(Drawn {
        knob,
        meter,
        spectrum: spectrum_rect,
        scope: scope_rect,
    });
}

/// The trim knob at the left of `inner`, in the place it takes.
fn trim_knob(ui: &mut Ui, view: &mut LiveView, inner: Rect) -> Rect {
    let (_, caption) = Caption::Compact.size();
    let diameter = (inner.height() - caption).clamp(20.0, 44.0);
    let width = toolkit::knob::width(diameter);
    let place = Rect::from_min_size(inner.min, vec2(width, inner.height()));
    let mut settings = view.settings;
    let mut trim = settings.trim_db();
    ui.put(
        place,
        Knob::new(&mut trim, TRIM_MIN_DB..=TRIM_MAX_DB, 0.0, tr("TRIM"))
            .diameter(diameter)
            .caption(Caption::Compact)
            .arc(toolkit::palette().sound)
            .readout(|db| format!("{db:+.1} dB"))
            .steps(|db, up| {
                let next = if up {
                    db + TRIM_STEP_DB
                } else {
                    db - TRIM_STEP_DB
                };
                next.round().clamp(TRIM_MIN_DB, TRIM_MAX_DB)
            }),
    )
    .on_hover_text(tr("Input trim"));
    if trim.to_bits() != settings.trim_db().to_bits() {
        settings.trim_db = trim;
        view.edit(settings);
    }
    place
}

/// Peak bars as on the mixer, an RMS line across each, the clip light on
/// top.
fn level_meter(ui: &mut Ui, view: &LiveView, rect: Rect, t: &Theme) {
    let shown = view.shown();
    let light = Rect::from_min_size(rect.min, vec2(rect.width(), CLIP_LIGHT));
    let lit = if shown.clip {
        t.danger
    } else {
        t.danger.gamma_multiply(0.15)
    };
    ui.painter().rect_filled(light, 0.0, lit);
    let bars = Rect::from_min_max(pos2(rect.left(), light.bottom() + 2.0), rect.max);
    let response = ui
        .scope_builder(UiBuilder::new().max_rect(bars), |ui| {
            crate::widgets::meter(ui, &shown.peak, bars.height())
        })
        .inner;
    let drawn = response.rect;
    let painter = ui.painter();
    for (side, &rms) in shown.rms.iter().enumerate() {
        let f = analyser::meter_fraction(rms);
        if f <= 0.0 {
            continue;
        }
        let y = drawn.bottom() - drawn.height() * f;
        let x = drawn.left() + 6.0 * side as f32;
        painter.line_segment(
            [pos2(x - 0.5, y), pos2(x + 4.5, y)],
            Stroke::new(1.5, t.text),
        );
    }
    let db = |level: f32| analyser::to_db(level).max(-99.0);
    response.on_hover_text(format!(
        "{} {:+.1} / {:+.1} dB · RMS {:+.1} / {:+.1} dB",
        tr("Peak"),
        db(shown.peak[0]),
        db(shown.peak[1]),
        db(shown.rms[0]),
        db(shown.rms[1]),
    ));
}

/// Bars per band on a log frequency scale, each band's held peak as a line.
fn draw_spectrum(painter: &Painter, rect: Rect, spectrum: &Spectrum, colour: Color32, t: &Theme) {
    for hz in [100.0, 1_000.0, 10_000.0] {
        let x = rect.left() + rect.width() * analyser::frequency_fraction(hz);
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, t.border),
        );
    }
    let band = rect.width() / BANDS as f32;
    let gap = if band > 3.0 { 1.0 } else { 0.0 };
    let fill = colour.gamma_multiply(0.75);
    for b in 0..BANDS {
        let x0 = rect.left() + band * b as f32;
        let x1 = x0 + band - gap;
        let y = |db: f32| rect.bottom() - rect.height() * analyser::spectrum_fraction(db);
        let top = y(spectrum.bars[b]);
        if top < rect.bottom() {
            painter.rect_filled(
                Rect::from_min_max(pos2(x0, top), pos2(x1, rect.bottom())),
                0.0,
                fill,
            );
        }
        let hold = y(spectrum.holds[b].db);
        if hold < rect.bottom() - 0.5 {
            painter.line_segment([pos2(x0, hold), pos2(x1, hold)], Stroke::new(1.0, t.text));
        }
    }
}

/// The trace, one column per point of width: each column spans the samples
/// that fall in it, joined to the column before.
fn draw_scope(painter: &Painter, rect: Rect, trace: &[f32], colour: Color32, t: &Theme) {
    let mid = rect.center().y;
    painter.line_segment(
        [pos2(rect.left(), mid), pos2(rect.right(), mid)],
        Stroke::new(1.0, t.border),
    );
    if trace.is_empty() {
        return;
    }
    let half = rect.height() * 0.5 * 0.95;
    let y = |x: f32| mid - x.clamp(-1.0, 1.0) * half;
    let columns = rect.width().floor().max(1.0) as usize;
    let per = trace.len() as f32 / columns as f32;
    let stroke = Stroke::new(1.5, colour);
    let mut last = trace[0];
    for c in 0..columns {
        let from = ((c as f32 * per) as usize).min(trace.len() - 1);
        let to = (((c + 1) as f32 * per) as usize).clamp(from + 1, trace.len());
        let (lo, hi) = trace[from..to]
            .iter()
            .fold((last, last), |(lo, hi), &x| (lo.min(x), hi.max(x)));
        last = trace[to - 1];
        let x = rect.left() + c as f32 + 0.5;
        painter.line_segment([pos2(x, y(hi) - 0.5), pos2(x, y(lo) + 0.5)], stroke);
    }
}

/// SPEC and SCOPE in the analysers' top right corner.
fn switches(ui: &mut Ui, view: &mut LiveView, area: Rect) {
    let p = toolkit::palette();
    let mut settings = view.settings;
    let mut right = area.right() - 2.0;
    for (text, spectrum) in [(tr("SCOPE"), false), (tr("SPEC"), true)] {
        let width = toolkit::button::width(ui, text, SWITCH_TEXT);
        let place = Rect::from_min_size(
            pos2(right - width, area.top() + 2.0),
            vec2(width, SWITCH_HEIGHT),
        );
        right = place.left() - 2.0;
        let on = if spectrum {
            settings.show.spectrum()
        } else {
            settings.show.scope()
        };
        let clicked = ui
            .put(
                place,
                toolkit::Button::new(text)
                    .lit(on)
                    .color(p.lit)
                    .text_size(SWITCH_TEXT)
                    .size(place.size()),
            )
            .clicked();
        if clicked {
            settings.show = settings.show.toggled(spectrum);
        }
    }
    view.edit(settings);
}
