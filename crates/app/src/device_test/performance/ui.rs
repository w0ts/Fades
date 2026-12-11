//! The Performance page's models list and test rows, painted with the
//! page's own bars (`device_test::ui`): no sentences, only titles of a word or two, names,
//! sizes, numbers with units, bars and buttons. The page itself is
//! `device_test::ui::section`, which calls these.

use crate::toolkit::{Space, Type};
use eframe::egui::{self, Color32, RichText, Ui};
use fades_capability::score::MIN_HEADROOM_PCT;
use fades_capability::{BenchBackend, Capability, Fail, Skipped, StemModel, realtime_factor};

use super::flow::{
    BenchState, Fetch, Flow, Group, Model, ModelRow, ScenarioRow, State, label, rows_of,
};
use crate::device_test::matrix::SoFar;
use crate::device_test::matrix::bench::BenchRow;
use crate::device_test::ui::{BAR_W, Bar, Fill, LABEL_W, PAIR_VALUE_W, VALUE_W, times, zone};
use crate::i18n::tr;
use crate::toolkit::{self, PLAY};

/// What was pressed in the models list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Download,
    Skip(Model),
}

/// A model's name needs more than a result's label does.
const NAME_W: f32 = 84.0;
/// The Skip button's room beside a model row.
const SKIP_W: f32 = 52.0;
/// What a row spends beside its bar: the label, the number, the gaps.
const SPACING: f32 = 8.0;
/// The speed that is real time: the marker of every speed bar.
const REAL_TIME: f32 = 1.0;
/// The shortest scale a speed bar has, in times real time.
const MIN_SPEED_SCALE: f32 = 2.0;
/// A scenario row's number column: the two loads, then the stem buffer or the
/// broken rule after them.
const ROW_VALUE_W: f32 = PAIR_VALUE_W + 84.0;

/// The bar's width for what is left of the line.
fn bar_width(ui: &Ui, label_w: f32, extra: f32) -> f32 {
    (ui.available_width() - label_w - VALUE_W - extra - 3.0 * SPACING).clamp(60.0, BAR_W)
}

/// A section's title.
pub(crate) fn title(ui: &mut Ui, text: &str) {
    ui.add_space(Space::L);
    ui.label(RichText::new(tr(text)).heading());
    ui.add_space(Space::L);
}

fn subtitle(ui: &mut Ui, text: &str) {
    ui.add_space(Space::M);
    ui.label(
        RichText::new(tr(text))
            .color(toolkit::palette().text_dim)
            .size(Type::BODY),
    );
}

/// The number column of a model row.
fn size_text(row: &ModelRow) -> String {
    match (row.fetch, row.size_mb) {
        (Fetch::Unavailable, _) | (_, None) => tr("n/a").to_owned(),
        (Fetch::Skipped, _) => tr("Skipped").to_owned(),
        (Fetch::Downloading(f), _) => format!("{:.0} %", f * 100.0),
        (_, Some(mb)) => format!("{mb} MB"),
    }
}

fn model_bar(ui: &mut Ui, row: &ModelRow, cmds: &mut Vec<Cmd>) {
    if row.fetch == Fetch::Installed {
        ui.horizontal(|ui| {
            ui.add_sized(
                [NAME_W, crate::device_test::ui::BAR_H],
                egui::Label::new(
                    RichText::new(tr(row.model.label())).color(toolkit::palette().text_dim),
                ),
            );
            ui.label(RichText::new("✓").color(PLAY));
        });
        return;
    }
    let p = toolkit::palette();
    let fill = match row.fetch {
        Fetch::Installed => Fill::Value(Some(1.0)),
        Fetch::Downloading(f) => Fill::Running(f.max(0.01)),
        Fetch::Failed => Fill::Value(None),
        Fetch::Missing | Fetch::Queued | Fetch::Skipped | Fetch::Unavailable => Fill::Waiting,
    };
    let text = size_text(row);
    let skippable = matches!(
        row.fetch,
        Fetch::Missing | Fetch::Queued | Fetch::Downloading(_) | Fetch::Failed
    );
    ui.horizontal(|ui| {
        Bar {
            label: row.model.label(),
            fill,
            full: 1.0,
            marker: 1.0,
            colour: if row.fetch == Fetch::Installed {
                PLAY
            } else {
                p.lit
            },
            text: &text,
            alert: "",
            note: "",
            mean: None,
            width: bar_width(ui, NAME_W, SKIP_W),
            label_w: NAME_W,
            value_w: VALUE_W,
            current: matches!(row.fetch, Fetch::Downloading(_)),
        }
        .show(ui);
        if skippable && ui.small_button(tr("Skip")).clicked() {
            cmds.push(Cmd::Skip(row.model));
        }
    });
}

/// Every model that this device can have is installed.
fn all_installed(flow: &Flow) -> bool {
    let mut any = false;
    for row in flow.models() {
        match row.fetch {
            Fetch::Installed => any = true,
            Fetch::Unavailable => {}
            _ => return false,
        }
    }
    any
}

