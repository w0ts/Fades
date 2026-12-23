//! Draws a live input deck's panel, left to right: the input picker over
//! the gain knob, the level meters before and after the gain (peak bars as
//! on the mixer, each with its clip light), the stereo spread, then the
//! spectrum and the scope, with the switches (STEREO, SPEC, SCOPE) that
//! show them. The signal is drawn blue, orange when high, red at clipping
//! (`super::zone`). Over them, when the panel is tall enough, runs the
//! waveform of what came in (drawn by the deck). An Overbridge deck's
//! panel has no picker, knob or meters: its waveform (what the box played)
//! runs over the spread and the analysers, or takes the whole panel with
//! all three switched off.

use eframe::egui::{
    Align2, FontId, Painter, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::analyser::{self, BANDS, Spectrum};
use super::zone::Zone;
use super::{DeckInput, Drawn, LiveView, TRIM_MAX_DB, TRIM_MIN_DB, TRIM_STEP_DB};
use crate::deck_view::DeckView;
use crate::i18n::tr;
use crate::theme::{self, Theme};
use crate::toolkit::Type;
use crate::toolkit::{self, Icon, Knob, knob::Caption};

const SWITCH_TEXT: f32 = 9.0;
const SWITCH_HEIGHT: f32 = 15.0;
/// An icon switch's width.
const ICON_SWITCH: f32 = 22.0;
/// The scope's share of the width when both show.
const SCOPE_SHARE: f32 = 0.38;
/// The place a folded deck's caption takes above its view.
const CAPTION: f32 = 18.0;
/// The input picker's button.
const PICKER: Vec2 = vec2(84.0, 22.0);
/// The panel stacks the picker over the knob from this height on; under
/// it they stand side by side.
const STACKED: f32 = 66.0;
/// Each meter's column, its name under it when the panel is this tall.
const METER_SLOT: f32 = 24.0;
const METER_NAMES: f32 = 60.0;
const NAME_LINE: f32 = 11.0;
/// The gain's dB under the knob, when there is room for it.
const READOUT_LINE: f32 = 12.0;
/// The stereo spread's largest side.
const SPREAD_MAX: f32 = 220.0;
/// Between the parts.
const SPACE: f32 = 6.0;
/// The narrowest the spectrum and scope area shows.
const AREA_LEAST: f32 = 40.0;
/// The panel's waveform: its share of the height, and the least height
/// left under it for the other parts.
const SCROLL_SHARE: f32 = 0.4;
const UNDER_SCROLL_LEAST: f32 = 40.0;

impl DeckView {
    /// The live input's panel, `height` tall across the width left: all
    /// the deck shows under its header.
    pub(crate) fn live_input_view(&mut self, ui: &mut Ui, height: f32) {
        if let Some(wave) = self.live_input_panel(ui, height) {
            wave_and_switches(self, ui, wave);
        }
    }

    /// The panel without its waveform: the place left for it, for the
    /// caller to fill (an Overbridge deck's stem lanes).
    pub(crate) fn live_input_panel(&mut self, ui: &mut Ui, height: f32) -> Option<Rect> {
        let size = vec2(ui.available_width(), height);
        if let Some(view) = self.live_view.as_deref_mut() {
            show(ui, view, size)
        } else {
            ui.allocate_exact_size(size, Sense::hover());
            None
        }
    }
}

/// The panel in the place a live C or D leaves in its row (`place`), under
/// the place's caption: where that caption goes.
pub(crate) fn folded(deck: &mut DeckView, ui: &mut Ui, place: Rect) -> Pos2 {
    let Some(view) = deck.live_view.as_deref_mut() else {
        return place.center();
    };
    let area = Rect::from_min_max(pos2(place.left(), place.top() + CAPTION), place.max).shrink(6.0);
    if area.height() < 30.0 {
        return place.center();
    }
    let wave = ui
        .scope_builder(UiBuilder::new().max_rect(area), |ui| {
            show(ui, view, area.size())
        })
        .inner;
    if let Some(wave) = wave {
        wave_and_switches(deck, ui, wave);
    }
    pos2(place.center().x, place.top() + CAPTION / 2.0)
}

/// An Overbridge panel's waveform in `wave` (the place `show` left), and
/// over it the switches when it shows alone.
fn wave_and_switches(deck: &mut DeckView, ui: &mut Ui, wave: Rect) {
    deck.paint_recording(ui, wave);
    deck.panel_switches(ui, wave);
}

impl DeckView {
    /// Over the panel's waveform place `wave`: the loop's switch (an
    /// Overbridge deck's) and the analysers' switches when the waveform
    /// shows alone: at its left over the one waveform, beside the loop's
    /// switch over the stem lanes (`lanes`, whose controls take the left;
    /// the User, 2026-12-23).
    pub(crate) fn panel_switches(&mut self, ui: &mut Ui, wave: Rect) {
        let Some(view) = self.live_view.as_deref_mut() else {
            return;
        };
        let placed = if view.from_box {
            // Always in one place, as icons: left of LOOP at the top right
            // (the User, 2026-12-23).
            let beside = loop_switch(ui, view, wave);
            let area = Rect::from_x_y_ranges(wave.left()..=beside.left() - 2.0, wave.y_range());
            Some(icon_switches(ui, view, area))
        } else {
            view.settings
                .only_waveform()
                .then(|| switches(ui, view, wave, true))
        };
        if let (Some(placed), Some(drawn)) = (placed, &mut view.drawn) {
            drawn.switches = Some(placed);
        }
    }
}

/// Where the panel's parts go in `inner`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Parts {
    picker: Rect,
    /// The knob's column: the knob, its dB under it when `readout`.
    knob: Rect,
    readout: bool,
    raw: Rect,
    meter: Rect,
    /// The meters' names under them.
    names: bool,
    spread: Option<Rect>,
    area: Option<Rect>,
}

