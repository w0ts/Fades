//! The live key readout in the app's bar: the key of the main output, right
//! of the master meter (`crate::live_key`).

use eframe::egui::{self, FontId, Sense, Ui, vec2};

use crate::features::Feature;
use crate::{App, key_view, live_key, theme};

/// The readout's text size: the size of the app's numeric readouts.
const TEXT: f32 = 12.5;
/// Room on each side of the text.
const SIDE: f32 = 8.0;

impl App {
    /// Starts or stops following the main output's key with the feature
    /// switch and the engine.
    pub(crate) fn follow_live_key(&mut self) {
        let on = self.settings.features.on(Feature::LiveKey);
        let rate = self.engine.as_ref().ok().map(|e| e.info().sample_rate);
        if let Some(command) = self.live_key.sync(on, rate) {
            self.outbox.push(command);
        }
    }

    /// The readout's width: its widest text and the room on its sides.
    pub(super) fn live_key_width(ui: &Ui) -> f32 {
        let t = theme::get(ui.ctx());
        let text = ui
            .painter()
            .layout_no_wrap(live_key::widest_label(), FontId::monospace(TEXT), t.text)
            .size()
            .x;
        text + 2.0 * SIDE
    }

    /// The readout, `height` tall and as wide as its widest text: the root
    /// and scale in the key's colour when sure, dimmed while unsure, a faint
    /// dash when nothing tonal plays.
    pub(super) fn live_key_readout(&self, ui: &mut Ui, height: f32) {
        let t = theme::get(ui.ctx());
        let reading = self.live_key.reading();
        let font = FontId::monospace(TEXT);
        let (rect, _) =
            ui.allocate_exact_size(vec2(Self::live_key_width(ui), height), Sense::hover());
        let response = ui.interact(rect, egui::Id::unique(READOUT_ID), Sense::hover());
        let colour = reading
            .tonality
            .and_then(live_key::wheel_key)
            .map(key_view::key_colour);
        let (text, fill) = match (colour, reading.steady) {
            (Some(c), true) => (c, Some(c.lerp_to_gamma(t.base, 0.84))),
            (Some(_), false) => (t.text_dim, None),
            (None, _) => (t.text_faint, None),
        };
        let painter = ui.painter();
        if let Some(fill) = fill {
            painter.rect_filled(rect, 0.0, fill);
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            live_key::label(reading),
            font,
            text,
        );
        response.on_hover_text(live_key::tooltip(reading));
    }
}

/// The readout's id, for the tests.
pub(crate) const READOUT_ID: &str = "live key readout";

/// Whether the readout, `readout` wide, fits after the master row (`row`
/// wide without it) in the bar `left..right`: the row with the readout,
/// centred from `at`, must end `others` (what the bar holds right of it)
/// before the bar's right edge, `spacing` apart.
pub(super) fn readout_fits(
    (left, right): (f32, f32),
    at: f32,
    (row, readout): (f32, f32),
    spacing: f32,
    others: f32,
) -> bool {
    let total = row + spacing + readout;
    let start = at + super::centre::centred_gap((left, right), total, at);
    start + total + spacing + others <= right
}

#[cfg(test)]
mod tests {
    use super::readout_fits;

    #[test]
    fn the_readout_shows_only_with_room_before_the_right_side() {
        // A 900 wide row and a 270 wide right side: a 120 wide readout
        // needs the row and the right side to leave it room.
        let fits = |width: f32| readout_fits((0.0, width), 84.0, (900.0, 120.0), 6.0, 270.0);
        assert!(!fits(1000.0));
        assert!(
            !fits(1400.0),
            "centred, the row would run under the right side"
        );
        assert!(fits(1920.0));
        assert!(fits(2560.0));
    }
}
