//! The Performance page: the last device test as bars and tiles, with the
//! button. No sentences: titles of a word or two, numbers with units. The app
//! fills [`Status`] each frame and takes [`View::take_action`] after.

use crate::toolkit::text;
use crate::toolkit::{Space, Type};
use eframe::egui::{self, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui, vec2};
use fades_capability::model::{date, load_pct};
use fades_capability::score::{MAX_DECKS, MIN_HEADROOM_PCT};
use fades_capability::{Capability, Choice, KeylockQuality, Limits, StemModel, deck_factor};

use super::performance::flow::{Flow, Model, Stage};
use super::performance::ui as perf;
use super::{Abort, Refusal};
use crate::i18n::tr;
use crate::prefs::Settings;
use crate::prefs::search;
use crate::select::select;
use crate::toolkit::{self, ORANGE, PLAY};

/// What the person asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// The Test button: the models, then the decks.
    Run,
    Cancel,
    /// The one Download for the models that are missing.
    Download,
    /// A model's Skip.
    Skip(Model),
}

/// The values the test gives, for the Auto entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Auto {
    pub max_decks: u8,
    pub live_stems_decks: u8,
    pub stem_model: Option<StemModel>,
    /// The keylock engine the test picked (Light when it did not).
    pub keylock: KeylockQuality,
}

impl Default for Auto {
    fn default() -> Self {
        Self {
            max_decks: MAX_DECKS,
            live_stems_decks: MAX_DECKS,
            stem_model: None,
            keylock: KeylockQuality::default(),
        }
    }
}

/// What the page shows, set by the app each frame.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// The result that applies to this setup, with the limits it gives;
    /// none when the device was never tested.
    pub tested: Option<(Capability, Limits)>,
    /// No result applies, but the device was tested at another sample rate
    /// or buffer size.
    pub other_stream: bool,
    pub auto: Auto,
    /// The model the separations really run on (the app sets it from
    /// `apply::effective_quality`).
    pub using: Option<StemModel>,
    /// The models list and the test as they stand; none while the page is
    /// not open.
    pub flow: Option<Flow>,
    /// The time the test takes on this device, in seconds (the page says it
    /// before the test starts).
    pub promise_s: u32,
    pub refusal: Option<Refusal>,
    /// Why the last test stopped.
    pub stopped: Option<Abort>,
}

#[derive(Debug, Default)]
pub struct View {
    pub status: Status,
    action: Option<Action>,
}

impl View {
    pub fn take_action(&mut self) -> Option<Action> {
        self.action.take()
    }
}

/// Bar height and widths, in points.
pub(crate) const BAR_H: f32 = 12.0;
pub(crate) const BAR_W: f32 = 220.0;
pub(crate) const LABEL_W: f32 = 64.0;
pub(crate) const VALUE_W: f32 = 90.0;
/// The number column of a load pair: the 99th and the mean ("100 % · 100 %")
/// and, when audio dropped, the drops after them.
pub(crate) const PAIR_VALUE_W: f32 = 112.0;
/// Where the audio bars end: all of a callback's time.
const FULL_LOAD: f32 = 100.0;
/// Load up to this is the green zone, up to the limit amber, past it red.
const GREEN_LOAD: f32 = 50.0;

/// The section.
pub fn section(ui: &mut Ui, s: &mut Settings, view: &mut View) {
    let flow = view.status.flow.clone();
    if let Some(flow) = &flow {
        let mut cmds = Vec::new();
        perf::models(ui, flow, &mut cmds);
        if let Some(cmd) = cmds.into_iter().next() {
            view.action = Some(match cmd {
                perf::Cmd::Download => Action::Download,
                perf::Cmd::Skip(m) => Action::Skip(m),
            });
        }
        perf::title(ui, "Test");
        controls(ui, view, flow);
    }
    match &flow {
        Some(f) if f.stage() != Stage::Idle => perf::test(ui, f),
        _ => last_result(ui, &view.status),
    }
    perf::title(ui, "Result");
    tiles(ui, s, &view.status);
}