/// The parts of a panel in `inner`: in a tall one the picker over the
/// knob, in a short one beside it; the meters; when `stereo`, the spread
/// as a square as tall as the panel (smaller when the width is short); the
/// analysers in the rest.
fn parts(inner: Rect, stereo: bool) -> Parts {
    let (_, caption) = Caption::Compact.size();
    let h = inner.height();
    let stacked = h >= STACKED;
    let (picker, knob) = if stacked {
        let picker = Rect::from_min_size(inner.min, PICKER);
        let knob = Rect::from_min_max(
            pos2(inner.left(), picker.bottom() + 4.0),
            pos2(picker.right(), inner.bottom()),
        );
        (picker, knob)
    } else {
        let size = vec2(PICKER.x, PICKER.y.min(h));
        let picker = Rect::from_min_size(pos2(inner.left(), inner.center().y - size.y / 2.0), size);
        let diameter = (h - caption).clamp(16.0, 44.0);
        let knob = Rect::from_min_size(
            pos2(picker.right() + 4.0, inner.top()),
            vec2(toolkit::knob::width(diameter), h),
        );
        (picker, knob)
    };
    let readout = stacked && knob.height() - READOUT_LINE - caption >= 24.0;
    meters_and_analysers(inner, stereo, picker, knob, readout, 2.0)
}

/// An Overbridge panel's parts in `inner`: no meter (its waveform shows
/// the level), the spread and the analysers from the left edge as in an
/// input's panel.
fn box_parts(inner: Rect, stereo: bool) -> Parts {
    let start = Rect::from_min_size(pos2(inner.left() - 2.0 * SPACE, inner.top()), Vec2::ZERO);
    meters_and_analysers(inner, stereo, start, start, false, 0.0)
}

