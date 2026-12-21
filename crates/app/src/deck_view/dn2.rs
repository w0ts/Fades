//! An Overbridge deck's panel under its header: the box picker when
//! several boxes are plugged in, the play that starts and stops the box's
//! sequencer, the viewer of what the box plays (scrolling
//! waveform, meter, spread, spectrum and scope), and on a Digitone II its
//! four track groups' stem controls (another box plays its main alone).

use eframe::egui::{self, Ui};
use fades_engine::{Command, DeckCommand};

use super::layout_menu::{panel_button, panel_text_button};
use super::{DeckEvent, DeckView};
use crate::i18n::tr;
use crate::toolkit::Icon;

/// The least height the viewer shows in.
const VIEW_LEAST: f32 = 30.0;

impl DeckView {
    /// The box's panel, `height` tall across the width left.
    pub(crate) fn dn2_view(&mut self, ui: &mut Ui, height: f32, out: &mut Vec<Command>) {
        let playing = self.dn2.look.as_ref().is_some_and(|look| look.playing);
        let width = ui.available_width();
        let top = ui.cursor().top();
        self.box_picker(ui, width);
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
        let controls = super::stem_row::controls_height(two_rows);
        let groups = self.dn2.look.as_ref().is_some_and(crate::dn2::Look::groups);
        let stems = groups && left >= controls;
        let view = if stems { left - controls } else { left };
        if view >= VIEW_LEAST {
            self.live_input_view(ui, view);
        }
        if stems {
            self.stem_controls_row(ui, two_rows, out);
        }
    }

    /// The box the deck plays, as a button that lists the boxes plugged in:
    /// only when there are several (one is taken without asking).
    fn box_picker(&mut self, ui: &mut Ui, width: f32) {
        let Some(look) = &self.dn2.look else {
            return;
        };
        if look.boxes.len() < 2 {
            return;
        }
        let label = look.chosen.as_ref().map_or_else(
            || tr("Pick a box").to_string(),
            |id| crate::dn2::box_label(id, &look.boxes),
        );
        let button = ui
            .add(panel_text_button(&label, look.chosen.is_some(), width))
            .on_hover_text(tr("The Overbridge box this deck plays (click to change)"));
        let mut picked = None;
        egui::Popup::menu(&button).show(|ui| {
            for id in &look.boxes {
                let on = look.chosen.as_ref().is_some_and(|c| c.matches(id));
                let label = crate::dn2::box_label(id, &look.boxes);
                if crate::widgets::choice(ui, on, &label).clicked() {
                    picked = Some(id.clone());
                    ui.close();
                }
            }
        });
        if let Some(id) = picked {
            self.events.push(DeckEvent::OverbridgeBox {
                deck: self.index,
                id,
            });
        }
    }
}
