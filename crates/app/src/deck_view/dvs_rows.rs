//! The rows of a DVS deck's panel (opened by its DVS button), where its
//! settings are made: the record, its speed, the input pair (the same
//! setting and list as the deck's mixer strip), phono, polarity, what a
//! lifted needle does, where a dropped needle puts an absolute deck (one
//! setting for every deck), and the signal's readout, stacked in the band
//! the panel puts under the input pair, beside the scope (the mode is the
//! deck's ABS/REL/INT button). Every row fits the panel's narrow width
//! (texts wrap or are cut, long forms on hover).

use crate::toolkit::{Space, text};
use eframe::egui::{self, Color32, RichText, Ui, vec2};
use fades_engine::timecode::{Signal, TimecodeState};

use crate::i18n::tr;
use crate::select::select;
use crate::timecode::stability::{Grade, Stability};
use crate::timecode::{DeckMonitor, DeckTimecode, Lost, NeedleDrop, record_choices, record_label};

/// The record list's width: its short text fits; the long form is on hover.
const COMBO_WIDTH: f32 = 190.0;
const SMALL_COMBO_WIDTH: f32 = 120.0;
/// The input pair's button.
const PAIR_BUTTON: egui::Vec2 = vec2(120.0, 22.0);
/// The quality and steadiness bars, beside their figures.
const BAR: f32 = 40.0;

/// What the rows need besides the deck's settings: its input pair, the
/// device's inputs and their meters, and what the decoder reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RowsView<'a> {
    pub inputs: u16,
    pub peaks: &'a [f32],
    pub monitor: &'a DeckMonitor,
}

/// The grids' labels: both grids' label columns are as wide as the widest,
/// so the two line up.
const LABELS: [&str; 10] = [
    "Record",
    "Signal",
    "Speed",
    "Input",
    "Input Level",
    "Polarity",
    "Needle Lifted",
    "Absolute Mode",
    "Balance",
    "Phase",
];

/// The space between the label column and the value column.
pub(crate) const COLUMN_GAP: f32 = 12.0;