/// The meters after `knob` (`count` of them: raw then gain, or one), the
/// spread and the analysers in the rest of `inner`.
fn meters_and_analysers(
    inner: Rect,
    stereo: bool,
    picker: Rect,
    knob: Rect,
    readout: bool,
    count: f32,
) -> Parts {
    let h = inner.height();
    let names = h >= METER_NAMES;
    let bars_bottom = if names {
        inner.bottom() - NAME_LINE
    } else {
        inner.bottom()
    };
    let slot = |n: f32| {
        let left = knob.right() + SPACE + n * METER_SLOT;
        let x = left + (METER_SLOT - crate::clip_meter::WIDTH) / 2.0;
        Rect::from_min_max(
            pos2(x, inner.top()),
            pos2(x + crate::clip_meter::WIDTH, bars_bottom),
        )
    };
    let (raw, meter) = (slot(count - 2.0), slot(count - 1.0));
    let after_meters = knob.right() + SPACE + count * METER_SLOT + SPACE;
    let room = inner.right() - after_meters;
    let side = h.min(SPREAD_MAX).min(room / 2.0);
    let spread = (stereo && side >= 24.0).then(|| {
        Rect::from_min_size(
            pos2(after_meters, inner.center().y - side / 2.0),
            vec2(side, side),
        )
    });
    let area_left = spread.map_or(after_meters, |s| s.right() + SPACE);
    let area = (inner.right() - area_left >= AREA_LEAST)
        .then(|| Rect::from_min_max(pos2(area_left, inner.top()), inner.max));
    Parts {
        picker,
        knob,
        readout,
        raw,
        meter,
        names,
        spread,
        area,
    }
}

/// The panel `size` big. It leaves the place of its waveform, when tall
/// enough for one, for the deck to draw (`DeckView::paint_recording`):
/// where.
fn show(ui: &mut Ui, view: &mut LiveView, size: Vec2) -> Option<Rect> {
    view.analyse();
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let t = theme::get(ui.ctx());
    let mut inner = rect.shrink(if rect.height() < 60.0 { 2.0 } else { 4.0 });
    let mut wave = None;
    if view.from_box && view.settings.only_waveform() {
        // The switches go over the waveform once it is drawn
        // (`wave_and_switches`).
        view.drawn = Some(Drawn {
            picker: Rect::NOTHING,
            knob: Rect::NOTHING,
            raw: Rect::NOTHING,
            meter: Rect::NOTHING,
            spread: None,
            spectrum: None,
            scope: None,
            switches: None,
        });
        return Some(inner);
    }
    if view.recording().is_some() {
        let strip = inner.height() * SCROLL_SHARE;
        if inner.height() - strip >= UNDER_SCROLL_LEAST {
            let top = Rect::from_min_size(inner.min, vec2(inner.width(), strip));
            inner.min.y = top.bottom() + SPACE;
            wave = Some(top);
        }
    }
    let parts = if view.from_box {
        box_parts(inner, view.settings.stereo)
    } else {
        parts(inner, view.settings.stereo)
    };
    let knob = if view.from_box {
        parts.knob
    } else {
        picker(ui, view, parts.picker);
        let knob = gain_knob(ui, view, parts.knob, parts.readout, &t);
        raw_meter(ui, view, parts.raw, &t);
        level_meter(ui, view, parts.meter, &t);
        knob
    };
    if parts.names && !view.from_box {
        for (rect, name) in [(parts.raw, tr("RAW")), (parts.meter, tr("GAIN"))] {
            ui.painter().text(
                pos2(rect.center().x, rect.bottom() + NAME_LINE / 2.0 + 1.0),
                Align2::CENTER_CENTER,
                name,
                FontId::proportional(Type::MICRO),
                t.text_dim,
            );
        }
    }
    if let Some(r) = parts.spread {
        super::spread::draw(&ui.painter_at(r), r, view.spread_frames(), &t);
        ui.allocate_rect(r, Sense::hover()).on_hover_text(tr(
            "Stereo spread after the gain: mono stands up as a line, \
             wide stereo spreads into a cloud, one side alone leans its way",
        ));
    }
    let (spectrum, scope, switches) = match parts.area {
        Some(area) => analysers(ui, view, area, &t),
        None => (None, None, None),
    };
    view.drawn = Some(Drawn {
        picker: parts.picker,
        knob,
        raw: parts.raw,
        meter: parts.meter,
        spread: parts.spread,
        spectrum,
        scope,
        switches,
    });
    wave
}