/// The last saved result: the grid's rows when it has them, else (a file
/// from before the grid) the audio cases and the live stems decks as bars.
fn last_result(ui: &mut Ui, status: &Status) {
    if status.tested.is_none() && status.other_stream {
        text::note(
            ui,
            tr("Tested at another sample rate or buffer size: test again for the one in use."),
        );
    }
    if let Some((capability, _)) = &status.tested {
        header(ui, capability);
        ui.add_space(Space::M);
        if capability.scenarios.is_empty() {
            audio_bars(ui, capability);
            ui.add_space(Space::S);
            stem_bars(ui, capability);
        } else {
            perf::result(ui, capability);
        }
    }
}

/// The device (nothing for a phone or tablet whose model is unknown), the
/// backend badge and the date.
fn header(ui: &mut Ui, c: &Capability) {
    let p = toolkit::palette();
    ui.horizontal(|ui| {
        if let Some(name) = c.device.name() {
            ui.label(egui::RichText::new(name).strong());
        }
        let badge = c.backend.badge();
        if !badge.is_empty() {
            text::chip(ui, tr(&badge), p.lit);
        }
        ui.label(egui::RichText::new(date(c.measured_at)).color(p.text_dim));
    });
}

/// The colour of a load: green, amber up to the limit, red past it.
pub(crate) fn zone(load: f32, limit: f32) -> Color32 {
    if load <= GREEN_LOAD.min(limit) {
        PLAY
    } else if load <= limit {
        ORANGE
    } else {
        toolkit::palette().danger
    }
}

/// What a bar shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Fill {
    /// A reading, filled up to the value; none: an x.
    Value(Option<f32>),
    /// Running: this share of the bar (0 to 1) is filled; zero, a segment
    /// sweeps over it (the length is not known yet).
    Running(f32),
    /// Not started: the empty track.
    Waiting,
}

/// One row: a short label, a bar filled up to `full` with a marker at
/// `marker`, and the number with its unit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bar<'a> {
    pub label: &'a str,
    pub fill: Fill,
    pub full: f32,
    pub marker: f32,
    pub colour: Color32,
    pub text: &'a str,
    /// What follows the number in the danger colour (the dropouts), or "".
    pub alert: &'a str,
    /// What follows the number in the dim colour (a side figure), or "".
    pub note: &'a str,
    /// Where the mean stands on the bar, as a thin dim tick, in the bar's
    /// own units; none: no tick.
    pub mean: Option<f32>,
    pub width: f32,
    pub label_w: f32,
    /// The width of the number column.
    pub value_w: f32,
    /// The row that is running now: its label is lit and the row outlined.
    pub current: bool,
}

