//! The two decks of a row in one strip above the decks, interleaved: one
//! line with their whole waveforms, the first deck's as a half wave above
//! it, the second deck's below. The stems' controls are in the decks.

use eframe::egui::{self, Rect, Ui};
use fades_engine::{Command, DeckState};

use super::parts::Area;
use super::{BigWave, DeckView, ZoomKind, strip};
use crate::theme;
use crate::waveform::Edge;
use crate::waveform::sections::Sides;

/// A deck's half of the strip `whole` with the whole waveforms
/// interleaved, over `x`: `(area, wave)`, one line in the middle, the first
/// deck's (`upper`) above it, the second deck's below; each wave mirrored
/// about the line.
pub fn whole_half(whole: Rect, upper: bool, x: egui::Rangef) -> (Rect, Rect) {
    let line = whole.center().y;
    let ys = if upper {
        whole.top()..=line
    } else {
        line..=whole.bottom()
    };
    (
        Rect::from_x_y_ranges(x, ys),
        Rect::from_x_y_ranges(x, whole.y_range()),
    )
}

/// How far left of its place a deck's letter, `size` tall, goes: in halves
/// too short for it (`height`) the two letters stand side by side, the
/// `first` deck's on the left, and not one on the other.
fn letter_aside(height: f32, size: f32, first: bool) -> f32 {
    // (A capital takes about three quarters of its size.)
    if first && height < size * 0.75 {
        size
    } else {
        0.0
    }
}

/// The edge of a deck's half its sections go to: the strip's outer one, at
/// the top for the first deck (`upper`), at the foot for the second. The two
/// decks' cue tags so meet on the line between them; the bar numbers go
/// next to the sections (`Sides::half`).
fn sections_edge(upper: bool) -> Edge {
    if upper { Edge::Top } else { Edge::Foot }
}

impl DeckView {
    /// Whether the deck shares the strip with the other deck of its row,
    /// interleaved: asked for, and its big view in the strip above the
    /// decks.
    pub fn interleaves(&self) -> bool {
        self.parts.big_wave == BigWave::Interleaved && self.parallel_strip().is_some()
    }

    /// The deck's half of the interleaved strip `whole` (the first deck's,
    /// `upper`, or the second's): its half wave, its marks, the zoom buttons
    /// and its letter. A right-click opens the layout panel, a drag moves
    /// the track and a track dropped loads to the deck.
    pub fn strip_interleaved(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (whole, upper): (Rect, bool),
        out: &mut Vec<Command>,
    ) {
        self.stem_block = None;
        self.wave_rect = Some(whole);
        let state = &self.scrolled(state);
        let window = self.zoom_window(state, ZoomKind::Strip);
        let (area, wave) = whole_half(whole, upper, whole.x_range());
        self.interleaved_wave(ui, (area, wave), window, state);
        self.interleaved_marks(ui, (area, upper), (window, state), out);
    }

    /// Over the deck's half `area` (the first deck's, `upper`, or the
    /// second's) showing `window`: its mouse area, the marks, the zoom
    /// buttons and the letter.
    fn interleaved_marks(
        &mut self,
        ui: &mut Ui,
        (area, upper): (Rect, bool),
        (window, state): ((f64, f64), &DeckState),
        out: &mut Vec<Command>,
    ) {
        let id = ui.scope_id().with(("interleaved", self.index));
        let response = ui.interact(area, id, super::waveforms::zoom_sense());
        self.drag_track(&response, area, window, state, out);
        self.track_drop(ui, &response);
        self.layout_popup(&response, Area::BigView);
        self.wheel_zoom(ui, (area, window), ZoomKind::Strip);
        let starts = self.section_starts();
        let sides = Sides::half(area, sections_edge(upper));
        if let Some(id) = self.big_marks(ui, (area, window), (state, &starts), sides, out) {
            self.open_cue_menu(ui.ctx(), id);
        }
        self.zoom_buttons(ui, area, ZoomKind::Strip);
        let t = theme::get(ui.ctx());
        let playhead = crate::waveform::x_of(area, (0.0, 1.0), super::PLAYHEAD_AT);
        let size = strip::letter_size(2.0 * area.height());
        let aside = letter_aside(area.height(), size, self.index.is_multiple_of(2));
        ui.painter().text(
            strip::letter_end(area, playhead) - egui::vec2(aside, 0.0),
            egui::Align2::RIGHT_CENTER,
            self.letter(),
            egui::FontId::proportional(size),
            t.deck_ink(self.index),
        );
    }

    /// The deck's whole waveform as a half wave in `area`, mirrored about
    /// the middle of `wave`, with its playhead.
    fn interleaved_wave(
        &mut self,
        ui: &Ui,
        (area, wave): (Rect, Rect),
        window: (f64, f64),
        state: &DeckState,
    ) {
        let t = theme::get(ui.ctx());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, t.well);
        let mut texture = self.zoom_texture.take();
        let peaks = match self.loaded.as_ref().filter(|_| state.loaded) {
            Some(loaded) => Some(&loaded.peaks),
            None => self
                .recording()
                .map(crate::waveform::live::LivePeaks::peaks),
        };
        if let Some(peaks) = peaks {
            let place = (&painter, wave, window);
            self.paint_zoomed(
                ui,
                place,
                (peaks, state.position_s),
                ("strip", &mut texture),
            );
        }
        self.zoom_texture = texture;
        let x = crate::waveform::x_of(area, window, state.position_s);
        crate::waveform::marker(&painter, area, x, t.danger, 2.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn whole() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 80.0))
    }

    #[test]
    fn letters_stand_side_by_side_only_in_halves_too_short_for_them() {
        // A computer's big strip: one over the other.
        assert!(letter_aside(22.0, 24.0, true).abs() < 1e-4);
        // A phone's: the first deck's goes left, the other stays.
        assert!((letter_aside(6.0, 14.0, true) - 14.0).abs() < 1e-4);
        assert!(letter_aside(6.0, 14.0, false).abs() < 1e-4);
    }

    #[test]
    fn the_sections_stay_at_the_strip_s_outer_edges() {
        assert_eq!(sections_edge(true), Edge::Top);
        assert_eq!(sections_edge(false), Edge::Foot);
    }

    #[test]
    fn the_whole_waves_share_one_line_in_the_middle() {
        let x = egui::Rangef::new(40.0, 100.0);
        let (above, up) = whole_half(whole(), true, x);
        let (below, down) = whole_half(whole(), false, x);
        let line = whole().center().y;
        assert_eq!((above.top(), above.bottom()), (whole().top(), line));
        assert_eq!((below.top(), below.bottom()), (line, whole().bottom()));
        assert_eq!(up.center().y, line);
        assert_eq!(down, up, "both mirrored about the same line");
    }
}