/// The input picker: the same button and list as the DVS panel's, with
/// the single inputs too; a pick goes to the app.
fn picker(ui: &mut Ui, view: &mut LiveView, place: Rect) {
    let input = &view.input;
    let picked = ui
        .scope_builder(UiBuilder::new().max_rect(place), |ui| {
            crate::mixer_view::input_picker(
                ui,
                input.routing,
                input.inputs,
                &input.peaks,
                place.size(),
            )
        })
        .inner;
    if let Some(crate::mixer_view::Picked(routing)) = picked {
        view.pick(routing);
    }
}

/// The gain knob in `column` (centred), its dB under it when `readout`:
/// where the knob is.
fn gain_knob(ui: &mut Ui, view: &mut LiveView, column: Rect, readout: bool, t: &Theme) -> Rect {
    let (_, caption) = Caption::Compact.size();
    let line = if readout { READOUT_LINE } else { 0.0 };
    let diameter = (column.height() - caption - line).clamp(16.0, 44.0);
    let width = toolkit::knob::width(diameter);
    let place = Rect::from_min_size(
        pos2(column.center().x - width / 2.0, column.top()),
        vec2(width, diameter + caption),
    );
    let mut settings = view.settings;
    let mut db = settings.trim_db();
    ui.put(
        place,
        Knob::new(&mut db, TRIM_MIN_DB..=TRIM_MAX_DB, 0.0, tr("GAIN"))
            .diameter(diameter)
            .caption(Caption::Compact)
            .arc(toolkit::palette().sound)
            .readout(db_text)
            .steps(|db, up| {
                let next = if up {
                    db + TRIM_STEP_DB
                } else {
                    db - TRIM_STEP_DB
                };
                next.round().clamp(TRIM_MIN_DB, TRIM_MAX_DB)
            }),
    )
    .on_hover_text(tr(
        "Input gain: how loud the input plays in the deck (double-click: 0 dB)",
    ));
    if readout {
        ui.painter().text(
            pos2(place.center().x, place.bottom() + line / 2.0 + 1.0),
            Align2::CENTER_CENTER,
            db_text(settings.trim_db()),
            FontId::monospace(Type::MICRO),
            t.text_dim,
        );
    }
    if db.to_bits() != settings.trim_db().to_bits() {
        settings.trim_db = db;
        view.edit(settings);
    }
    place
}

fn db_text(db: f32) -> String {
    format!("{db:+.1} dB")
}

/// The input's level before the gain: the device's input meters for the
/// inputs the deck reads, a held peak mark and the clip light.
fn raw_meter(ui: &mut Ui, view: &mut LiveView, rect: Rect, t: &Theme) {
    let levels = crate::clip_meter::pair_levels(&view.input.peaks, view.input.routing);
    let now = ui.input(|i| i.time);
    view.raw_hold = view.raw_hold.step(levels, now);
    let bars = crate::clip_meter::draw(ui, rect, levels, view.raw_hold.clipping(now));
    let f = analyser::meter_fraction(view.raw_hold.peak);
    if f > 0.0 {
        let y = bars.rect.bottom() - bars.rect.height() * f;
        ui.painter().line_segment(
            [pos2(bars.rect.left(), y), pos2(bars.rect.right(), y)],
            Stroke::new(1.5, t.text),
        );
    }
    let db = |level: f32| analyser::to_db(level).max(-99.0);
    bars.on_hover_text(format!(
        "{} {:+.1} / {:+.1} dB\n{}",
        tr("Raw input, before the gain:"),
        db(levels[0]),
        db(levels[1]),
        tr("Red light: the input reached full scale; turn the source down"),
    ));
}