impl Bar<'_> {
    pub(crate) fn show(self, ui: &mut Ui) {
        let p = toolkit::palette();
        let width = self.width;
        let row = ui.horizontal(|ui| {
            let (label_rect, _) =
                ui.allocate_exact_size(vec2(self.label_w, BAR_H + 4.0), Sense::hover());
            let (rect, _) = ui.allocate_exact_size(vec2(width, BAR_H + 4.0), Sense::hover());
            let (value_rect, _) =
                ui.allocate_exact_size(vec2(self.value_w, BAR_H + 4.0), Sense::hover());
            let painter = ui.painter();
            let label = if self.current { p.text } else { p.text_dim };
            if !self.label.is_empty() {
                painter.text(
                    label_rect.left_center(),
                    Align2::LEFT_CENTER,
                    tr(self.label),
                    toolkit::sans(Type::BODY),
                    label,
                );
            }
            let track = Rect::from_center_size(rect.center(), vec2(width, BAR_H));
            painter.rect_filled(track, 0.0, p.well);
            match self.fill {
                Fill::Value(Some(v)) => self.reading(ui, track, v),
                Fill::Value(None) => {
                    painter.text(
                        track.center(),
                        Align2::CENTER_CENTER,
                        "x",
                        toolkit::sans(Type::BODY),
                        p.text_faint,
                    );
                }
                Fill::Running(f) => self.running(ui, track, f),
                Fill::Waiting => {}
            }
            let text = if self.fill == Fill::Waiting {
                p.text_faint
            } else {
                p.text
            };
            let shown = painter.text(
                value_rect.left_center(),
                Align2::LEFT_CENTER,
                self.text,
                toolkit::sans(Type::BODY),
                text,
            );
            if !self.note.is_empty() {
                painter.text(
                    Pos2::new(shown.right() + 6.0, value_rect.center().y),
                    Align2::LEFT_CENTER,
                    self.note,
                    toolkit::sans(Type::BODY),
                    p.text_dim,
                );
            }
            if !self.alert.is_empty() {
                painter.text(
                    Pos2::new(shown.right() + 6.0, value_rect.center().y),
                    Align2::LEFT_CENTER,
                    self.alert,
                    toolkit::sans(Type::BODY),
                    p.danger,
                );
            }
        });
        if self.current {
            ui.painter().rect_stroke(
                row.response.rect.expand2(vec2(4.0, 1.0)),
                0.0,
                Stroke::new(1.0, p.lit),
                egui::StrokeKind::Outside,
            );
        }
    }

    /// The filled bar and the marker.
    fn reading(&self, ui: &Ui, track: Rect, v: f32) {
        let p = toolkit::palette();
        let width = self.width;
        let fill = Rect::from_min_size(
            track.min,
            vec2(width * (v / self.full).clamp(0.0, 1.0), BAR_H),
        );
        ui.painter().rect_filled(fill, 0.0, self.colour);
        if let Some(mean) = self.mean {
            let at = track.min.x + width * (mean / self.full).clamp(0.0, 1.0);
            ui.painter().line_segment(
                [Pos2::new(at, track.min.y), Pos2::new(at, track.max.y)],
                Stroke::new(1.0, p.text_dim),
            );
        }
        let x = track.min.x + width * (self.marker / self.full).clamp(0.0, 1.0);
        ui.painter().line_segment(
            [
                Pos2::new(x, track.min.y - 2.0),
                Pos2::new(x, track.max.y + 2.0),
            ],
            Stroke::new(1.5, p.text),
        );
    }

    /// A bar filling as the work goes, or a segment sweeping while the
    /// length is not known.
    fn running(&self, ui: &Ui, track: Rect, f: f32) {
        let p = toolkit::palette();
        if f > 0.0 {
            let fill = Rect::from_min_size(track.min, vec2(self.width * f.clamp(0.0, 1.0), BAR_H));
            ui.painter().rect_filled(fill, 0.0, p.lit);
            return;
        }
        let t = ui.input(|i| i.time) as f32;
        let segment = self.width * 0.25;
        let x = track.min.x + (self.width - segment) * (0.5 - 0.5 * (t * 3.0).cos());
        let sweep = Rect::from_min_size(Pos2::new(x, track.min.y), vec2(segment, BAR_H));
        ui.painter().rect_filled(sweep, 0.0, p.lit);
        // A running test draws calmly: its rows measure (`repaint`).
        ui.ctx().request_repaint_after(crate::repaint::TEST_PAGE);
    }
}

/// One row of the result: no value is an x.
fn bar(
    ui: &mut Ui,
    label: &str,
    value: Option<f32>,
    full: f32,
    marker: f32,
    colour: Color32,
    (text, alert): (&str, &str),
) {
    let label_w = LABEL_W + 36.0;
    Bar {
        label,
        fill: Fill::Value(value),
        full,
        marker,
        colour,
        text,
        alert,
        note: "",
        mean: None,
        width: (ui.available_width() - label_w - VALUE_W - 24.0).clamp(60.0, BAR_W),
        label_w,
        value_w: VALUE_W,
        current: false,
    }
    .show(ui);
}

/// "3.2x" (with the multiplication sign): times faster than real time.
pub(crate) fn times(v: f32) -> String {
    if v < 10.0 {
        format!("{v:.1}\u{d7}")
    } else {
        format!("{v:.0}\u{d7}")
    }
}

/// The speed bar's lowest top, in times real time.
const MIN_SPEED_FULL: f32 = 2.0;

/// One load bar of a side-by-side pair.
#[derive(Debug, Clone)]
pub(crate) struct Cell {
    pub fill: Fill,
    pub full: f32,
    pub marker: f32,
    pub colour: Color32,
    pub text: String,
    /// The dropouts, in the danger colour after the number.
    pub alert: String,
    /// The mean load, for its tick on the bar.
    pub mean: Option<f32>,
    pub current: bool,
}

/// "70 % · 48 %": the 99th slowest callback's load and the mean, in percent
/// of the callback's time; just the first when there is no mean.
pub(crate) fn load_text(p99: f32, mean: Option<f32>) -> String {
    match mean {
        Some(m) => format!("{p99:.0} % \u{b7} {m:.0} %"),
        None => format!("{p99:.0} %"),
    }
}