/// The models: a row each, and the one Download. When all are installed the
/// section folds and shows a check by its title; the title opens it again.
pub fn models(ui: &mut Ui, flow: &Flow, cmds: &mut Vec<Cmd>) {
    let done = all_installed(flow);
    let id = ui.make_persistent_id("performance-models");
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, !done);
    // Folds once, when the last model arrives; opened by hand it stays open.
    let was_done = ui.data_mut(|d| {
        let before = d.get_temp::<bool>(id.with("done")).unwrap_or(done);
        d.insert_temp(id.with("done"), done);
        before
    });
    if done && !was_done {
        state.set_open(false);
    }
    ui.add_space(Space::L);
    ui.horizontal(|ui| {
        let heading = ui.add(
            egui::Label::new(
                RichText::new(tr("Models"))
                    .heading()
                    .color(toolkit::palette().text),
            )
            .sense(egui::Sense::click()),
        );
        if done {
            ui.label(RichText::new("✓").heading().color(PLAY));
        }
        if heading.clicked() {
            state.toggle(ui);
        }
    });
    ui.add_space(Space::L);
    state.show_body_unindented(ui, |ui| {
        for row in flow.models() {
            model_bar(ui, row, cmds);
            ui.add_space(Space::S);
        }
        ui.add_space(Space::L);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(flow.can_download(), egui::Button::new(tr("Download")))
                .clicked()
            {
                cmds.push(Cmd::Download);
            }
        });
    });
}

/// What a scenario row shows: its bar, number and the word after it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RowCell {
    pub fill: Fill,
    pub colour: Color32,
    pub text: String,
    /// In the danger colour after the number: the drops or the broken rule.
    pub alert: String,
    /// In the dim colour after the number: the stem buffer.
    pub note: String,
    /// Where the mean load stands on the bar.
    pub mean: Option<f32>,
    pub current: bool,
}

/// The few words for the rule a failed scenario broke.
fn fail_word(fail: Fail) -> String {
    match fail {
        Fail::Dropouts(n) => format!("{n} drops"),
        Fail::Stalls(_) => tr("stalls").to_owned(),
        Fail::Headroom(_) => tr("load").to_owned(),
        Fail::WorstCallback { .. } => tr("peak").to_owned(),
        Fail::Memory { .. } => tr("memory").to_owned(),
        Fail::NoBuffer => tr("no stems").to_owned(),
        Fail::StemsStarved(_) => tr("starved").to_owned(),
    }
}

/// "avg: 18% max: 32%": the mean and the slowest callback's load, in
/// percent of the callback's time (the 99th slowest's, "p99", for a result
/// saved before the slowest was recorded); without the mean when there is
/// none. The running rows and the finished ones read the same.
fn load_pair(avg: Option<f32>, max: Option<f32>, p99: f32) -> String {
    // A callback ten times its time is as bad as the page needs to say.
    let peak = max.map_or_else(
        || format!("p99: {p99:.0}%"),
        |m| format!("max: {:.0}%", m.min(999.0)),
    );
    match avg {
        Some(a) => format!("avg: {a:.0}% {peak}"),
        None => peak,
    }
}

/// "3 drops", after the loads; nothing when none dropped.
fn drops_text(dropouts: u32) -> String {
    if dropouts > 0 {
        format!("{dropouts} drops")
    } else {
        String::new()
    }
}

/// A running row's number and danger word: what its run counted so far,
/// read as a finished row reads; nothing before the count begins.
fn running_texts(so_far: Option<SoFar>) -> (String, String) {
    so_far.map_or_else(Default::default, |n| {
        (
            load_pair(Some(n.avg_load_pct), Some(n.max_load_pct), n.p99_load_pct),
            drops_text(n.dropouts),
        )
    })
}

/// "buffer 3.2 s": the least stems ready ahead of a playhead.
fn buffer_text(seconds: f32) -> String {
    format!("buffer {seconds:.1} s")
}

/// The number, the side figure and the danger word of a finished row: a
/// starved row shows its buffer in the danger colour, a drop or another
/// broken rule shows its word, else the buffer is the side figure.
fn finished_texts(row: &ScenarioRow, load: f32) -> (String, String, String) {
    let failed = row.state == State::Fail;
    let buffer = row.min_buffer_s.map(buffer_text);
    let alert = match row.fail {
        Some(Fail::StemsStarved(low)) if failed => buffer_text(low),
        Some(fail) if failed => fail_word(fail),
        _ => drops_text(row.dropouts),
    };
    let note = if alert.is_empty() {
        buffer.unwrap_or_default()
    } else {
        String::new()
    };
    (
        load_pair(row.avg_load_pct, row.max_load_pct, load),
        note,
        alert,
    )
}