/// The level after the gain, as the deck plays it: peak bars, an RMS line
/// across each, the clip light on top.
fn level_meter(ui: &mut Ui, view: &LiveView, rect: Rect, t: &Theme) {
    let shown = view.shown();
    let response = crate::clip_meter::draw(ui, rect, shown.peak, shown.clip);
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
        "{} {:+.1} / {:+.1} dB · RMS {:+.1} / {:+.1} dB\n{}",
        tr("After the gain: peak"),
        db(shown.peak[0]),
        db(shown.peak[1]),
        db(shown.rms[0]),
        db(shown.rms[1]),
        tr("Red light: the deck's signal reached full scale; turn the gain down"),
    ));
}

/// The spectrum and the scope in `area`, as the switches choose, with
/// NO SIGNAL over them while nothing comes in: where each and the switches
/// were drawn.
fn analysers(
    ui: &mut Ui,
    view: &mut LiveView,
    area: Rect,
    t: &Theme,
) -> (Option<Rect>, Option<Rect>, Option<[Rect; 3]>) {
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, t.well);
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
        (false, true) => (None, Some(area)),
        (false, false) => (None, None),
    };
    if let Some(r) = spectrum_rect {
        draw_spectrum(&painter, r, view.spectrum(), t);
    }
    if let Some(r) = scope_rect {
        if spectrum_rect.is_some() {
            painter.rect_filled(
                Rect::from_min_max(pos2(r.left() - 2.0, r.top()), pos2(r.left(), r.bottom())),
                0.0,
                t.base,
            );
        }
        let (trace, gain) = view.scope_trace();
        draw_scope(&painter, r, trace, gain, t);
        scope_controls(ui, view, r);
    }
    if view.shown().silent() {
        painter.text(
            area.center(),
            Align2::CENTER_CENTER,
            tr("NO SIGNAL"),
            FontId::monospace(Type::SMALL),
            t.text_faint,
        );
    }
    // An Overbridge deck's switches stay over its waveform, beside LOOP.
    let switches = (!view.from_box).then(|| switches(ui, view, area, false));
    (spectrum_rect, scope_rect, switches)
}

/// Bars per band on a log frequency scale, each in its level's colour
/// ([`Zone::of_db`]), each band's held peak as a line.
fn draw_spectrum(painter: &Painter, rect: Rect, spectrum: &Spectrum, t: &Theme) {
    for hz in [100.0, 1_000.0, 10_000.0] {
        let x = rect.left() + rect.width() * analyser::frequency_fraction(hz);
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, t.border),
        );
    }
    let band = rect.width() / BANDS as f32;
    let gap = if band > 3.0 { 1.0 } else { 0.0 };
    for b in 0..BANDS {
        let x0 = rect.left() + band * b as f32;
        let x1 = x0 + band - gap;
        let y = |db: f32| rect.bottom() - rect.height() * analyser::spectrum_fraction(db);
        let db = spectrum.bars[b];
        let top = y(db);
        if top < rect.bottom() {
            painter.rect_filled(
                Rect::from_min_max(pos2(x0, top), pos2(x1, rect.bottom())),
                0.0,
                Zone::of_db(db).colour(t).gamma_multiply(0.75),
            );
        }
        let hold = y(spectrum.holds[b].db);
        if hold < rect.bottom() - 0.5 {
            painter.line_segment([pos2(x0, hold), pos2(x1, hold)], Stroke::new(1.0, t.text));
        }
    }
}

/// The trace, one column per point of width: each column spans the samples
/// that fall in it, joined to the column before, in the colour of its own
/// samples' peak ([`Zone::of_level`]).
fn draw_scope(painter: &Painter, rect: Rect, trace: &[f32], gain: f32, t: &Theme) {
    let mid = rect.center().y;
    painter.line_segment(
        [pos2(rect.left(), mid), pos2(rect.right(), mid)],
        Stroke::new(1.0, t.border),
    );
    if trace.is_empty() {
        return;
    }
    let half = rect.height() * 0.5 * 0.95;
    let y = |x: f32| mid - (x * gain).clamp(-1.0, 1.0) * half;
    let columns = rect.width().floor().max(1.0) as usize;
    let per = trace.len() as f32 / columns as f32;
    let mut last = trace[0];
    for c in 0..columns {
        let from = ((c as f32 * per) as usize).min(trace.len() - 1);
        let to = (((c + 1) as f32 * per) as usize).clamp(from + 1, trace.len());
        let own = &trace[from..to];
        let (lo, hi) = own
            .iter()
            .fold((last, last), |(lo, hi), &x| (lo.min(x), hi.max(x)));
        let peak = own.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        last = trace[to - 1];
        let x = rect.left() + c as f32 + 0.5;
        let stroke = Stroke::new(1.5, Zone::of_level(peak).colour(t));
        painter.line_segment([pos2(x, y(hi) - 0.5), pos2(x, y(lo) + 0.5)], stroke);
    }
}