impl Cell {
    /// A finished load: the percent of the audio time, red when audio
    /// dropped, else by how close it is to the limit; none is an x.
    pub(crate) fn load(headroom: Option<f32>, dropouts: u32, mean: Option<f32>) -> Self {
        let limit = 100.0 - MIN_HEADROOM_PCT;
        let load = headroom.map(load_pct);
        Self {
            fill: Fill::Value(load),
            full: FULL_LOAD,
            marker: limit,
            colour: load.map_or(Color32::TRANSPARENT, |l| {
                if dropouts > 0 {
                    toolkit::palette().danger
                } else {
                    zone(l, limit)
                }
            }),
            text: load.map_or_else(String::new, |l| load_text(l, mean)),
            alert: if load.is_some() && dropouts > 0 {
                format!("{dropouts} drops")
            } else {
                String::new()
            },
            mean: mean.filter(|_| load.is_some()),
            current: false,
        }
    }
}

/// How a pair of bars lays out in the width there is: the label's width, the
/// bar's, and whether the label goes on a line of its own above (a phone).
fn pair_geometry(ui: &Ui) -> (f32, f32, bool) {
    let space = ui.spacing().item_spacing.x;
    let label_w = LABEL_W + 36.0;
    let fixed = 2.0 * PAIR_VALUE_W + 7.0 * space;
    let wide = (ui.available_width() - label_w - fixed) / 2.0;
    if wide >= MIN_PAIR_BAR {
        (label_w, wide.min(BAR_W), false)
    } else {
        let narrow = (ui.available_width() - fixed) / 2.0;
        (0.0, narrow.clamp(40.0, BAR_W), true)
    }
}

/// The narrowest bar of a pair that keeps the label on its line.
const MIN_PAIR_BAR: f32 = 70.0;

/// The headings over a column of pairs: Light on the left, Fine on the right,
/// each over its bar.
pub(crate) fn audio_heading(ui: &mut Ui) {
    let (label_w, width, _) = pair_geometry(ui);
    ui.horizontal(|ui| {
        for (i, name) in ["Light", "Fine"].into_iter().enumerate() {
            ui.horizontal(|ui| {
                let lead = if i == 0 { label_w } else { 0.0 };
                ui.allocate_exact_size(vec2(lead, 14.0), Sense::hover());
                let (rect, _) = ui.allocate_exact_size(vec2(width, 14.0), Sense::hover());
                ui.painter().text(
                    rect.left_center(),
                    Align2::LEFT_CENTER,
                    tr(name),
                    toolkit::sans(Type::CAPTION),
                    toolkit::palette().text_dim,
                );
                ui.allocate_exact_size(vec2(PAIR_VALUE_W, 14.0), Sense::hover());
            });
        }
    });
}

/// One audio case on the light keylock (left) and the fine one (right).
pub(crate) fn audio_pair(ui: &mut Ui, label: &str, light: &Cell, fine: &Cell) {
    let (label_w, width, narrow) = pair_geometry(ui);
    if narrow {
        ui.label(
            egui::RichText::new(tr(label))
                .color(toolkit::palette().text_dim)
                .size(Type::BODY),
        );
    }
    ui.horizontal(|ui| {
        for (i, cell) in [light, fine].into_iter().enumerate() {
            let first = i == 0 && !narrow;
            Bar {
                label: if first { label } else { "" },
                fill: cell.fill,
                full: cell.full,
                marker: cell.marker,
                colour: cell.colour,
                text: &cell.text,
                alert: &cell.alert,
                note: "",
                mean: cell.mean,
                width,
                label_w: if first { label_w } else { 0.0 },
                value_w: PAIR_VALUE_W,
                current: cell.current,
            }
            .show(ui);
        }
    });
    ui.add_space(Space::XS);
}

