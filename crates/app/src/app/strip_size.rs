//! The height of the waveforms above the decks: one for each row of decks
//! (A/B, C/D), dragged on the bottom edge of the row's lowest one. The
//! decks and the other row's waveforms keep their size; the browser gives
//! the room, down to its least height. A double-click goes back to the
//! usual height.

use eframe::egui::{self, Rect, Sense, Stroke, Ui, pos2};

use crate::deck_view::strip;
use crate::deck_view::{DeckView, WaveAbove};
use crate::{App, theme};

/// How far above and under the edge a press still takes it.
const REACH: f32 = 4.0;

/// The rows of decks.
pub(crate) const ROWS: usize = fades_engine::DECKS / 2;

/// An edge while it is dragged.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StripDrag {
    row: usize,
    /// How far the edge is under the pointer.
    grab: f32,
    /// Every row's: the others stay as they showed when the drag began.
    scales: [f32; ROWS],
}

impl App {
    /// Row `row`'s strips on display, one per deck that has one.
    fn strips_shown(&self, row: usize) -> Vec<(usize, WaveAbove)> {
        let live: Vec<bool> = self.decks.iter().map(|d| d.live).collect();
        crate::arrangement::arrange(self.settings.deck_count, &live)
            .decks
            .iter()
            .flatten()
            .flatten()
            .filter(|&&d| d / 2 == row && self.decks[d].parallel_strip().is_some())
            .map(|&d| (d, self.decks[d].strip_wave()))
            .collect()
    }

    /// Row `row`'s strips' heights added up.
    fn strips_total(&self, row: usize) -> f32 {
        let shown = self.strips_shown(row);
        shown
            .iter()
            .filter_map(|&(d, _)| self.decks.get(d).and_then(DeckView::parallel_strip))
            .sum()
    }

    /// The scale at which row `row`'s strips are `total` tall together.
    fn scale_at(&self, row: usize, total: f32) -> f32 {
        let shown = self.strips_shown(row);
        let waves: Vec<_> = shown.iter().map(|&(_, wave)| wave).collect();
        strip::scale_for(&waves, total)
    }

    fn scale_strips(&mut self, row: usize, scale: f32) {
        for (deck, wave) in self.strips_shown(row) {
            self.decks[deck].set_strip_height(strip::scaled(wave, scale));
        }
    }

    /// Gives every strip its height for this frame, in rows `width` wide:
    /// the one the User dragged, less where it would leave the browser too
    /// little (the height kept stays, for a taller window). The row being
    /// dragged gives way first, else C and D's before A and B's. The end of
    /// a drag keeps the heights it reached.
    pub(crate) fn size_strips(&mut self, ctx: &egui::Context, width: f32) {
        if self.compact_hub() {
            return;
        }
        let mut scales = self
            .strip_drag
            .map_or(self.settings.strip_scales, |drag| drag.scales);
        for (row, &scale) in scales.iter().enumerate() {
            self.scale_strips(row, scale);
        }
        let dragged = self.strip_drag.map(|drag| drag.row);
        let others = (0..ROWS).rev().filter(|&row| Some(row) != dragged);
        let mut over = self.layout_plan_in(width, f32::INFINITY).height - self.decks_room;
        for row in dragged.into_iter().chain(others) {
            if over > 0.0 && scales[row] > 1.0 {
                let total = self.strips_total(row);
                scales[row] = self.scale_at(row, total - over).max(1.0);
                self.scale_strips(row, scales[row]);
                over -= total - self.strips_total(row);
            }
        }
        if let Some(drag) = &mut self.strip_drag {
            drag.scales = scales;
            if !ctx.input(|i| i.pointer.any_down()) {
                self.settings.strip_scales = scales;
                self.strip_drag = None;
            }
        }
    }

    /// The edge under each row's lowest strip, the last one's at `last`,
    /// where the lowest decks start (over the decks and the strips, which
    /// were drawn before).
    pub(crate) fn strip_edges(&mut self, ui: &Ui, last: f32, across: egui::Rangef) {
        let mut edge = last;
        for row in (0..ROWS).rev() {
            let strips = self.strips_shown(row).len();
            if strips > 0 {
                let above = edge - self.strips_total(row) - strips as f32 * theme::BORDER;
                self.strip_edge(ui, row, edge, across);
                edge = above;
            }
        }
    }

    fn strip_edge(&mut self, ui: &Ui, row: usize, edge: f32, across: egui::Rangef) {
        let area = Rect::from_x_y_ranges(across, edge - REACH..=edge + REACH);
        let id = egui::Id::unique(("strip edge", row));
        let response = ui.interact(area, id, Sense::click_and_drag());
        if response.double_clicked() {
            self.strip_drag = None;
            self.settings.strip_scales[row] = 1.0;
            return;
        }
        if response.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            self.strip_drag = Some(StripDrag {
                row,
                grab: edge - press.y,
                scales: self.scales_drawn(),
            });
        }
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
            && let Some(mut drag) = self.strip_drag
        {
            let moved = pointer.y + drag.grab - edge;
            drag.scales[row] = self.scale_at(row, self.strips_total(row) + moved);
            self.strip_drag = Some(drag);
        }
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            ui.painter().line_segment(
                [pos2(across.min, edge), pos2(across.max, edge)],
                Stroke::new(theme::BORDER, theme::get(ui.ctx()).accent),
            );
        }
    }

    /// Every row's scale as it shows (a short window's is less than the one
    /// kept); a row without strips keeps its own.
    fn scales_drawn(&self) -> [f32; ROWS] {
        std::array::from_fn(|row| {
            if self.strips_shown(row).is_empty() {
                self.settings.strip_scales[row]
            } else {
                self.scale_at(row, self.strips_total(row))
            }
        })
    }
}