/// The scope's BEAT, − and + in its bottom right corner: BEAT starts the
/// trace on the master clock's beats, − and + show more or less time.
fn scope_controls(ui: &mut Ui, view: &mut LiveView, scope: Rect) {
    let p = toolkit::palette();
    let settings = view.settings;
    let beat = tr("BEAT");
    let widths = [
        toolkit::button::width(ui, beat, SWITCH_TEXT),
        SWITCH_HEIGHT,
        SWITCH_HEIGHT,
    ];
    let hints = [
        if settings.scope_beat {
            tr("Start the trace on a rising zero crossing again")
        } else {
            tr("Start the trace on the master clock's beats")
        },
        tr("Show more time"),
        tr("Show less time"),
    ];
    let mut left = scope.right() - widths.iter().map(|w| w + 2.0).sum::<f32>();
    let top = scope.bottom() - SWITCH_HEIGHT - 2.0;
    let mut edited = settings;
    for (i, (text, hint)) in [beat, "−", "+"].into_iter().zip(hints).enumerate() {
        let place = Rect::from_min_size(pos2(left, top), vec2(widths[i], SWITCH_HEIGHT));
        left = place.right() + 2.0;
        let clicked = ui
            .put(
                place,
                toolkit::Button::new(text)
                    .lit(i == 0 && settings.scope_beat)
                    .color(p.lit)
                    .text_size(SWITCH_TEXT)
                    .size(place.size()),
            )
            .on_hover_text(hint)
            .clicked();
        if clicked {
            edited = match i {
                0 => DeckInput {
                    scope_beat: !settings.scope_beat,
                    ..settings
                },
                _ => DeckInput {
                    scope_length: super::scope::step(settings.scope_length, i == 1),
                    ..settings
                },
            };
        }
    }
    view.edit(edited);
}

/// One of the analysers' switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Switch {
    Stereo,
    Spectrum,
    Scope,
}

impl Switch {
    /// Left to right, as the parts they show stand in the panel.
    const ALL: [Self; 3] = [Self::Stereo, Self::Spectrum, Self::Scope];

    fn text(self) -> &'static str {
        match self {
            Self::Stereo => tr("STEREO"),
            Self::Spectrum => tr("SPEC"),
            Self::Scope => tr("SCOPE"),
        }
    }

    /// Its icon, for an Overbridge deck's switches over its waveform.
    fn icon(self) -> Icon {
        match self {
            Self::Stereo => Icon::Stereo,
            Self::Spectrum => Icon::Spectrum,
            Self::Scope => Icon::Wave,
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Stereo => tr("Show or hide the stereo spread"),
            Self::Spectrum => tr("Show or hide the spectrum"),
            Self::Scope => tr("Show or hide the scope"),
        }
    }

    fn on(self, settings: DeckInput) -> bool {
        match self {
            Self::Stereo => settings.stereo,
            Self::Spectrum => settings.show.spectrum(),
            Self::Scope => settings.show.scope(),
        }
    }

    /// The settings after a click: the spread on its own, the spectrum and
    /// the scope as [`super::Show::toggled_in`] keeps one of them on, or
    /// not in an Overbridge deck's view (`from_box`).
    fn toggled(self, settings: DeckInput, from_box: bool) -> DeckInput {
        match self {
            Self::Stereo => DeckInput {
                stereo: !settings.stereo,
                ..settings
            },
            Self::Spectrum | Self::Scope => DeckInput {
                show: settings.show.toggled_in(self == Self::Spectrum, from_box),
                ..settings
            },
        }
    }
}