/// How a scenario row stands as a bar.
pub(crate) fn row_cell(row: &ScenarioRow) -> RowCell {
    let p = toolkit::palette();
    let none = Color32::TRANSPARENT;
    let limit = 100.0 - MIN_HEADROOM_PCT;
    let blank = |fill, text: &str| RowCell {
        fill,
        colour: none,
        text: tr(text).to_owned(),
        alert: String::new(),
        note: String::new(),
        mean: None,
        current: false,
    };
    match row.state {
        State::Pending => blank(Fill::Waiting, ""),
        State::Running(f) => {
            let (text, alert) = running_texts(row.so_far);
            RowCell {
                fill: Fill::Running(f),
                colour: p.lit,
                text,
                alert,
                note: String::new(),
                mean: None,
                current: true,
            }
        }
        State::Pass | State::Fail => {
            let load = row.load_pct.unwrap_or(0.0);
            let passed = row.state == State::Pass;
            let (text, note, alert) = finished_texts(row, load);
            RowCell {
                fill: Fill::Value(Some(load)),
                colour: if passed { zone(load, limit) } else { p.danger },
                text,
                alert,
                note,
                mean: row.avg_load_pct,
                current: false,
            }
        }
        State::Skipped(Some(true)) => blank(Fill::Waiting, "ok"),
        State::Skipped(Some(false)) => blank(Fill::Value(None), ""),
        State::Skipped(None) => blank(Fill::Waiting, "skipped"),
    }
}

/// "first stems 2.9 s": how long the slowest deck of a finished live row
/// waited from play to its first stems; none for other rows.
fn wait_text(row: &ScenarioRow) -> Option<String> {
    let finished = matches!(row.state, State::Pass | State::Fail);
    row.first_stems_s
        .filter(|_| finished)
        .map(|s| format!("{} {s:.1} s", tr("first stems")))
}

fn scenario_row(ui: &mut Ui, row: &ScenarioRow) {
    let cell = row_cell(row);
    let label_w = LABEL_W + 36.0;
    let width = bar_width(ui, label_w, ROW_VALUE_W - VALUE_W);
    ui.horizontal(|ui| {
        Bar {
            label: &label(row.scenario),
            fill: cell.fill,
            full: 100.0,
            marker: 100.0 - MIN_HEADROOM_PCT,
            colour: cell.colour,
            text: &cell.text,
            alert: &cell.alert,
            note: &cell.note,
            mean: cell.mean,
            width,
            label_w,
            value_w: ROW_VALUE_W,
            current: cell.current,
        }
        .show(ui);
    });
    // The wait sits under the row's numbers, in small dim type.
    if let Some(wait) = wait_text(row) {
        let indent = label_w + width + 2.0 * ui.spacing().item_spacing.x;
        toolkit::text::hint_indented(ui, indent, wait);
    }
    ui.add_space(Space::XS);
}

/// The few words for why the bench gave no number.
fn skipped_word(why: &Skipped) -> &'static str {
    match why {
        Skipped::NoModel => "no model",
        Skipped::TooSlow => "too slow",
        Skipped::NotEnoughMemory => "memory",
        Skipped::Cancelled => "stopped",
        Skipped::Unsupported => "unsupported",
        Skipped::Failed(_) => "failed",
    }
}

/// The model's name in a bench row.
fn model_name(model: StemModel) -> &'static str {
    match model {
        StemModel::Short => "Fast",
        _ => "Best",
    }
}

/// One bench row as a bar: the speed against real time of the window of the
/// backend that model ran on, real time marked; the model in use says so.
fn bench_one(row: &BenchRow) -> (String, RowCell) {
    let p = toolkit::palette();
    let name = tr(model_name(row.model)).to_owned();
    match &row.bench {
        Err(why) => (
            name,
            RowCell {
                fill: Fill::Value(None),
                colour: Color32::TRANSPARENT,
                text: tr(skipped_word(why)).to_owned(),
                alert: String::new(),
                note: String::new(),
                mean: None,
                current: false,
            },
        ),
        Ok(b) => {
            let speed = realtime_factor(b.hop_s, b.window_s);
            let backend = match b.backend {
                BenchBackend::Gpu => "GPU",
                BenchBackend::Cpu => "CPU",
            };
            (
                format!("{backend} \u{b7} {name}"),
                RowCell {
                    fill: Fill::Value(Some(speed)),
                    colour: if speed >= 1.0 { PLAY } else { p.danger },
                    text: times(speed),
                    alert: String::new(),
                    note: if row.in_use {
                        tr("in use").to_owned()
                    } else {
                        String::new()
                    },
                    mean: None,
                    current: false,
                },
            )
        }
    }
}

/// How the stem bench stands as bars: one for each model, Best first.
pub(crate) fn bench_cells(state: &BenchState) -> Vec<(String, RowCell)> {
    let p = toolkit::palette();
    let both = |fill, colour, text: &str, current| {
        [StemModel::Long, StemModel::Short]
            .map(|m| {
                (
                    tr(model_name(m)).to_owned(),
                    RowCell {
                        fill,
                        colour,
                        text: tr(text).to_owned(),
                        alert: String::new(),
                        note: String::new(),
                        mean: None,
                        current,
                    },
                )
            })
            .to_vec()
    };
    let none = Color32::TRANSPARENT;
    match state {
        BenchState::Idle | BenchState::Off => Vec::new(),
        BenchState::Waiting => both(Fill::Waiting, none, "", false),
        BenchState::Running => both(Fill::Running(0.0), p.lit, "", true),
        BenchState::Skipped(why) => both(Fill::Value(None), none, skipped_word(why), false),
        BenchState::Done(rows) => rows.iter().map(bench_one).collect(),
    }
}