/// Audio: the load of 2 and 4 decks, plain and with their stems, in percent
/// of the audio time, on the light keylock (left) and the fine one (right),
/// the limit marked. Dropouts, when there are any, follow the number.
fn audio_bars(ui: &mut Ui, c: &Capability) {
    let (light, fine) = (c.audio.light_set(), c.audio.fine);
    let pairs = [
        (
            "2 decks",
            [light.headroom_pct_2, fine.headroom_pct_2],
            [light.dropouts_2, fine.dropouts_2],
            [light.mean_load_pct_2, fine.mean_load_pct_2],
        ),
        (
            "2 decks + stems",
            [light.headroom_pct_2s, fine.headroom_pct_2s],
            [light.dropouts_2s, fine.dropouts_2s],
            [light.mean_load_pct_2s, fine.mean_load_pct_2s],
        ),
        (
            "4 decks",
            [light.headroom_pct_4, fine.headroom_pct_4],
            [light.dropouts_4, fine.dropouts_4],
            [light.mean_load_pct_4, fine.mean_load_pct_4],
        ),
        (
            "4 decks + stems",
            [light.headroom_pct_4s, fine.headroom_pct_4s],
            [light.dropouts_4s, fine.dropouts_4s],
            [light.mean_load_pct_4s, fine.mean_load_pct_4s],
        ),
    ];
    audio_heading(ui);
    for (label, [hl, hf], [dl, df], [ml, mf]) in pairs {
        audio_pair(ui, label, &Cell::load(hl, dl, ml), &Cell::load(hf, df, mf));
    }
}

/// Live stems: for 1, 2 and 4 decks sharing the one worker, how many times
/// faster than real time each deck's windows come (the hop over the time of
/// a window, over the decks), real time marked; an x where the run was
/// skipped.
fn stem_bars(ui: &mut Ui, c: &Capability) {
    let speeds = [("1 deck", 1u8), ("2 decks", 2), ("4 decks", 4)]
        .into_iter()
        .zip(c.stems.window_s)
        .map(|((label, decks), window)| {
            let speed = window
                .filter(|_| c.hop_s > 0.0)
                .map(|w| deck_factor(c.hop_s, w, decks));
            (label, speed)
        })
        .collect::<Vec<_>>();
    let full = speeds
        .iter()
        .filter_map(|(_, s)| *s)
        .fold(0.0, f32::max)
        .mul_add(1.25, 0.0)
        .max(MIN_SPEED_FULL);
    for (label, speed) in speeds {
        let colour = if speed.is_some_and(|v| v >= 1.0) {
            PLAY
        } else {
            toolkit::palette().danger
        };
        let text = speed.map_or_else(String::new, times);
        bar(ui, label, speed, full, 1.0, colour, (&text, ""));
    }
}

/// Dots lit up to `n` of `of`.
pub(crate) fn dots(ui: &mut Ui, n: u8, of: u8) {
    let p = toolkit::palette();
    let (rect, _) = ui.allocate_exact_size(vec2(f32::from(of) * 18.0, 18.0), Sense::hover());
    for i in 0..of {
        let centre = Pos2::new(rect.min.x + 9.0 + f32::from(i) * 18.0, rect.center().y);
        if i < n {
            ui.painter().circle_filled(centre, 6.0, p.lit);
        } else {
            ui.painter()
                .circle_stroke(centre, 6.0, Stroke::new(1.0, p.text_faint));
        }
    }
}

/// What a select shows: Auto, or the person's value.
fn shown<T: Copy>(choice: Choice<T>, manual: impl Fn(T) -> String) -> String {
    match choice {
        Choice::Auto => tr("Auto").to_owned(),
        Choice::Manual(v) => manual(v),
    }
}

fn model_name(m: StemModel) -> String {
    tr(m.name()).to_owned()
}

fn keylock_name(k: KeylockQuality) -> String {
    tr(k.name()).to_owned()
}

/// The keylock choice as a select: Auto, Light or Fine. The Performance page's
/// tile and the Keylock quality row in Preferences are both this, over the
/// one setting (`Settings::limits`).
pub(crate) fn keylock_select(
    ui: &mut Ui,
    id: &str,
    choice: &mut Choice<KeylockQuality>,
) -> egui::Response {
    let text = shown(*choice, keylock_name);
    select(id, text).options(
        ui,
        choice,
        [
            (Choice::Auto, tr("Auto").to_owned()),
            (
                Choice::Manual(KeylockQuality::Light),
                keylock_name(KeylockQuality::Light),
            ),
            (
                Choice::Manual(KeylockQuality::Fine),
                keylock_name(KeylockQuality::Fine),
            ),
        ],
    )
}

