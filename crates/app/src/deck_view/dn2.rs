//! An Overbridge deck's panel under its header: the play that starts and
//! stops the box's sequencer, SYNC (always on) and MASTER beside the
//! buttons of its snapshot and its settings (in the header beside the
//! cover, or here under a small header), the viewer of
//! what the box plays (scrolling waveform, meter, spread, spectrum and
//! scope), and under the viewer, in a place of their own, a Digitone II's
//! four stems' controls, on one line when they fit (another box plays its
//! main alone).

use eframe::egui::{self, Rect, Sense, Ui, UiBuilder, vec2};
use fades_engine::{Command, DeckCommand, DeckState, SyncState};

use super::big_view::{BigView, StemPlace};
use super::layout_menu::ROW;
use super::{DeckEvent, DeckView, ZoomKind};
use crate::i18n::tr;
use crate::toolkit::{self, Icon, Space};

/// The box picker's accessible name.
const PICKER: &str = "Change the box";

/// The least height the viewer shows in.
const VIEW_LEAST: f32 = 30.0;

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

/// "Not connected" in the middle of the box's panel `place`, readable over
/// its greyed lines.
fn not_connected(ui: &Ui, place: Rect) {
    let t = crate::theme::get(ui.ctx());
    // Not faded with the panel's greyed controls.
    let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(place);
    let font = egui::FontId::proportional(crate::toolkit::Type::TITLE);
    let text = painter.layout_no_wrap(tr("Not connected").to_owned(), font, t.well_ink);
    let at = Rect::from_center_size(place.center(), text.size());
    painter.rect_filled(at.expand(Space::S), 0.0, t.well);
    painter.galley(at.min, text, t.well_ink);
}

impl DeckView {
    /// The box's panel, `height` tall across the width left.
    pub(crate) fn dn2_view(
        &mut self,
        ui: &mut Ui,
        (state, height): (&DeckState, f32),
        out: &mut Vec<Command>,
    ) {
        let width = ui.available_width();
        let top = ui.cursor().top();
        // The header carries the buttons: beside its cover, on the title's
        // line when it is small.
        self.snapshot_line(ui, width);
        let two_rows = super::stem_row::controls_two_rows(width);
        let left = height - (ui.cursor().top() - top);
        let controls = super::stem_row::controls_height(two_rows);
        let groups = self.dn2.look.as_ref().is_some_and(crate::dn2::Look::groups);
        // The four groups' lanes in place of the one waveform, their
        // controls on them when so placed (the User, 2026-12-23).
        let lanes = groups && self.parts.big_view == BigView::StemLanes && self.lanes_ready();
        let on_lanes = lanes && self.parts.stem_place(self.parts.position) == StemPlace::OnBigView;
        let (view, stems) = split_room(left, controls, Space::S, groups && !on_lanes);
        let (room, _) = ui.allocate_exact_size(vec2(width, left.max(0.0)), Sense::hover());
        if view >= VIEW_LEAST {
            let rect = Rect::from_min_size(room.min, vec2(width, view));
            let ui = &mut ui.new_child(UiBuilder::new().max_rect(rect));
            if lanes {
                if let Some(wave) = self.live_input_panel(ui, view) {
                    self.box_lanes(ui, state, (wave, on_lanes), out);
                }
            } else {
                self.live_input_view(ui, view);
            }
        }
        if stems {
            let rect =
                Rect::from_min_max(egui::pos2(room.left(), room.bottom() - controls), room.max);
            let ui = &mut ui.new_child(UiBuilder::new().max_rect(rect));
            self.stem_controls_row(ui, two_rows, out);
        }
        if view >= VIEW_LEAST && self.box_absent() {
            let place = Rect::from_min_size(room.min, vec2(width, view));
            not_connected(ui, place);
        }
        self.dn2_panels(ui.ctx());
        self.snapshot_popup(ui.ctx());
    }