fn bench_row(ui: &mut Ui, bench: &BenchState) {
    let cells = bench_cells(bench);
    if cells.is_empty() {
        return;
    }
    subtitle(ui, "Stem bench");
    for (label, cell) in cells {
        let full = match cell.fill {
            Fill::Value(Some(v)) => (v * 1.25).max(MIN_SPEED_SCALE),
            _ => MIN_SPEED_SCALE,
        };
        ui.horizontal(|ui| {
            Bar {
                label: &label,
                fill: cell.fill,
                full,
                marker: REAL_TIME,
                colour: cell.colour,
                text: &cell.text,
                alert: "",
                note: &cell.note,
                mean: None,
                width: bar_width(ui, LABEL_W + 36.0, ROW_VALUE_W - VALUE_W),
                label_w: LABEL_W + 36.0,
                value_w: ROW_VALUE_W,
                current: cell.current,
            }
            .show(ui);
        });
        ui.add_space(Space::XS);
    }
}

/// "About 2 min" or "About 20 s": the time the test promises.
pub fn promise(secs: u32) -> String {
    if secs < 45 {
        format!("{} {} s", tr("About"), (secs.div_ceil(10) * 10).max(10))
    } else {
        format!("{} {} min", tr("About"), (secs + 30) / 60)
    }
}

/// The test: the stem bench, then the scenarios in their groups, as they
/// fill.
pub fn test(ui: &mut Ui, flow: &Flow) {
    draw(ui, flow.bench(), flow.rows());
}

/// A saved result, as the rows of a test.
pub fn result(ui: &mut Ui, c: &Capability) {
    let (bench, rows) = rows_of(c);
    draw(ui, &bench, &rows);
}