/// The label column's width: the widest label's.
pub(crate) fn label_width(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let painter = ui.painter();
    LABELS
        .iter()
        .map(|l| {
            painter
                .layout_no_wrap(tr(l).to_owned(), font.clone(), Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0, f32::max)
        .ceil()
}

/// A grid of the panel's rows, its label column at [`label_width`].
fn grid(ui: &Ui, name: &'static str, d: usize) -> egui::Grid {
    egui::Grid::new((name, d))
        .num_columns(2)
        .spacing([COLUMN_GAP, Space::M])
        .min_col_width(label_width(ui))
}

/// The rows above the signal band, editing `deck` and `routing` (the
/// deck's input pair): the record, its speed, the input pair.
pub(crate) fn top_rows(
    ui: &mut Ui,
    deck: &mut DeckTimecode,
    routing: &mut Option<(u16, u16)>,
    d: usize,
    view: RowsView<'_>,
) {
    grid(ui, "dvs grid", d).show(ui, |ui| {
        ui.label(tr("Record"));
        record_select(ui, deck, d, view.monitor);
        ui.end_row();

        ui.label(tr("Speed"));
        ui.horizontal(|ui| {
            crate::widgets::radio(ui, &mut deck.rpm_45, false, "33 rpm");
            crate::widgets::radio(ui, &mut deck.rpm_45, true, "45 rpm");
        });
        ui.end_row();

        ui.label(tr("Input"));
        crate::mixer_view::pair_picker(ui, routing, view.inputs, view.peaks, PAIR_BUTTON);
        ui.end_row();
    });
}

/// The rows under the signal band: phono, polarity, the lifted needle
/// and the absolute mode.
pub(crate) fn bottom_rows(ui: &mut Ui, deck: &mut DeckTimecode, d: usize) {
    grid(ui, "dvs grid below", d).show(ui, |ui| {
        deck_cells(ui, deck, d);
        needle_cells(ui, deck);
    });
}

/// The deck's own rows under the band (phono and polarity), in a grid of
/// their own (the DVS page).
pub(crate) fn deck_rows(ui: &mut Ui, deck: &mut DeckTimecode, d: usize) {
    grid(ui, "dvs grid deck", d).show(ui, |ui| deck_cells(ui, deck, d));
}

/// The lifted needle and the absolute mode, every deck's, in a grid of their own
/// (the DVS page).
pub(crate) fn needle_rows(ui: &mut Ui, deck: &mut DeckTimecode) {
    grid(ui, "dvs grid needle", 0).show(ui, |ui| needle_cells(ui, deck));
}

/// Phono and polarity, two rows of a grid.
fn deck_cells(ui: &mut Ui, deck: &mut DeckTimecode, d: usize) {
    ui.label(tr("Input Level"));
    crate::widgets::check(ui, &mut deck.phono, tr("Phono"))
        .on_hover_text(tr("The turntable is plugged straight in, at phono level"));
    ui.end_row();

    ui.label(tr("Polarity"));
    polarity_select(ui, &mut deck.invert, d);
    ui.end_row();
}

/// The lifted needle and the absolute mode, two rows of a grid.
fn needle_cells(ui: &mut Ui, deck: &mut DeckTimecode) {
    ui.label(tr("Needle Lifted")).on_hover_text(tr(
        "Every deck: plays on at its last speed, or stops, while the needle is up",
    ));
    ui.horizontal(|ui| {
        crate::widgets::radio(ui, &mut deck.lost, Lost::Continue, "Play on");
        crate::widgets::radio(ui, &mut deck.lost, Lost::Stop, "Stop");
    });
    ui.end_row();

    ui.label(tr("Absolute Mode")).on_hover_text(tr(
        "Every deck in ABS. Exact: the record's time is the track's time, \
         without cues, loops or SYNC. Adaptive: the record side spans the \
         track, cues, loops and SYNC work, and a needle drop counts from \
         where the deck is",
    ));
    ui.horizontal(|ui| {
        crate::widgets::radio(ui, &mut deck.needle_drop, NeedleDrop::Exact, "Exact");
        crate::widgets::radio(ui, &mut deck.needle_drop, NeedleDrop::Adaptive, "Adaptive");
    });
    ui.end_row();
}

/// The record list's shown text, short, and the long form for its hover.
/// A detected record is named only while the deck reads it: after the
/// record is turned over or changed, until the signal names it again, the
/// last one found is not shown as the one on the turntable.
pub(super) fn record_text(deck: &DeckTimecode, monitor: &DeckMonitor) -> (String, String) {
    let chosen = record_label(&deck.record);
    if !deck.record.is_empty() || deck.detected.is_empty() {
        return (chosen.clone(), chosen);
    }
    let name = record_label(&deck.detected);
    let speed = if deck.detected_45 { 45 } else { 33 };
    let read = monitor.state.filter(|_| monitor.active).is_some_and(|s| {
        s.signal == Signal::Ok
            && s.format.map(|f| f.definition().name) == Some(deck.detected.as_str())
    });
    if read {
        (
            format!("{name} ({})", tr("detected")),
            format!("{chosen}: {name}, {speed} rpm"),
        )
    } else {
        (
            tr("Detecting…").to_owned(),
            format!(
                "{chosen}: {} ({name}, {speed} rpm)",
                tr("not read now; the last one found")
            ),
        )
    }
}

fn record_select(ui: &mut Ui, deck: &mut DeckTimecode, d: usize, monitor: &DeckMonitor) {
    let (text, long) = record_text(deck, monitor);
    select(("dvs record", d), text)
        .width(COMBO_WIDTH)
        .truncate()
        .show(ui, |ui| {
            for (name, label) in record_choices() {
                if ui.selectable_label(deck.record == name, label).clicked() {
                    deck.record = name;
                }
            }
        })
        .response
        .on_hover_text(long);
}

fn polarity_select(ui: &mut Ui, invert: &mut Option<bool>, d: usize) {
    let label = |v: Option<bool>| match v {
        None => tr("Detect"),
        Some(false) => tr("As wired"),
        Some(true) => tr("Inverted"),
    };
    select(("dvs polarity", d), label(*invert))
        .width(SMALL_COMBO_WIDTH)
        .show(ui, |ui| {
            for v in [None, Some(false), Some(true)] {
                if ui.selectable_label(*invert == v, label(v)).clicked() {
                    *invert = v;
                }
            }
        });
}

/// What the decoder reads, stacked in the signal band's text column: the
/// lock lamp and state, the speed, the share read, the level and how
/// steady the speed is.
pub(crate) fn signal_column(ui: &mut Ui, monitor: &DeckMonitor) {
    let t = crate::theme::get(ui.ctx());
    let Some(state) = monitor.state.filter(|_| monitor.active) else {
        ui.horizontal_wrapped(|ui| {
            lamp(ui, t.text_dim.gamma_multiply(0.4));
            let why = if monitor.active {
                "Starting…"
            } else {
                "Choose the input pair above."
            };
            text::note(ui, tr(why));
        });
        return;
    };
    ui.horizontal(|ui| {
        let (color, text) = signal_text(&state, &t);
        lamp(ui, color);
        ui.label(tr(text));
        if state.past_safe {
            ui.label(RichText::new(tr("END")).color(t.danger)).on_hover_text(tr(
                "The needle is near the label: the deck plays on, its place is not taken from the needle",
            ));
        }
    });
    // Each bar is the column wide, its figure on the line above.
    let quality = tr("Share of the last second the record's code was read");
    ui.horizontal(|ui| {
        ui.monospace(format!("{:+.1} %", (state.pitch.abs() - 1.0) * 100.0));
        if state.inverted {
            text::note(ui, tr("inverted"));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("{:.0} %", state.quality * 100.0)).monospace())
                .on_hover_text(quality);
        });
    });
    crate::toolkit::text::share_bar(
        ui,
        vec2(ui.available_width().max(BAR), 8.0),
        state.quality,
        t.accent,
    )
    .on_hover_text(quality);
    stability_line(ui, (state.level, monitor.stability), &t);
}

