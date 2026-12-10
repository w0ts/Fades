//! The automatic transition on a deck's waveforms (`automation::span`).

use eframe::egui::{self, Rect};

use super::DeckView;
use crate::automation::span::MixMark;
use crate::{theme, waveform};

impl DeckView {
    /// Draws the transition in `rect`, which shows the seconds of `window`.
    pub(super) fn mix_marks(&self, painter: &egui::Painter, rect: Rect, window: (f64, f64)) {
        let Some(mark) = self.automatic.mix else {
            return;
        };
        let colour = theme::get(painter.ctx()).mix;
        match mark {
            MixMark::Out(s) => {
                let seconds = (s.start, s.swap, s.end);
                waveform::mix_span(painter, rect, window, seconds, colour);
            }
            MixMark::In(at_s) => waveform::mix_in(painter, rect, window, at_s, colour),
        }
    }
}