/// Room the waveform's − and + take at its right edge, before the LOOP
/// switch.
const STEP_BUTTONS_WIDTH: f32 = 48.0;

/// LOOP, left of an Overbridge deck's − and +, lit while its waveform
/// stands still as a loop of bars instead of scrolling.
fn loop_switch(ui: &mut Ui, view: &mut LiveView, wave: Rect) -> Rect {
    let p = toolkit::palette();
    let place = Rect::from_min_size(
        pos2(
            wave.right() - STEP_BUTTONS_WIDTH - ICON_SWITCH,
            wave.top() + 2.0,
        ),
        vec2(ICON_SWITCH, SWITCH_HEIGHT),
    );
    let looped = view.settings.looped;
    let hint = if looped {
        tr("Scroll the waveform again")
    } else {
        tr("Show the waveform as a loop of bars that stands still")
    };
    let clicked = ui
        .put(
            place,
            toolkit::Button::icon(Icon::Loop)
                .lit(looped)
                .color(p.lit)
                .size(place.size()),
        )
        .on_hover_text(hint)
        .clicked();
    if clicked {
        view.edit(DeckInput {
            looped: !looped,
            ..view.settings
        });
    }
    place
}

/// An Overbridge deck's STEREO, SPEC and SCOPE as icons at the right end
/// of `area`, lit blue while on: where each was drawn, left to right.
fn icon_switches(ui: &mut Ui, view: &mut LiveView, area: Rect) -> [Rect; 3] {
    let p = toolkit::palette();
    let mut settings = view.settings;
    let mut places = [Rect::NOTHING; 3];
    let mut left = area.right() - 3.0 * (ICON_SWITCH + 2.0);
    for (i, switch) in Switch::ALL.into_iter().enumerate() {
        let place = Rect::from_min_size(
            pos2(left, area.top() + 2.0),
            vec2(ICON_SWITCH, SWITCH_HEIGHT),
        );
        left = place.right() + 2.0;
        places[i] = place;
        let clicked = ui
            .put(
                place,
                toolkit::Button::icon(switch.icon())
                    .lit(switch.on(settings))
                    .color(p.lit)
                    .size(place.size()),
            )
            .on_hover_text(switch.hint())
            .clicked();
        if clicked {
            settings = switch.toggled(settings, view.from_box);
        }
    }
    view.edit(settings);
    places
}

