//! A phone's column of buttons shows one side at a time: its pages (A/B,
//! C/D, A/B/C/D, Mixer, FX, Library) or its tools (snap, quantize, stems,
//! Link, REC, SET), each as wide and as tall as a page button,
//! then AUTO and MASTER side by side. The clock, the battery and the meters stand on the pages
//! side only. The tempo, as wide as the column, stands at the column's very
//! bottom on both sides, and under it, side by side, the switch between the
//! sides and the settings. The side stays as it was left.

use eframe::egui::{self, Ui};
use fades_engine::EngineState;

use super::layout::{PHONE_ROW_GAP, PHONE_TEMPO_SIZE};
use crate::i18n::tr;
use crate::{App, theme};

/// How many tools stand across the column.
const TOOLS_ACROSS: f32 = 1.0;
/// The room between two tools, and more of it over AUTO and MASTER: as
/// little as fits every tool on a small phone (`an_iphones_tools_fit...`).
const TOOL_GAP: f32 = 1.0;
const GROUP_GAP: f32 = 2.0;

/// How tall the column's foot is: two rows of `size` and the `gap` between.
pub(super) fn foot_height(size: egui::Vec2, gap: f32) -> f32 {
    2.0 * size.y + gap
}

/// The side a phone's column shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PhoneColumn {
    #[default]
    Pages,
    Tools,
}

impl PhoneColumn {
    /// The other side: what the switch goes to.
    fn other(self) -> Self {
        match self {
            Self::Pages => Self::Tools,
            Self::Tools => Self::Pages,
        }
    }

    /// The switch's label: the side it goes to.
    fn switch_label(self) -> &'static str {
        match self.other() {
            Self::Pages => "Pages",
            Self::Tools => "Tools",
        }
    }
}

impl App {
    /// The tools side, in the pages' place: the toggles one under the other,
    /// then AUTO and MASTER side by side; `size` is a page button's.
    pub(super) fn phone_tools_grid(&mut self, ui: &mut Ui, state: &EngineState, size: egui::Vec2) {
        let t = theme::get(ui.ctx());
        ui.vertical(|ui| {
            ui.set_width(size.x);
            ui.spacing_mut().item_spacing.y = TOOL_GAP;
            self.tools_group_pairs(ui, state, &t, (size.y, GROUP_GAP), TOOLS_ACROSS);
        });
    }

    /// The column's foot on both sides, at its very bottom: the tempo, then
    /// the switch to the other side beside the settings.
    pub(super) fn phone_column_foot(&mut self, ui: &mut Ui, state: &EngineState, size: egui::Vec2) {
        let t = theme::get(ui.ctx());
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        self.tempo_screen(ui, state, rect, &t, PHONE_TEMPO_SIZE);
        let half = egui::vec2(((size.x - PHONE_ROW_GAP) / 2.0).floor(), size.y);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = PHONE_ROW_GAP;
            let label = tr(self.phone_column.switch_label());
            let switch = ui.add(crate::toolkit::Button::new(label).size(half));
            if crate::learn_mode::live::clicked(&switch) {
                self.phone_column = self.phone_column.other();
            }
            self.hub_gear_button(ui, half);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_the_side_it_goes_to_and_goes_there() {
        assert_eq!(PhoneColumn::Pages.switch_label(), "Tools");
        assert_eq!(PhoneColumn::Tools.switch_label(), "Pages");
        assert_eq!(PhoneColumn::Pages.other().other(), PhoneColumn::Pages);
    }
}