/// The result as tiles: decks allowed, live stems decks, the stem quality,
/// each with Auto or the person's own value.
fn tiles(ui: &mut Ui, s: &mut Settings, status: &Status) {
    let auto = status.auto;
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            search::title(ui, "Decks");
            dots(
                ui,
                s.limits.max_decks.or(auto.max_decks).clamp(1, MAX_DECKS),
                MAX_DECKS,
            );
            let text = shown(s.limits.max_decks, |n| n.to_string());
            select("limit-decks", text).options(
                ui,
                &mut s.limits.max_decks,
                [
                    (Choice::Auto, tr("Auto").to_owned()),
                    (Choice::Manual(2), "2".to_owned()),
                    (Choice::Manual(4), "4".to_owned()),
                ],
            );
        });
        ui.add_space(Space::PAGE);
        ui.vertical(|ui| {
            search::title(ui, "Live stems");
            dots(
                ui,
                s.limits
                    .live_stems_decks
                    .or(auto.live_stems_decks)
                    .min(MAX_DECKS),
                MAX_DECKS,
            );
            let text = shown(s.limits.live_stems_decks, |n| n.to_string());
            let mut items = vec![(Choice::Auto, tr("Auto").to_owned())];
            items.extend((0..=MAX_DECKS).map(|n| (Choice::Manual(n), n.to_string())));
            select("limit-stems", text).options(ui, &mut s.limits.live_stems_decks, items);
        });
        ui.add_space(Space::PAGE);
        ui.vertical(|ui| {
            search::title(ui, "Quality");
            let picked = match s.limits.stem_model {
                Choice::Manual(m) => Some(m),
                Choice::Auto => auto.stem_model,
            };
            if let Some(m) = status.using.or(picked) {
                text::chip(ui, tr(&model_name(m)), toolkit::palette().lit);
            }
            // Only iOS lets the choice pick the model; elsewhere only the
            // long one runs.
            if cfg!(target_os = "ios") {
                let text = shown(s.limits.stem_model, model_name);
                select("limit-model", text).options(
                    ui,
                    &mut s.limits.stem_model,
                    [
                        (Choice::Auto, tr("Auto").to_owned()),
                        (
                            Choice::Manual(StemModel::Short),
                            model_name(StemModel::Short),
                        ),
                        (Choice::Manual(StemModel::Long), model_name(StemModel::Long)),
                    ],
                );
            }
        });
        // Nothing to choose in a build with the one engine.
        if fades_engine::FINE {
            ui.add_space(Space::PAGE);
            ui.vertical(|ui| {
                search::title(ui, "Keylock");
                let engine = s.limits.keylock.or(auto.keylock);
                text::chip(ui, tr(&keylock_name(engine)), toolkit::palette().lit);
                keylock_select(ui, "limit-keylock", &mut s.limits.keylock);
            });
        }
        if let Some((capability, _)) = &status.tested {
            let badge = capability.backend.badge();
            if !badge.is_empty() {
                ui.add_space(Space::PAGE);
                ui.vertical(|ui| {
                    search::title(ui, "Backend");
                    text::chip(ui, tr(&badge), toolkit::palette().lit);
                });
            }
        }
    });
}