/// STEREO, SPEC and SCOPE in the analysers' top right corner (`area`'s),
/// lit blue while on: where each was drawn, left to right. Over an
/// Overbridge deck's waveform alone (`from_left`) they stand in its top
/// left corner instead, clear of its − and +.
fn switches(ui: &mut Ui, view: &mut LiveView, area: Rect, from_left: bool) -> [Rect; 3] {
    let p = toolkit::palette();
    let mut settings = view.settings;
    let widths = Switch::ALL.map(|s| toolkit::button::width(ui, s.text(), SWITCH_TEXT));
    let mut left = if from_left {
        area.left() + 2.0
    } else {
        area.right() - widths.iter().map(|w| w + 2.0).sum::<f32>()
    };
    let mut places = [Rect::NOTHING; 3];
    for (i, switch) in Switch::ALL.into_iter().enumerate() {
        let text = switch.text();
        let place =
            Rect::from_min_size(pos2(left, area.top() + 2.0), vec2(widths[i], SWITCH_HEIGHT));
        left = place.right() + 2.0;
        places[i] = place;
        let clicked = ui
            .put(
                place,
                toolkit::Button::new(text)
                    .lit(switch.on(settings))
                    .color(p.lit)
                    .text_size(SWITCH_TEXT)
                    .size(place.size()),
            )
            .on_hover_text(switch.hint())
            .clicked();
        if clicked {
            settings = switch.toggled(settings, view.from_box);
        }
    }
    view.edit(settings);
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(a: Rect, b: Rect) -> bool {
        a.right() <= b.left() + 0.01
    }

    fn check(inner: Rect) -> Parts {
        let p = parts(inner, true);
        for r in [p.picker, p.knob, p.raw, p.meter]
            .into_iter()
            .chain(p.spread)
            .chain(p.area)
        {
            assert!(inner.expand(0.01).contains_rect(r), "{r:?} in {inner:?}");
        }
        assert!(apart(p.knob, p.raw) && apart(p.raw, p.meter), "{p:?}");
        let spread = p.spread.expect("the spread shows");
        assert!(apart(p.meter, spread), "{p:?}");
        assert!((spread.width() - spread.height()).abs() < 0.01, "a square");
        if let Some(area) = p.area {
            assert!(apart(spread, area), "{p:?}");
        }
        p
    }

    #[test]
    fn a_tall_panel_stacks_the_picker_over_the_knob() {
        let p = check(Rect::from_min_size(pos2(10.0, 20.0), vec2(700.0, 200.0)));
        assert!(p.picker.bottom() <= p.knob.top(), "{p:?}");
        assert!(p.readout && p.names);
        assert!(p.spread.unwrap().height() > 150.0);
        assert!(
            p.area.unwrap().width() > 300.0,
            "the analysers get the rest"
        );
    }

    #[test]
    fn a_short_panel_puts_them_side_by_side() {
        let p = check(Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 36.0)));
        assert!(apart(p.picker, p.knob), "{p:?}");
        assert!(!p.readout && !p.names);
    }

    #[test]
    fn the_spread_stays_a_square_in_a_narrow_panel() {
        let p = check(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0)));
        assert!(p.spread.unwrap().width() < 100.0, "{p:?}");
    }

    #[test]
    fn the_stereo_switch_stands_apart_from_spec_and_scope() {
        let start = DeckInput::default();
        let off = Switch::Stereo.toggled(start, false);
        assert!(!off.stereo && !Switch::Stereo.on(off));
        assert_eq!(off.show, start.show, "the analysers stay");
        assert_eq!(Switch::Stereo.toggled(off, false), start);
        let spec_off = Switch::Spectrum.toggled(off, false);
        assert!(!spec_off.stereo && !Switch::Spectrum.on(spec_off));
        let scope_off = Switch::Scope.toggled(spec_off, false);
        assert!(
            Switch::Spectrum.on(scope_off) && !Switch::Scope.on(scope_off),
            "one of spectrum and scope stays on"
        );
        assert!(!scope_off.stereo);
    }

    #[test]
    fn a_box_s_view_switches_all_three_off_for_the_waveform_alone() {
        let mut s = DeckInput::default();
        for switch in Switch::ALL {
            s = switch.toggled(s, true);
        }
        assert!(s.only_waveform(), "{s:?}");
        let back = Switch::Scope.toggled(s, true);
        assert!(Switch::Scope.on(back) && !back.only_waveform());
    }

    #[test]
    fn the_spread_off_gives_its_width_to_the_analysers() {
        let inner = Rect::from_min_size(pos2(10.0, 20.0), vec2(700.0, 200.0));
        let on = parts(inner, true);
        let off = parts(inner, false);
        assert_eq!(off.spread, None);
        let (area_on, area_off) = (on.area.unwrap(), off.area.unwrap());
        assert!(apart(off.meter, area_off), "{off:?}");
        assert!(
            (area_off.left() - (on.spread.unwrap().left())).abs() < 0.01,
            "the analysers start where the spread was: {off:?}"
        );
        assert_eq!(area_off.right(), area_on.right());
        assert!(area_off.width() > area_on.width() + 150.0, "{off:?}");
        let rest = [on.picker, on.knob, on.raw, on.meter];
        assert_eq!(rest, [off.picker, off.knob, off.raw, off.meter]);
    }
}
