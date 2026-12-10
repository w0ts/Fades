//! The input meter beside the DVS panel's scope: the chosen input pair's
//! peaks (the device's input meters, the same ones the input list shows),
//! a mark that holds the highest peak for a moment, and the clip light,
//! lit for a second after the input reached full scale.

use eframe::egui::{Id, Pos2, Sense, Stroke, Ui, pos2, vec2};

use super::dvs::DvsSetup;
use crate::clip_meter::{Hold, pair_levels};
use crate::i18n::tr;
use crate::live_input::analyser::{meter_fraction, to_db};

/// The meter, `height` tall (the scope's), at the cursor.
pub(super) fn show(ui: &mut Ui, setup: &DvsSetup, d: usize, height: f32) {
    let levels = pair_levels(&setup.peaks, setup.routing);
    let now = ui.input(|i| i.time);
    let id = Id::unique(("dvs input meter", d));
    let hold = ui
        .data(|data| data.get_temp::<Hold>(id))
        .unwrap_or_default()
        .step(levels, now);
    ui.data_mut(|data| data.insert_temp(id, hold));
    let (rect, _) = ui.allocate_exact_size(vec2(crate::clip_meter::WIDTH, height), Sense::hover());
    let bars = crate::clip_meter::draw(ui, rect, levels, hold.clipping(now));
    let f = meter_fraction(hold.peak);
    if f > 0.0 {
        let t = crate::theme::get(ui.ctx());
        let y = bars.rect.bottom() - bars.rect.height() * f;
        let ends: [Pos2; 2] = [pos2(bars.rect.left(), y), pos2(bars.rect.right(), y)];
        ui.painter().line_segment(ends, Stroke::new(1.5, t.text));
    }
    let db = |level: f32| to_db(level).max(-99.0);
    bars.on_hover_text(format!(
        "{} {:+.1} / {:+.1} dB\n{}",
        tr("Input peak"),
        db(levels[0]),
        db(levels[1]),
        tr("Red light: the input reached full scale, turn its gain down"),
    ));
}