/// The band's label, in the label column, on the line of the lamp (as tall
/// as it, so the two texts share their baseline).
pub(crate) fn signal_label(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.allocate_exact_size(vec2(0.0, LAMP), egui::Sense::hover());
        ui.label(tr("Signal"));
    });
}

/// The signal's level on the left and how steady the record's speed is on
/// the right (the speed's spread), the bar under them: full when steady.
fn stability_line(
    ui: &mut Ui,
    (level, stability): (f64, Option<Stability>),
    t: &crate::theme::Theme,
) {
    let hover = tr("How steady the record's speed is over the last seconds \
                    (its spread, a pitch fader move left out)");
    let (share, color, text) = match stability {
        Some(s) => {
            let color = match s.grade() {
                Grade::Steady => t.play,
                Grade::Wobbly => t.cue,
                Grade::Bad => t.danger,
            };
            (s.steady, color, wobble_text(s.wobble))
        }
        None => (0.0, t.play, "±– %".to_owned()),
    };
    ui.horizontal(|ui| {
        ui.monospace(format!("{} {:.0} %", tr("lvl"), level * 100.0))
            .on_hover_text(tr("The signal's level"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(text).monospace())
                .on_hover_text(hover);
        });
    });
    crate::toolkit::text::share_bar(
        ui,
        vec2(ui.available_width().max(BAR), 8.0),
        share as f32,
        color,
    )
    .on_hover_text(hover);
}

/// The speed's spread as shown: two decimals, a percent.
pub(super) fn wobble_text(wobble: f64) -> String {
    format!("±{wobble:.2} %")
}

fn signal_text(state: &TimecodeState, t: &crate::theme::Theme) -> (Color32, &'static str) {
    match state.signal {
        Signal::Ok => (t.play, "Locked"),
        Signal::Weak => (t.cue, "Speed only"),
        Signal::None => (t.text_dim.gamma_multiply(0.4), "No signal"),
    }
}

/// The lock lamp's size.
const LAMP: f32 = 12.0;

fn lamp(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(LAMP, LAMP), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_list_shows_a_short_name_and_the_long_form_on_hover() {
        use fades_engine::timecode::Format;
        let mut deck = DeckTimecode::default();
        let reading = |format: Format, signal: Signal| DeckMonitor {
            active: true,
            state: Some(TimecodeState {
                signal,
                format: Some(format),
                ..TimecodeState::default()
            }),
            ..DeckMonitor::default()
        };
        let idle = DeckMonitor::default();
        assert_eq!(
            record_text(&deck, &idle),
            (
                "Detect from the signal".to_owned(),
                "Detect from the signal".to_owned()
            )
        );
        "traktor_b".clone_into(&mut deck.detected);
        deck.detected_45 = true;
        let (shown, long) = record_text(&deck, &reading(Format::TraktorB, Signal::Ok));
        assert!(
            shown.ends_with(" (detected)") && shown.contains("side B") && !shown.contains("rpm"),
            "{shown}"
        );
        assert!(long.starts_with("Detect from the signal: ") && long.ends_with(", 45 rpm"));
        // The record turned over: side A on the turntable, the side B
        // decoder reads only its speed. Side B is not named as the record.
        for monitor in [
            reading(Format::TraktorB, Signal::Weak),
            reading(Format::TraktorB, Signal::None),
            idle.clone(),
        ] {
            let (shown, long) = record_text(&deck, &monitor);
            assert!(!shown.contains("side B"), "{shown}");
            assert!(
                long.contains("side B, 45 rpm"),
                "the last one in the hover: {long}"
            );
        }
        // A chosen record is shown as chosen.
        deck.record = "traktor_a".into();
        assert!(record_text(&deck, &idle).0.contains("side A"));
    }
}