    /// The box's four groups as lanes in `wave` (the panel's waveform
    /// place), with their controls on them when `controls`.
    fn box_lanes(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (wave, controls): (Rect, bool),
        out: &mut Vec<Command>,
    ) {
        let gaps = super::stem_row::LANE_GAP * (fades_engine::STEMS - 1) as f32;
        let lane = ((wave.height() - gaps) / fades_engine::STEMS as f32).max(1.0);
        let child = &mut ui.new_child(UiBuilder::new().max_rect(wave));
        self.stem_row(child, state, (lane, ZoomKind::Deck), (true, controls), out);
        self.panel_switches(ui, wave);
    }

    /// Play (the deck's own play button), SYNC (always on: the box
    /// follows) and MASTER of a box that follows the clock, then saving a
    /// snapshot, the box's settings (with a Digitone II's routes) and a
    /// Digitone II's editor as icons, on the row `ui` lays out.
    pub(super) fn dn2_buttons(&mut self, ui: &mut Ui, sync: &SyncState, out: &mut Vec<Command>) {
        let Some(look) = &self.dn2.look else {
            return;
        };
        let play = ui.add(super::bottom::play_look(look.playing).size(super::bottom::PLAY_SIZE));
        crate::learn_mode::tag(
            ui,
            play.rect,
            fades_control::Action::PlayPause { deck: self.index },
        );
        if play.clicked() {
            out.push(Command::Deck(self.index, DeckCommand::TogglePlay));
        }
        if look.groups() {
            self.sync_buttons(ui, sync, false, out);
        }
        let Some(look) = &self.dn2.look else {
            return;
        };
        let save = super::dn2_snapshot::save_button(ui, look);
        let open = ui
            .add(toolkit::Button::icon(Icon::Sliders).size(vec2(ROW, ROW)))
            .on_hover_text(tr("The box's settings: latency and routes"))
            .clicked();
        if open {
            self.dn2_popup = super::Dn2Popup::Settings;
        }
        if crate::dn2::editor_rules::offered(look) {
            let hint = tr("Editor");
            let ready = crate::dn2::editor_rules::ready(look);
            let editor = ui.add_enabled(
                ready,
                toolkit::Button::icon(Icon::Pencil).size(vec2(ROW, ROW)),
            );
            // Its name is its accessible label.
            editor.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ready, hint));
            let editor = editor
                .on_hover_text(hint)
                .on_disabled_hover_text(tr("Editor (once the box's sound comes in)"));
            if editor.clicked() {
                self.events.push(DeckEvent::OverbridgeEditor(self.index));
            }
        }
        if save {
            self.open_snapshot_popup();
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

    /// The box the deck plays, as a small button right after the deck's
    /// title (which names the box), in either header, that lists the boxes
    /// plugged in that play here, and the deck's own box when it is not
    /// plugged in.
    pub(super) fn box_picker(&mut self, ui: &mut Ui) {
        use crate::dn2::remembered::{picker_entries, picker_label};
        let Some(look) = &self.dn2.look else {
            return;
        };
        let entries = picker_entries(look.chosen.as_ref(), &look.boxes);
        if entries.is_empty() {
            return;
        }
        let label = look.chosen.as_ref().map_or_else(
            || tr("Pick a box").to_string(),
            |id| {
                crate::dn2::box_label(
                    id,
                    &look.boxes,
                    crate::dn2::remembered::known(&look.device_names, id),
                )
            },
        );
        let button = ui
            .add(toolkit::Button::icon(Icon::ChevronDown).size(vec2(ROW, ROW)))
            .on_hover_text(format!("{label}: {}", tr("click to change the box")));
        // Its name is its accessible label.
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr(PICKER)));
        let mut picked = None;
        egui::Popup::menu(&button).show(|ui| {
            for entry in &entries {
                let on = look.chosen.as_ref().is_some_and(|c| c.matches(&entry.id));
                let label = picker_label(entry, &look.boxes, &look.device_names);
                if crate::widgets::choice(ui, on, &label).clicked() {
                    picked = Some(entry.id.clone());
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
