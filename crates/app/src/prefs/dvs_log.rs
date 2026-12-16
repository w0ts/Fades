//! The General page's DVS log rows: the log, its audio clips, and a way
//! to its folder.

use eframe::egui::Ui;

use super::{Global, Settings, search};
use crate::i18n::tr;
use crate::toolkit::text;

/// The rows; the folder button's action, when pressed.
pub(super) fn rows(ui: &mut Ui, s: &mut Settings) -> Option<Global> {
    let mut action = None;
    ui.horizontal(|ui| {
        search::title(ui, "DVS Log");
        search::radio(ui, &mut s.dvs_log, false, "Off");
        search::radio(ui, &mut s.dvs_log, true, "On");
    })
    .response
    .on_hover_text(tr(
        "Writes what the timecode decks go through (jumps, the lock, the signal) to a file \
         of its own, for finding playback problems.",
    ));
    ui.add_enabled_ui(s.dvs_log, |ui| {
        ui.horizontal(|ui| {
            search::title(ui, "Save Audio Clips Next to the Log");
            search::radio(ui, &mut s.dvs_clips, false, "Off");
            search::radio(ui, &mut s.dvs_clips, true, "On");
        })
        .response
        .on_hover_text(tr(
            "Saves about 10 seconds of a timecode deck's input around each problem, as it \
             came in, so it can be played through the decoder again.",
        ));
    });
    ui.horizontal(|ui| {
        if ui
            .add(crate::toolkit::Button::new(tr("Show DVS Log Folder")))
            .on_hover_text(tr("Shows the folder of the DVS logs in the file manager"))
            .clicked()
        {
            action = Some(Global::ShowDvsLogFolder);
        }
    });
    text::note(
        ui,
        tr("A new log starts each time the log is switched on. Both switches apply at once."),
    );
    action
}
