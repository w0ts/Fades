//! A DN2 deck's panel under its header: the play that starts and stops the
//! DN2's sequencer, and the four track groups' stem controls.

use eframe::egui::Ui;
use fades_engine::{Command, DeckCommand};

use super::DeckView;
use super::layout_menu::panel_button;
use crate::i18n::tr;
use crate::toolkit::Icon;

impl DeckView {
    /// The DN2's panel, `height` tall across the width left.
    pub(crate) fn dn2_view(&mut self, ui: &mut Ui, height: f32, out: &mut Vec<Command>) {
        let playing = self.dn2.look.as_ref().is_some_and(|look| look.playing);
        let width = ui.available_width();
        let top = ui.cursor().top();
        let (icon, text) = if playing {
            (Icon::Pause, tr("Stop"))
        } else {
            (Icon::Play, tr("Play"))
        };
        if ui.add(panel_button(icon, text, playing, width)).clicked() {
            out.push(Command::Deck(self.index, DeckCommand::TogglePlay));
        }
        let two_rows = self.split.stems;
        let left = height - (ui.cursor().top() - top);
        if left >= super::stem_row::controls_height(two_rows) {
            self.stem_controls_row(ui, two_rows, out);
        }
    }
}
