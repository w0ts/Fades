//! An Overbridge deck's panel under its header: the box picker when
//! several boxes are plugged in, the play that starts and stops the box's
//! sequencer beside the buttons of its routes (a Digitone II) and its
//! settings, the viewer of what the box plays (scrolling waveform, meter,
//! spread, spectrum and scope), and under the viewer, in a place of their
//! own, a Digitone II's four stems' controls (another box plays its main
//! alone).

use eframe::egui::{self, Rect, Sense, Ui, UiBuilder, vec2};
use fades_engine::{Command, DeckCommand};

use super::layout_menu::{ROW, panel_button, panel_text_button};
use super::{DeckEvent, DeckView};
use crate::i18n::tr;
use crate::toolkit::{self, Icon, Space};

/// The least height the viewer shows in.
const VIEW_LEAST: f32 = 30.0;

/// A panel of an Overbridge deck, open over the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Dn2Panel {
    Settings,
    Routes,
}

/// How the room under the buttons is shared: the viewer's height on top,
/// and whether the stems' controls (`controls` tall) fit under it, `gap`
/// apart. The viewer never runs under the controls.
pub(super) fn split_room(left: f32, controls: f32, gap: f32, groups: bool) -> (f32, bool) {
    let stems = groups && left >= controls;
    if stems {
        ((left - controls - gap).max(0.0), true)
    } else {
        (left.max(0.0), false)
    }
}

impl DeckView {
    /// The box's panel, `height` tall across the width left.
    pub(crate) fn dn2_view(&mut self, ui: &mut Ui, height: f32, out: &mut Vec<Command>) {
        let width = ui.available_width();
        let top = ui.cursor().top();
        self.box_picker(ui, width);
        self.dn2_buttons(ui, width, out);
        let two_rows = self.split.stems;
        let left = height - (ui.cursor().top() - top);
        let controls = super::stem_row::controls_height(two_rows);
        let groups = self.dn2.look.as_ref().is_some_and(crate::dn2::Look::groups);
        let (view, stems) = split_room(left, controls, Space::S, groups);
        let (room, _) = ui.allocate_exact_size(vec2(width, left.max(0.0)), Sense::hover());
        if view >= VIEW_LEAST {
            let rect = Rect::from_min_size(room.min, vec2(width, view));
            let ui = &mut ui.new_child(UiBuilder::new().max_rect(rect));
            self.live_input_view(ui, view);
        }
        if stems {
            let rect =
                Rect::from_min_max(egui::pos2(room.left(), room.bottom() - controls), room.max);
            let ui = &mut ui.new_child(UiBuilder::new().max_rect(rect));
            self.stem_controls_row(ui, two_rows, out);
        }
        self.dn2_panels(ui.ctx());
    }

    /// Play across the row, then the routes (a Digitone II) and the
    /// settings as icons.
    fn dn2_buttons(&mut self, ui: &mut Ui, width: f32, out: &mut Vec<Command>) {
        let Some(look) = &self.dn2.look else {
            return;
        };
        let (playing, groups) = (look.playing, look.groups());
        let icons = if groups { 2.0 } else { 1.0 };
        let gap = ui.spacing().item_spacing.x;
        let play_width = (width - icons * (ROW + gap)).max(ROW);
        let mut open = None;
        ui.horizontal(|ui| {
            let (icon, text) = if playing {
                (Icon::Pause, tr("Stop"))
            } else {
                (Icon::Play, tr("Play"))
            };
            if ui
                .add(panel_button(icon, text, playing, play_width))
                .clicked()
            {
                out.push(Command::Deck(self.index, DeckCommand::TogglePlay));
            }
            let square = vec2(ROW, ROW);
            if groups
                && ui
                    .add(toolkit::Button::icon(Icon::Stems).size(square))
                    .on_hover_text(tr("Routes: where each of the box's tracks goes"))
                    .clicked()
            {
                open = Some(Dn2Panel::Routes);
            }
            if ui
                .add(toolkit::Button::icon(Icon::Sliders).size(square))
                .on_hover_text(tr("The box's settings: latency, starts, shift"))
                .clicked()
            {
                open = Some(Dn2Panel::Settings);
            }
        });
        if open.is_some() {
            self.dn2_panel = open;
        }
    }

    /// Sends the box's settings as edited in a panel.
    pub(super) fn send_box_settings(&mut self, settings: crate::dn2::box_settings::BoxSettings) {
        let Some(look) = &mut self.dn2.look else {
            return;
        };
        if look.settings == settings {
            return;
        }
        look.settings = settings;
        self.events.push(DeckEvent::OverbridgeSettings {
            deck: self.index,
            settings,
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stems_get_their_own_room_under_the_viewer() {
        let (view, stems) = split_room(200.0, 41.0, 4.0, true);
        assert!(stems);
        assert_eq!(view + 4.0 + 41.0, 200.0, "side by side, no overlap");
        assert_eq!(
            split_room(30.0, 41.0, 4.0, true),
            (30.0, false),
            "no room: the viewer alone"
        );
        assert_eq!(
            split_room(200.0, 41.0, 4.0, false),
            (200.0, false),
            "a box without stems"
        );
        assert_eq!(split_room(-5.0, 41.0, 4.0, false), (0.0, false));
    }
}