fn draw(ui: &mut Ui, bench: &BenchState, rows: &[ScenarioRow]) {
    bench_row(ui, bench);
    for group in Group::ALL {
        let rows: Vec<_> = rows
            .iter()
            .filter(|r| Group::of(r.scenario.stems) == group)
            // A row the others settle is not shown: a passing top scenario
            // makes the ones below it not worth a line.
            .filter(|r| !matches!(r.state, State::Skipped(Some(_))))
            .collect();
        if rows.is_empty() {
            continue;
        }
        subtitle(ui, group.title());
        for row in rows {
            scenario_row(ui, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_test::matrix::Update;
    use crate::device_test::matrix::bench::BenchReport;
    use crate::device_test::performance::flow::{BenchState as Bench, ScenarioRow as Row};
    use crate::device_test::ui::{Action, Status, View, section};
    use crate::prefs::Settings;
    use eframe::egui::epaint::Shape;
    use eframe::egui::{Context, vec2};
    use fades_capability::{KeylockQuality, Scenario, ScenarioResult, StemBench, StemMode};

    /// The longest line of text the page may show ("avg: 100% max: 999%").
    const MAX_CHARS: usize = 19;

    fn rows(fetches: [Fetch; 3]) -> Vec<ModelRow> {
        Model::ALL
            .into_iter()
            .zip(fetches)
            .zip([Some(172), Some(86), None])
            .map(|((model, fetch), size_mb)| ModelRow {
                model,
                size_mb,
                fetch,
            })
            .collect()
    }

    const FRESH: [Fetch; 3] = [Fetch::Missing, Fetch::Missing, Fetch::Unavailable];

    fn fresh() -> Flow {
        Flow::new(rows(FRESH))
    }

    struct Painted {
        texts: Vec<String>,
        fills: Vec<(f32, Color32)>,
        actions: Vec<Action>,
    }

    fn collect(shape: &Shape, p: &mut Painted) {
        match shape {
            Shape::Text(t) => p.texts.push(t.galley.text().to_owned()),
            Shape::Rect(r) if r.fill != Color32::TRANSPARENT => {
                p.fills.push((r.rect.width(), r.fill));
            }
            Shape::Vec(inner) => inner.iter().for_each(|s| collect(s, p)),
            _ => {}
        }
    }

    /// Paints the Performance page in a window of `size`, then (when `click`
    /// is given) clicks there and paints again.
    fn paint_in(flow: &Flow, size: egui::Vec2, click: Option<egui::Pos2>) -> Painted {
        let ctx = Context::default();
        crate::theme::apply(&ctx);
        let mut settings = Settings::default();
        let mut view = View::default();
        view.status = Status {
            flow: Some(flow.clone()),
            promise_s: 120,
            ..Status::default()
        };
        let mut actions = Vec::new();
        let mut run = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    section(ui, &mut settings, &mut view);
                });
            });
            output.textures_delta.clear();
            actions.extend(view.take_action());
            output
        };
        let output = if let Some(pos) = click {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(Vec::new());
            run(vec![egui::Event::PointerMoved(pos)]);
            run(vec![button(true)]);
            run(vec![button(false)])
        } else {
            run(Vec::new());
            run(Vec::new())
        };
        let mut painted = Painted {
            texts: Vec::new(),
            fills: Vec::new(),
            actions,
        };
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut painted);
        }
        painted
    }

    fn phone() -> egui::Vec2 {
        vec2(390.0, 1900.0)
    }

    fn ipad() -> egui::Vec2 {
        vec2(1180.0, 1900.0)
    }

    fn scenario(decks: u8, stems: StemMode, keylock: KeylockQuality) -> Scenario {
        Scenario {
            decks,
            stems,
            keylock,
        }
    }

    fn started() -> Flow {
        let mut f = fresh();
        f.download_all();
        for m in [Model::StemFast, Model::StemBest] {
            f.finished(m, true);
        }
        assert!(f.start_test(true));
        f
    }

    fn done(s: Scenario, passed: bool, headroom: f32, dropouts: u32, fail: Option<Fail>) -> Update {
        Update::Done {
            result: ScenarioResult {
                decks: s.decks,
                stems: s.stems,
                keylock: s.keylock,
                passed,
                headroom_pct: headroom,
                dropouts,
                ..ScenarioResult::default()
            },
            fail,
        }
    }

    fn fast_done() -> StemBench {
        StemBench {
            backend: BenchBackend::Cpu,
            model: StemModel::Short,
            window_s: 0.25,
            hop_s: 1.5,
            gpu_valid_db: None,
            cpu_window_s: Some(0.25),
        }
    }

    fn both_done(best: StemBench) -> BenchReport {
        BenchReport {
            best: Ok(best),
            fast: Ok(fast_done()),
        }
    }

    fn bench_done() -> StemBench {
        StemBench {
            backend: BenchBackend::Gpu,
            model: StemModel::Long,
            window_s: 1.0,
            hop_s: 3.0,
            gpu_valid_db: Some(40.0),
            cpu_window_s: None,
        }
    }

    #[test]
    fn the_page_lists_every_model_with_its_size_and_one_download_and_a_test_button() {
        for size in [phone(), ipad()] {
            let p = paint_in(&fresh(), size, None);
            for want in [
                "Models",
                "Stems Fast",
                "Stems Best",
                "Core ML",
                "172 MB",
                "86 MB",
                "n/a",
                "Download",
                "Test",
                "Result",
            ] {
                assert!(p.texts.iter().any(|t| t == want), "{want} in {:?}", p.texts);
            }
            assert!(
                !p.texts.iter().any(|t| t == "Similarity"),
                "the similarity model is not part of the test"
            );
            assert_eq!(p.texts.iter().filter(|t| *t == "Download").count(), 1);
            assert_eq!(p.texts.iter().filter(|t| *t == "Skip").count(), 2);
            for gone in ["Never", "Setup", "Done", "Start"] {
                assert!(!p.texts.iter().any(|t| t == gone), "{gone} is gone");
            }
            for t in &p.texts {
                assert!(t.chars().count() <= MAX_CHARS, "too long: {t}");
            }
        }
    }

    #[test]
    fn the_page_says_how_long_the_test_takes_before_it_starts() {
        for size in [phone(), ipad()] {
            let p = paint_in(&fresh(), size, None);
            assert!(p.texts.iter().any(|t| t == "About 2 min"), "{:?}", p.texts);
        }
        assert_eq!(promise(120), "About 2 min");
        assert_eq!(promise(100), "About 2 min");
        assert_eq!(promise(70), "About 1 min");
        assert_eq!(promise(18), "About 20 s");
        assert_eq!(promise(0), "About 10 s");
    }

    #[test]
    fn a_downloading_model_has_a_bar_and_an_installed_one_only_a_check() {
        let mut f = fresh();
        f.download_all();
        f.finished(Model::StemFast, true);
        f.progress(Model::StemBest, 0.5);
        let p = paint_in(&f, phone(), None);
        assert!(p.texts.iter().any(|t| t == "50 %"), "{:?}", p.texts);
        assert!(p.texts.iter().any(|t| t == "\u{2713}"), "{:?}", p.texts);
        assert!(!p.texts.iter().any(|t| t == "172 MB"), "{:?}", p.texts);
        let lit = toolkit::palette().lit;
        assert!(p.fills.iter().any(|(_, c)| *c == lit), "{:?}", p.fills);
    }

    #[test]
    fn with_every_model_installed_the_section_is_folded_with_a_check() {
        let mut f = fresh();
        f.download_all();
        for m in Model::ALL {
            f.finished(m, true);
        }
        let p = paint_in(&f, phone(), None);
        assert!(p.texts.iter().any(|t| t == "Models"), "{:?}", p.texts);
        assert!(p.texts.iter().any(|t| t == "\u{2713}"), "{:?}", p.texts);
        assert!(!p.texts.iter().any(|t| t == "Download"), "{:?}", p.texts);
        assert!(!p.texts.iter().any(|t| t == "Stems Fast"), "{:?}", p.texts);
    }

    #[test]
    fn skip_and_download_and_test_are_pressed_where_they_are() {
        let f = fresh();
        assert_eq!(paint_in(&f, phone(), None).actions.len(), 0);
        let mut got = Vec::new();
        for y in (10..330).step_by(8) {
            for x in (10..390).step_by(10) {
                got.extend(paint_in(&f, phone(), Some(egui::pos2(x as f32, y as f32))).actions);
            }
        }
        for want in [Action::Skip(Model::StemFast), Action::Download, Action::Run] {
            assert!(got.contains(&want), "{want:?} in {} presses", got.len());
        }
    }

    #[test]
    fn the_rows_of_the_grid_fill_live_in_their_groups_with_the_bench_first() {
        let mut f = started();
        let top = scenario(4, StemMode::Realtime, KeylockQuality::Fine);
        let two = scenario(2, StemMode::Offline, KeylockQuality::Light);
        f.apply(&Update::BenchDone(both_done(bench_done())));
        f.apply(&Update::Started(top));
        f.apply(&Update::Progress(top, 0.5, None));
        f.apply(&done(two, true, 66.0, 0, None));
        for size in [phone(), ipad()] {
            let p = paint_in(&f, size, None);
            for want in [
                "Stem bench",
                "GPU \u{b7} Best",
                "3.0\u{d7}",
                "CPU \u{b7} Fast",
                "6.0\u{d7}",
                "in use",
                "No stems",
                "Stem files",
                "Live stems",
                "4 decks \u{b7} Fine",
                "2 decks \u{b7} Fast",
                "p99: 34%",
                "Cancel",
            ] {
                assert!(p.texts.iter().any(|t| t == want), "{want} in {:?}", p.texts);
            }
            // One row of each of the twelve scenarios and a label for each.
            assert_eq!(
                p.texts
                    .iter()
                    .filter(|t| *t == "4 decks \u{b7} Fine")
                    .count(),
                3,
                "once in each group"
            );
            for t in &p.texts {
                assert!(t.chars().count() <= MAX_CHARS, "too long: {t}");
            }
            let lit = toolkit::palette().lit;
            let running = p.fills.iter().find(|(_, c)| *c == lit).map(|f| f.0);
            assert!(
                running.is_some_and(|r| r > 1.0 && r < BAR_W),
                "{:?}",
                p.fills
            );
        }
    }

    #[test]
    fn a_failed_scenario_is_red_with_its_rule_and_a_slow_bench_is_red_too() {
        let mut f = started();
        let top = scenario(4, StemMode::Realtime, KeylockQuality::Fine);
        let ok = scenario(2, StemMode::None, KeylockQuality::Light);
        f.apply(&done(top, false, 20.0, 5, Some(Fail::Dropouts(5))));
        f.apply(&done(ok, true, 70.0, 0, None));
        f.apply(&Update::BenchDone(both_done(StemBench {
            window_s: 5.0,
            ..bench_done()
        })));
        let p = paint_in(&f, ipad(), None);
        for want in ["p99: 80%", "5 drops", "p99: 30%", "0.6\u{d7}"] {
            assert!(p.texts.iter().any(|t| t == want), "{want} in {:?}", p.texts);
        }
        let danger = toolkit::palette().danger;
        let red = p.fills.iter().filter(|(_, c)| *c == danger).count();
        let green = p.fills.iter().filter(|(_, c)| *c == PLAY).count();
        assert!(red >= 2 && green >= 1, "red {red}, green {green}");
    }

    fn done_live(s: Scenario, avg: f32, headroom: f32, buffer: f32, fail: Option<Fail>) -> Update {
        Update::Done {
            result: ScenarioResult {
                decks: s.decks,
                stems: s.stems,
                keylock: s.keylock,
                passed: fail.is_none(),
                headroom_pct: headroom,
                avg_load_pct: Some(avg),
                // Ten points over the 99th slowest.
                max_load_pct: Some(110.0 - headroom),
                min_stem_buffer_s: Some(buffer),
                first_stems_s: Some(2.94),
                ..ScenarioResult::default()
            },
            fail,
        }
    }

    #[test]
    fn a_live_row_shows_both_loads_and_the_buffer_and_every_text_fits() {
        let mut f = started();
        let two = scenario(2, StemMode::Realtime, KeylockQuality::Fine);
        let four = scenario(4, StemMode::Realtime, KeylockQuality::Fine);
        let full = scenario(4, StemMode::Realtime, KeylockQuality::Light);
        f.apply(&done_live(two, 18.0, 68.0, 3.24, None));
        f.apply(&done_live(
            four,
            40.0,
            50.0,
            0.44,
            Some(Fail::StemsStarved(0.44)),
        ));
        f.apply(&done_live(full, 100.0, 0.0, 9.0, Some(Fail::Headroom(0.0))));
        for size in [phone(), ipad()] {
            let p = paint_in(&f, size, None);
            for want in [
                "avg: 18% max: 42%",
                "buffer 3.2 s",
                "buffer 0.4 s",
                "avg: 100% max: 110%",
                "first stems 2.9 s",
            ] {
                assert!(p.texts.iter().any(|t| t == want), "{want} in {:?}", p.texts);
            }
            for gone in ["hot", "slow"] {
                assert!(!p.texts.iter().any(|t| t == gone), "{gone} is gone");
            }
            for t in &p.texts {
                assert!(t.chars().count() <= MAX_CHARS, "too long: {t}");
            }
        }
    }

    #[test]
    fn a_running_row_shows_what_its_run_counted_so_far_as_a_finished_one_reads() {
        let mut f = started();
        let top = scenario(4, StemMode::Offline, KeylockQuality::Fine);
        f.apply(&Update::Started(top));
        f.apply(&Update::Progress(top, 0.3, None));
        let settling = paint_in(&f, ipad(), None);
        assert!(
            !settling.texts.iter().any(|t| t.starts_with("avg:")),
            "nothing counted yet: {:?}",
            settling.texts
        );
        let so_far = SoFar {
            dropouts: 42,
            avg_load_pct: 61.4,
            p99_load_pct: 99.6,
            max_load_pct: 123.2,
        };
        f.apply(&Update::Progress(top, 0.6, Some(so_far)));
        for size in [phone(), ipad()] {
            let p = paint_in(&f, size, None);
            for want in ["avg: 61% max: 123%", "42 drops"] {
                assert!(p.texts.iter().any(|t| t == want), "{want} in {:?}", p.texts);
            }
        }
        let cell = row_cell(f.rows().iter().find(|r| r.scenario == top).unwrap());
        assert!(cell.current && matches!(cell.fill, Fill::Running(_)));
        assert_eq!(cell.colour, toolkit::palette().lit, "marked as running");
        f.apply(&Update::Retrying(top));
        let again = row_cell(f.rows().iter().find(|r| r.scenario == top).unwrap());
        assert_eq!((again.text.as_str(), again.alert.as_str()), ("", ""));
    }

    #[test]
    fn the_loads_read_avg_then_max_with_colons() {
        assert_eq!(load_pair(Some(70.2), Some(92.4), 60.0), "avg: 70% max: 92%");
        assert_eq!(
            load_pair(Some(30.0), Some(4300.0), 60.0),
            "avg: 30% max: 999%"
        );
        assert_eq!(
            load_pair(Some(70.2), None, 99.0),
            "avg: 70% p99: 99%",
            "a result saved before the slowest was recorded"
        );
        assert_eq!(load_pair(None, None, 40.0), "p99: 40%");
        assert_eq!(drops_text(92), "92 drops");
        assert_eq!(drops_text(0), "");
    }

    fn row(state: State) -> Row {
        Row {
            scenario: scenario(2, StemMode::None, KeylockQuality::Light),
            state,
            load_pct: Some(40.0),
            dropouts: 0,
            avg_load_pct: None,
            max_load_pct: None,
            min_buffer_s: None,
            first_stems_s: None,
            retried: false,
            fail: None,
            so_far: None,
        }
    }

    #[test]
    fn only_a_finished_live_row_tells_its_wait_for_the_first_stems() {
        let waited = |state| Row {
            first_stems_s: Some(1.44),
            ..row(state)
        };
        assert_eq!(
            wait_text(&waited(State::Pass)).as_deref(),
            Some("first stems 1.4 s")
        );
        assert_eq!(
            wait_text(&waited(State::Fail)).as_deref(),
            Some("first stems 1.4 s"),
            "a starved row tells it too"
        );
        assert_eq!(wait_text(&waited(State::Running(0.4))), None);
        assert_eq!(wait_text(&row(State::Pass)), None, "not measured");
        let slowest = Row {
            first_stems_s: Some(99.94),
            ..row(State::Fail)
        };
        let text = wait_text(&slowest).unwrap();
        assert!(text.chars().count() <= MAX_CHARS, "too long: {text}");
    }

    #[test]
    fn every_state_of_a_row_reads_its_own_way() {
        let none = Color32::TRANSPARENT;
        let pending = row_cell(&row(State::Pending));
        assert_eq!((pending.fill, pending.text.as_str()), (Fill::Waiting, ""));
        let running = row_cell(&row(State::Running(0.3)));
        assert_eq!(running.fill, Fill::Running(0.3));
        assert!(running.current);
        let again = row_cell(&Row {
            retried: true,
            ..row(State::Running(0.5))
        });
        assert_eq!((again.fill, again.text.as_str()), (Fill::Running(0.5), ""));
        let pass = row_cell(&row(State::Pass));
        assert_eq!((pass.fill, pass.colour), (Fill::Value(Some(40.0)), PLAY));
        assert_eq!(pass.text, "p99: 40%", "no mean recorded: just the 99th");
        assert_eq!((pass.note.as_str(), pass.mean), ("", None));
        let both = row_cell(&Row {
            avg_load_pct: Some(18.0),
            min_buffer_s: Some(3.24),
            ..row(State::Pass)
        });
        assert_eq!(both.text, "avg: 18% p99: 40%");
        assert_eq!(
            (both.note.as_str(), both.mean),
            ("buffer 3.2 s", Some(18.0))
        );
        assert_eq!(both.alert, "");
        let starved = row_cell(&Row {
            avg_load_pct: Some(18.0),
            min_buffer_s: Some(0.44),
            fail: Some(Fail::StemsStarved(0.44)),
            ..row(State::Fail)
        });
        assert_eq!(starved.colour, toolkit::palette().danger);
        assert_eq!(
            (starved.alert.as_str(), starved.note.as_str()),
            ("buffer 0.4 s", "")
        );
        assert_eq!(fail_word(Fail::StemsStarved(0.4)), "starved");
        let drops = row_cell(&Row {
            min_buffer_s: Some(2.0),
            dropouts: 3,
            fail: Some(Fail::Dropouts(3)),
            ..row(State::Fail)
        });
        assert_eq!((drops.alert.as_str(), drops.note.as_str()), ("3 drops", ""));
        let implied = row_cell(&row(State::Skipped(Some(true))));
        assert_eq!((implied.fill, implied.text.as_str()), (Fill::Waiting, "ok"));
        assert_ne!(implied.colour, toolkit::palette().danger);
        assert_eq!(
            row_cell(&row(State::Skipped(Some(false)))).fill,
            Fill::Value(None)
        );
        let cannot = row_cell(&row(State::Skipped(None)));
        assert_eq!(
            (cannot.fill, cannot.text.as_str(), cannot.colour),
            (Fill::Waiting, "skipped", none)
        );
    }

    #[test]
    fn the_bench_shows_both_models_and_marks_the_one_in_use() {
        assert_eq!(bench_cells(&Bench::Idle).len(), 0);
        assert_eq!(bench_cells(&Bench::Off).len(), 0, "no stems, no bench");
        let cells = bench_cells(&Bench::Done(both_done(bench_done()).rows()));
        let labels: Vec<_> = cells.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(labels, ["GPU \u{b7} Best", "CPU \u{b7} Fast"]);
        assert_eq!(cells[0].1.text, "3.0\u{d7}");
        assert_eq!(cells[1].1.text, "6.0\u{d7}");
        assert_eq!(
            (cells[0].1.note.as_str(), cells[1].1.note.as_str()),
            ("in use", ""),
            "Best keeps up, so it is the one in use"
        );
        // A slow Best: the Fast one is in use, and Best shows red.
        let slow = StemBench {
            window_s: 5.0,
            ..bench_done()
        };
        let cells = bench_cells(&Bench::Done(both_done(slow).rows()));
        assert_eq!(
            (cells[0].1.note.as_str(), cells[1].1.note.as_str()),
            ("", "in use")
        );
        assert_eq!(cells[0].1.colour, toolkit::palette().danger);
    }

    #[test]
    fn a_model_with_no_number_says_why_in_its_own_row() {
        let report = BenchReport {
            best: Err(Skipped::NotEnoughMemory),
            fast: Ok(fast_done()),
        };
        let cells = bench_cells(&Bench::Done(report.rows()));
        assert_eq!(cells[0].0, "Best");
        assert_eq!(
            (cells[0].1.fill, cells[0].1.text.as_str()),
            (Fill::Value(None), "memory")
        );
        assert_eq!(cells[1].1.note, "in use", "the only one measured");
        let report = BenchReport {
            best: Ok(bench_done()),
            fast: Err(Skipped::Unsupported),
        };
        let cells = bench_cells(&Bench::Done(report.rows()));
        assert_eq!(cells[1].1.text, "unsupported");
        assert_eq!(cells[0].1.note, "in use");
        let none = bench_cells(&Bench::Skipped(Skipped::NoModel));
        assert_eq!(none.len(), 2);
        assert!(none.iter().all(|c| c.1.text == "no model"));
        let running = bench_cells(&Bench::Running);
        assert!(running.iter().all(|c| c.1.current));
    }

    #[test]
    fn a_saved_result_draws_both_bench_rows_and_an_old_one_its_single_row() {
        let mut c = Capability {
            stem_bench: Some(bench_done()),
            ..Capability::default()
        };
        let (old, _) = rows_of(&c);
        let Bench::Done(rows) = old else {
            panic!("the old row")
        };
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].in_use, "nothing to tell apart");
        c.stem_benches = vec![bench_done(), fast_done()];
        let (new, _) = rows_of(&c);
        let Bench::Done(rows) = new else {
            panic!("both rows")
        };
        let marks: Vec<_> = rows.iter().map(|r| (r.model, r.in_use)).collect();
        assert_eq!(marks, [(StemModel::Long, true), (StemModel::Short, false)]);
    }

    #[test]
    fn the_bench_rows_fit_their_width_on_a_phone_and_an_ipad() {
        let mut f = started();
        let report = BenchReport {
            best: Ok(bench_done()),
            fast: Ok(fast_done()),
        };
        f.apply(&Update::BenchDone(report));
        for size in [phone(), ipad()] {
            let p = paint_in(&f, size, None);
            for want in ["Stem bench", "GPU \u{b7} Best", "CPU \u{b7} Fast", "in use"] {
                assert!(p.texts.iter().any(|t| t == want), "{want} in {:?}", p.texts);
            }
            for t in &p.texts {
                assert!(t.chars().count() <= MAX_CHARS, "too long: {t}");
            }
        }
        let mut f = started();
        let report = BenchReport {
            best: Err(Skipped::NotEnoughMemory),
            fast: Err(Skipped::NoModel),
        };
        f.apply(&Update::BenchDone(report));
        let p = paint_in(&f, phone(), None);
        for want in ["Best", "Fast", "memory", "no model"] {
            assert!(p.texts.iter().any(|t| t == want), "{want} in {:?}", p.texts);
        }
    }
}