fn controls(ui: &mut Ui, view: &mut View, flow: &Flow) {
    if flow.stage() == Stage::Running {
        if ui.button(tr("Cancel")).clicked() {
            view.action = Some(Action::Cancel);
        }
        return;
    }
    let refusal = view.status.refusal;
    let ready = refusal.is_none() && !flow.downloading();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(ready, egui::Button::new(tr("Test")))
            .clicked()
        {
            view.action = Some(Action::Run);
        }
        if let Some(why) = refusal {
            text::note(ui, why.message());
        } else if view.status.promise_s > 0 {
            text::note(ui, perf::promise(view.status.promise_s));
        }
        if let Some(stopped) = view.status.stopped {
            text::note(ui, tr(stopped.text()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::epaint::Shape;
    use fades_capability::{AudioResult, Backend, DeviceId, Env, StemsResult, limits};

    /// The longest line of text the page may show.
    const MAX_CHARS: usize = 16;

    fn tested(c: Capability) -> Status {
        let l = limits(&c, Env::default());
        Status {
            auto: Auto {
                max_decks: l.max_decks,
                live_stems_decks: l.live_stems_decks,
                stem_model: Some(l.stem_model).filter(|m| *m != StemModel::Off),
                keylock: l.keylock.unwrap_or_default(),
            },
            tested: Some((c, l)),
            ..Status::default()
        }
    }

    fn core_ml_ipad() -> Capability {
        Capability {
            device: DeviceId {
                platform: "ios".into(),
                model: Some("iPad13,18".into()),
                ..DeviceId::default()
            },
            measured_at: 1_796_774_400,
            backend: Backend::CoreMl,
            hop_s: 2.925,
            audio: AudioResult {
                headroom_pct_2: Some(96.0),
                headroom_pct_4: Some(92.0),
                ..AudioResult::default()
            },
            stems: StemsResult {
                window_s: [Some(0.45), Some(0.45), Some(0.5)],
                ..StemsResult::default()
            },
            ..Capability::default()
        }
    }

    /// Every piece of text the page painted, and the filled rectangles.
    fn paint(status: Status) -> (Vec<String>, usize) {
        paint_in(status, vec2(800.0, 900.0))
    }

    fn paint_in(status: Status, size: egui::Vec2) -> (Vec<String>, usize) {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut settings = Settings::default();
        let mut view = View {
            status,
            ..View::default()
        };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| section(ui, &mut settings, &mut view));
        });
        output.textures_delta.clear();
        let (mut texts, mut rects) = (Vec::new(), 0);
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut texts, &mut rects);
        }
        (texts, rects)
    }

    fn collect(shape: &Shape, texts: &mut Vec<String>, rects: &mut usize) {
        match shape {
            Shape::Text(t) => texts.push(t.galley.text().to_owned()),
            Shape::Rect(_) => *rects += 1,
            Shape::Vec(inner) => inner.iter().for_each(|s| collect(s, texts, rects)),
            _ => {}
        }
    }

    #[test]
    fn the_load_reads_as_the_99th_then_the_mean() {
        assert_eq!(load_text(70.0, Some(48.0)), "70 % \u{b7} 48 %");
        assert_eq!(load_text(70.4, None), "70 %");
        assert_eq!(load_text(100.0, Some(100.0)), "100 % \u{b7} 100 %");
    }

    #[test]
    fn a_result_is_bars_and_tiles_with_no_prose() {
        let (texts, rects) = paint(tested(core_ml_ipad()));
        assert!(rects >= 6, "bars and tiles are painted: {rects}");
        for want in [
            "iPad13,18",
            "GPU Core ML",
            "9 Dec 2026",
            "8 %",
            "6.5\u{d7}",
            "1.5\u{d7}",
        ] {
            assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
        }
        for text in &texts {
            assert!(
                text.chars().count() <= MAX_CHARS || text == "iPad13,18",
                "too long: {text}"
            );
        }
    }

    #[test]
    fn live_stems_decks_show_their_own_speed_against_real_time_not_seconds() {
        let mut c = core_ml_ipad();
        // The one worker takes 0.45 s a window whatever the decks: each deck
        // gets a share, so 1, 2 and 4 decks read differently.
        c.stems.window_s = [Some(0.45), Some(0.45), Some(0.45)];
        let (texts, _) = paint(tested(c));
        for want in [
            "1 deck",
            "2 decks",
            "4 decks",
            "6.5\u{d7}",
            "3.2\u{d7}",
            "1.6\u{d7}",
        ] {
            assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
        }
        assert!(!texts.iter().any(|t| t.ends_with(" s")), "{texts:?}");
        for label in ["2 decks + stems", "4 decks + stems"] {
            assert!(texts.iter().any(|t| t == label), "{label}");
        }
    }

    #[test]
    fn a_phone_of_unknown_model_shows_no_device_name() {
        let mut c = core_ml_ipad();
        c.device.model = None;
        let (texts, _) = paint(tested(c));
        assert!(!texts.iter().any(|t| t.to_lowercase().contains("ipad")));
        assert!(!texts.iter().any(|t| t.to_lowercase().contains("iphone")));
    }

    #[test]
    fn a_skipped_stem_run_is_an_x_and_an_untested_device_shows_only_the_tiles() {
        let mut c = core_ml_ipad();
        c.stems.window_s = [Some(5.5), None, None];
        let (texts, _) = paint(tested(c));
        assert!(texts.iter().any(|t| t == "x"), "{texts:?}");
        let (texts, _) = paint(Status::default());
        assert!(texts.iter().any(|t| t == "Result"));
        assert!(texts.iter().all(|t| t.chars().count() <= 20), "{texts:?}");
    }

    fn keylock_capability(light: (f32, u32), fine: (f32, u32)) -> Capability {
        let mut c = core_ml_ipad();
        let set = |(h, d): (f32, u32)| fades_capability::CaseSet {
            headroom_pct_2: Some(h),
            headroom_pct_4: Some(h),
            headroom_pct_2s: Some(h),
            headroom_pct_4s: Some(h),
            dropouts_4s: d,
            ..fades_capability::CaseSet::default()
        };
        c.audio = c.audio.with_set(&set(light));
        c.audio.fine = set(fine);
        c
    }

    #[test]
    fn each_case_shows_light_on_the_left_and_fine_on_the_right_with_the_drops() {
        let c = keylock_capability((82.0, 0), (12.0, 3));
        for size in [vec2(390.0, 1400.0), vec2(1180.0, 900.0)] {
            let (texts, rects) = paint_in(tested(c.clone()), size);
            assert!(rects >= 8, "bars are painted: {rects}");
            for want in [
                "Light",
                "Fine",
                "2 decks + stems",
                "18 %",
                "88 %",
                "3 drops",
            ] {
                assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
            }
            assert!(
                !texts.iter().any(|t| t.starts_with("Keylock ")),
                "no separate rows"
            );
            let at = |what: &str| texts.iter().position(|t| t == what);
            assert!(
                at("18 %") < at("88 %"),
                "Light (18 %) comes before Fine (88 %)"
            );
            for text in &texts {
                assert!(
                    text.chars().count() <= MAX_CHARS || text == "iPad13,18",
                    "too long: {text}"
                );
            }
        }
    }

    #[test]
    fn the_keylock_tile_follows_the_pick_and_the_decks_tiles_the_engine_in_use() {
        // Fine allows 2 decks where Light allows 4: Light is the pick.
        let c = keylock_capability((82.0, 0), (12.0, 0));
        let (texts, _) = paint(tested(c));
        assert!(texts.iter().any(|t| t == "Keylock"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Auto"), "{texts:?}");
        let l = limits(&keylock_capability((82.0, 0), (12.0, 0)), Env::default());
        assert_eq!(l.keylock, Some(KeylockQuality::Light));
        // Both fit: Fine.
        let m = limits(&keylock_capability((82.0, 0), (60.0, 0)), Env::default());
        assert_eq!(m.keylock, Some(KeylockQuality::Fine));
    }

    #[test]
    fn the_tile_and_the_preferences_row_are_one_setting() {
        // The tile and the Keylock quality row in Preferences are both
        // `keylock_select` over `Settings::limits.keylock`: the one value
        // shows in the chip, the tile's select and the row's select, and the
        // choice wins over what the test picked.
        let status = tested(keylock_capability((34.0, 0), (82.0, 0)));
        let painted = |choice| {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let mut settings = Settings::default();
            settings.limits.keylock = choice;
            let mut view = View {
                status: status.clone(),
                ..View::default()
            };
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    section(ui, &mut settings, &mut view);
                    let mut row = settings.limits.keylock;
                    keylock_select(ui, "keylock quality", &mut row);
                });
            });
            output.textures_delta.clear();
            let mut texts = Vec::new();
            for clipped in &output.shapes {
                collect(&clipped.shape, &mut texts, &mut 0);
            }
            texts
        };
        let count = |texts: &[String], what: &str| texts.iter().filter(|t| *t == what).count();
        let light = painted(Choice::Manual(KeylockQuality::Light));
        // The column headings say Light and Fine once each.
        assert_eq!(
            count(&light, "Light"),
            3 + 1,
            "chip and both selects: {light:?}"
        );
        assert_eq!(
            count(&light, "Fine"),
            1,
            "only the heading: Manual wins over Auto's Fine: {light:?}"
        );
        let fine = painted(Choice::Manual(KeylockQuality::Fine));
        assert_eq!(count(&fine, "Fine"), 3 + 1, "{fine:?}");
        let auto = painted(Choice::Auto);
        assert_eq!(
            count(&auto, "Auto"),
            count(&light, "Auto") + 2,
            "both keylock selects say Auto: {auto:?}"
        );
        assert_eq!(
            count(&auto, "Fine"),
            1 + 1,
            "the chip follows the test's pick: {auto:?}"
        );
    }

    #[test]
    fn the_zones_run_green_amber_red_to_the_limit() {
        assert_eq!(zone(8.0, 70.0), PLAY);
        assert_eq!(zone(60.0, 70.0), ORANGE);
        assert_eq!(zone(90.0, 70.0), toolkit::palette().danger);
    }
}
