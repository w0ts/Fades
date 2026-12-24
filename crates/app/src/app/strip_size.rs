//! The height of the waveforms above the decks: one for all of them,
//! dragged on the bottom edge of the lowest one, where the decks under it
//! start. The decks keep their size; the browser gives the room, down to
//! its least height. A double-click goes back to the usual height.

use eframe::egui::{self, Rect, Sense, Stroke, Ui, pos2};

use crate::deck_view::strip;
use crate::deck_view::{DeckView, WaveAbove};
use crate::{App, theme};

/// How far above and under the edge a press still takes it.
const REACH: f32 = 4.0;

/// The edge while it is dragged.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StripDrag {
    /// How far the edge is under the pointer.
    grab: f32,
    scale: f32,
}

impl App {
    /// The strips on display, one per deck that has one.
    fn strips_shown(&self) -> Vec<(usize, WaveAbove)> {
        let live: Vec<bool> = self.decks.iter().map(|d| d.live).collect();
        crate::arrangement::arrange(self.settings.deck_count, &live)
            .decks
            .iter()
            .flatten()
            .flatten()
            .filter(|&&d| self.decks[d].parallel_strip().is_some())
            .map(|&d| (d, self.decks[d].strip_wave()))
            .collect()
    }

    /// The strips' heights added up.
    fn strips_total(&self, shown: &[(usize, WaveAbove)]) -> f32 {
        shown
            .iter()
            .filter_map(|&(d, _)| self.decks.get(d).and_then(DeckView::parallel_strip))
            .sum()
    }

    fn scale_strips(&mut self, shown: &[(usize, WaveAbove)], scale: f32) {
        for &(deck, wave) in shown {
            self.decks[deck].set_strip_height(strip::scaled(wave, scale));
        }
    }

    /// Gives every strip its height for this frame, in rows `width` wide:
    /// the one the User dragged, less where it would leave the browser too
    /// little (the height kept stays, for a taller window). The end of a
    /// drag keeps the height it reached.
    pub(crate) fn size_strips(&mut self, ctx: &egui::Context, width: f32) {
        if self.compact_hub() {
            return;
        }
        let shown = self.strips_shown();
        let mut scale = self
            .strip_drag
            .map_or(self.settings.strip_scale, |drag| drag.scale);
        self.scale_strips(&shown, scale);
        let total = self.strips_total(&shown);
        let block = self.layout_plan_in(width, f32::INFINITY).height;
        let over = block - self.decks_room;
        if scale > 1.0 && over > 0.0 {
            let waves: Vec<_> = shown.iter().map(|&(_, wave)| wave).collect();
            scale = strip::scale_for(&waves, total - over).max(1.0);
            self.scale_strips(&shown, scale);
        }
        if let Some(drag) = &mut self.strip_drag {
            drag.scale = scale;
            if !ctx.input(|i| i.pointer.any_down()) {
                self.settings.strip_scale = scale;
                self.strip_drag = None;
            }
        }
    }

    /// The edge under the lowest strip, at `edge` (over the decks and the
    /// strips, which were drawn before it).
    pub(crate) fn strip_edge(&mut self, ui: &Ui, edge: f32, across: egui::Rangef) {
        let shown = self.strips_shown();
        if shown.is_empty() {
            return;
        }
        let area = Rect::from_x_y_ranges(across, edge - REACH..=edge + REACH);
        let id = egui::Id::unique("strip edge");
        let response = ui.interact(area, id, Sense::click_and_drag());
        if response.double_clicked() {
            self.strip_drag = None;
            self.settings.strip_scale = 1.0;
            return;
        }
        if response.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            self.strip_drag = Some(StripDrag {
                grab: edge - press.y,
                scale: self.settings.strip_scale,
            });
        }
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let total = self.strips_total(&shown);
            let waves: Vec<_> = shown.iter().map(|&(_, wave)| wave).collect();
            if let Some(drag) = &mut self.strip_drag {
                let moved = pointer.y + drag.grab - edge;
                drag.scale = strip::scale_for(&waves, total + moved);
            }
        }
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            ui.painter().line_segment(
                [pos2(across.min, edge), pos2(across.max, edge)],
                Stroke::new(theme::BORDER, theme::get(ui.ctx()).accent),
            );
        }
    }
}
