//! The DVS panel's calibration of the deck's input: Auto, in the signal
//! band under its label, and under the band what Auto says and the folded
//! Adjust, with Balance and Phase (the Auto result, editable by hand) and
//! Reset. The correction is the input's, stored per input pair
//! (`timecode::calibration`).

use eframe::egui::{self, Ui};
use fades_engine::timecode::Correction;
use fades_engine::timecode::correction::{BALANCE_LIMIT_DB, PHASE_LIMIT_DEG};

use crate::i18n::tr;
use crate::timecode::calibration::{AutoView, Calibrate};
use crate::toolkit::ink::{self, Ink};
use crate::toolkit::{self, Fader, Space, text};

/// Room kept after each slider for its value.
const VALUE_WIDTH: f32 = 64.0;

/// Auto, lit while it measures.
pub(super) fn auto_button(ui: &mut Ui, auto: AutoView) -> Option<Calibrate> {
    let measuring = matches!(auto, AutoView::Measuring(_));
    ui.add(toolkit::Button::new("Auto").lit(measuring))
        .on_hover_text(tr(
            "Play the record: measures the input for two seconds and corrects \
             its level and phase, so the scope draws a circle",
        ))
        .clicked()
        .then_some(Calibrate::Auto)
}

/// What Auto says, in the value column: measuring, done, or why not.
pub(super) fn auto_line(ui: &mut Ui, auto: AutoView, indent: f32) {
    let (line, ink) = match auto {
        AutoView::Idle => return,
        AutoView::Measuring(share) => (
            format!("{} {:.0} %", tr("Measuring…"), share * 100.0),
            Ink::Dim,
        ),
        AutoView::Done => (tr("Input calibrated").to_owned(), Ink::Good),
        AutoView::Refused(why) => (tr(why.text()).to_owned(), Ink::Warn),
    };
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ink::label(ui, line, ink);
    });
}

/// Adjust, folded: Balance and Phase by hand, and Reset. `labels` is the
/// panel's label column.
pub(super) fn adjust(
    ui: &mut Ui,
    correction: Correction,
    d: usize,
    labels: f32,
) -> Option<Calibrate> {
    egui::CollapsingHeader::new(tr("Adjust"))
        .id_salt(("dvs adjust", d))
        .default_open(false)
        .show(ui, |ui| {
            correction_grid(ui, correction, ("dvs adjust grid", d), labels)
        })
        .body_returned
        .filter(|edited| *edited != correction)
        .map(Calibrate::Set)
}

/// Balance, Phase and Reset of an input's `correction`, in a grid whose
/// label column is `labels` wide: the correction as edited (the DVS panel's
/// Adjust and the DVS page).
pub(crate) fn correction_grid(
    ui: &mut Ui,
    correction: Correction,
    id: impl std::hash::Hash + std::fmt::Debug,
    labels: f32,
) -> Correction {
    let length = slider_length(ui, labels);
    let mut edited = correction;
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([super::dvs_rows::COLUMN_GAP, Space::S])
        .min_col_width(labels)
        .show(ui, |ui| {
            ui.label(tr("Balance"))
                .on_hover_text(tr("The right channel's level against the left's"));
            let limit = BALANCE_LIMIT_DB;
            slider(
                ui,
                &mut edited.balance_db,
                (-limit..=limit, 0.0),
                length,
                &signed("dB"),
            );
            ui.end_row();

            ui.label(tr("Phase"))
                .on_hover_text(tr("How far the two channels are from a quarter turn apart"));
            let limit = PHASE_LIMIT_DEG;
            slider(
                ui,
                &mut edited.phase_deg,
                (-limit..=limit, 0.0),
                length,
                &signed("°"),
            );
            ui.end_row();

            ui.label("");
            let reset = ui
                .add_enabled(!correction.is_none(), toolkit::Button::new("Reset"))
                .on_hover_text(tr("No correction for this input"));
            if reset.clicked() {
                edited = Correction::NONE;
            }
            ui.end_row();
        });
    edited
}

/// A value's text with its sign, one decimal and `unit`.
fn signed(unit: &'static str) -> impl Fn(f32) -> String {
    move |v| format!("{v:+.1} {unit}")
}

/// A slider's length in a grid whose label column is `labels` wide: the
/// rest of the row, less the room for its value.
fn slider_length(ui: &Ui, labels: f32) -> f32 {
    let room = ui.available_width() - labels - super::dvs_rows::COLUMN_GAP;
    (room - VALUE_WIDTH).max(VALUE_WIDTH)
}

/// A horizontal slider over `range`, `default` on a double click, with its
/// value as `shown` puts it after it. Whether it moved.
pub(crate) fn slider(
    ui: &mut Ui,
    value: &mut f32,
    (range, default): (std::ops::RangeInclusive<f32>, f32),
    length: f32,
    shown: &dyn Fn(f32) -> String,
) -> bool {
    ui.horizontal(|ui| {
        let moved = ui
            .add(
                Fader::new(value, range, default, length)
                    .horizontal()
                    .no_ticks()
                    .readout(shown),
            )
            .changed();
        text::note(ui, shown(*value));
        moved
    })
    .inner
}
