//! The DVS page: what every DVS deck shares (how the record is read, what
//! a lifted and a dropped needle do), each turntable input's calibration,
//! and each DVS deck's own settings. The deck's DVS panel edits the same
//! settings (`TimecodeSettings::panel` and `take_panel`): a change in one
//! shows in the other.

use eframe::egui::{self, Ui};
use fades_engine::DECKS;

use super::{Settings, search};
use crate::deck_view::{
    DvsRowsView, dvs_correction_grid, dvs_deck_rows, dvs_label_width, dvs_needle_rows, dvs_slider,
    dvs_top_rows,
};
use crate::i18n::tr;
use crate::timecode::tuning::{DvsTuning, KNOCK_HOLD_S, NEEDLE_LIFT_S, NEEDLE_MOVE_S};
use crate::timecode::{DeckMonitor, DeckTimecode, TimecodeSettings};
use crate::toolkit::{self, Space, text};

/// The tuning sliders' length.
const SLIDER: f32 = 240.0;

/// The page, with the device's `inputs` for the input pairs and what each
/// deck reads now (`monitors`).
pub(super) fn section(ui: &mut Ui, s: &mut Settings, inputs: u16, monitors: &[DeckMonitor; DECKS]) {
    every_deck(ui, &mut s.timecode);
    ui.add_space(Space::XL);
    calibrations(ui, s);
    ui.add_space(Space::XL);
    decks(ui, s, inputs, monitors);
}

/// One tuning slider: its title, more words it is found by, its hover, its
/// range and how its value reads.
struct Row {
    title: &'static str,
    also: &'static str,
    hint: &'static str,
    range: (f64, f64),
    field: fn(&mut DvsTuning) -> &mut f64,
    shown: fn(f32) -> String,
}

fn seconds(v: f32) -> String {
    format!("{v:.2} s")
}

const ROWS: [Row; 4] = [
    Row {
        title: "Knock Tolerance",
        also: "knock bump shake vibration hold",
        hint: "How long the deck plays on at its speed when a knock shakes the \
               needle off the record's code",
        range: KNOCK_HOLD_S,
        field: |t| &mut t.knock_hold_s,
        shown: seconds,
    },
    Row {
        title: "Needle Lift",
        also: "lifted needle up air",
        hint: "How long without the record's code counts as the needle lifted",
        range: NEEDLE_LIFT_S,
        field: |t| &mut t.needle_lift_s,
        shown: seconds,
    },
    Row {
        title: "Needle Drop Distance",
        also: "needle drop move jump groove",
        hint: "Adaptive: how far from the deck's place a lifted needle must land \
               for the deck to jump there (seconds of record). Exact always \
               jumps to the needle.",
        range: NEEDLE_MOVE_S,
        field: |t| &mut t.needle_move_s,
        shown: seconds,
    },
    Row {
        title: "Smoothing",
        also: "response pitch speed jitter steady",
        hint: "Left: the speed follows the hand sooner; right: it is steadier. \
               The middle is the default.",
        range: (0.0, 1.0),
        field: |t| &mut t.smoothing,
        shown: |v| format!("{:.0} %", v * 100.0),
    },
];

/// What every deck shares: the tuning, then what a lifted and a dropped
/// needle do.
fn every_deck(ui: &mut Ui, timecode: &mut TimecodeSettings) {
    search::heading(ui, "Every Deck");
    ui.add_space(Space::M);
    let defaults = DvsTuning::default();
    egui::Grid::new("dvs tuning")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            for row in &ROWS {
                search::title_with(ui, row.title, row.also).on_hover_text(tr(row.hint));
                let default = *(row.field)(&mut defaults.clone());
                tuning_slider(ui, (row.field)(&mut timecode.tuning), row, default);
                ui.end_row();
            }
        });
    let reset = ui
        .add_enabled(
            timecode.tuning != defaults,
            toolkit::Button::new("Defaults"),
        )
        .on_hover_text(tr("Every value above back to its default"));
    if reset.clicked() {
        timecode.tuning = defaults;
    }
    ui.add_space(Space::L);
    // The same rows as the decks' DVS panels.
    let mut needles = DeckTimecode {
        lost: timecode.lost,
        needle_drop: timecode.needle_drop,
        ..DeckTimecode::default()
    };
    dvs_needle_rows(ui, &mut needles);
    timecode.lost = needles.lost;
    timecode.needle_drop = needles.needle_drop;
}

/// A tuning value's slider. The value changes only when moved, and its
/// default (a double click) is the exact default.
fn tuning_slider(ui: &mut Ui, value: &mut f64, row: &Row, default: f64) {
    let (lo, hi) = row.range;
    let mut shown = *value as f32;
    let range = (lo as f32..=hi as f32, default as f32);
    if dvs_slider(ui, &mut shown, range, SLIDER, &row.shown) {
        *value = if shown.to_bits() == (default as f32).to_bits() {
            default
        } else {
            f64::from(shown)
        };
    }
}

/// The inputs to calibrate: those calibrated, then the DVS decks' others.
fn calibrated_inputs(s: &Settings) -> Vec<(u16, u16)> {
    let mut inputs: Vec<(u16, u16)> = s
        .timecode
        .calibrations
        .all()
        .iter()
        .map(|c| c.input)
        .collect();
    let decks = (0..DECKS)
        .filter(|&d| s.timecode.decks[d].on)
        .filter_map(|d| s.input_routing.decks[d]);
    for input in decks {
        if !inputs.contains(&input) {
            inputs.push(input);
        }
    }
    inputs.sort_unstable();
    inputs
}

/// Each input's calibration: Balance, Phase and Reset.
fn calibrations(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "Calibration");
    ui.add_space(Space::S);
    text::hint(
        ui,
        tr(
            "Fades measures each input once per session, when its record first \
            plays steadily. An input set by hand here stays as it is until Reset, \
            or Auto in the deck's DVS panel.",
        ),
    );
    ui.add_space(Space::M);
    let inputs = calibrated_inputs(s);
    if inputs.is_empty() {
        text::note(ui, tr("No DVS deck has an input yet."));
        return;
    }
    let labels = dvs_label_width(ui);
    for input in inputs {
        text::caption(ui, &crate::mixer_view::input_label(Some(input)));
        let correction = s.timecode.calibrations.get(Some(input));
        let edited = dvs_correction_grid(ui, correction, ("dvs page calibration", input), labels);
        if edited != correction {
            s.timecode.calibrations = s.timecode.calibrations.set_by_hand(input, edited);
        }
        ui.add_space(Space::M);
    }
}

/// Each DVS deck's own settings, as its DVS panel shows them.
fn decks(ui: &mut Ui, s: &mut Settings, inputs: u16, monitors: &[DeckMonitor; DECKS]) {
    search::heading(ui, "Decks");
    ui.add_space(Space::M);
    let dvs: Vec<usize> = (0..DECKS).filter(|&d| s.timecode.decks[d].on).collect();
    if dvs.is_empty() {
        text::note(
            ui,
            tr("No deck is DVS: a deck turns DVS from its right-click menu (Deck type: DVS)."),
        );
        return;
    }
    for d in dvs {
        text::caption(
            ui,
            &format!("{} {}", tr("Deck"), fades_control::deck_letter(d)),
        );
        ui.push_id(("dvs page deck", d), |ui| {
            let mut deck = s.timecode.panel(d);
            let mut routing = s.input_routing.decks[d];
            let view = DvsRowsView {
                inputs,
                peaks: &[],
                monitor: &monitors[d],
            };
            dvs_top_rows(ui, &mut deck, &mut routing, d, view);
            dvs_deck_rows(ui, &mut deck, d);
            if deck != s.timecode.panel(d) {
                s.timecode.take_panel(d, deck);
            }
            s.input_routing.decks[d] = routing;
        });
        ui.add_space(Space::L);
    }
}
