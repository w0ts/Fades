//! Two pieces of the Fades Sync page that are about this device: the button
//! that removes the tracks without audio, and the question before a device
//! is removed (asked anywhere in the app while the page is not on show).

use eframe::egui::{self, Ui};

use super::Settings;
use crate::i18n::tr;
use crate::modal;
use crate::sync_host::Handle;
use crate::toolkit::text;
use crate::wifi_sync::rules::group_digits;

/// The button that deletes the tracks without a file on this device, and
/// how many the last press deleted.
pub(super) fn remove_row(ui: &mut Ui, handle: &Handle) {
    ui.horizontal(|ui| {
        if ui
            .button(tr("Remove tracks without audio"))
            .on_hover_text(tr(
                "Deletes the tracks that have no audio file on this device. The other devices keep theirs.",
            ))
            .clicked()
        {
            handle.borrow_mut().remove_audioless_tracks();
        }
        if let Some(n) = handle.borrow().removed_audioless() {
            text::note(ui, format!("{} {}", group_digits(n), tr("removed")));
        }
    });
}

/// The question before a device is removed, while it is open, and the ones
/// about most of a collection gone at once and two lists of the same name. Drawn by the Fades Sync page while it
/// shows, else by the app.
pub(crate) fn dialogs(ctx: &egui::Context, s: &mut Settings, handle: &Handle) {
    // One question at a time, the sharing terms before the others.
    if super::fades_sync_terms::dialog(ctx, s, handle) {
        return;
    }
    if !super::fades_sync_removal::dialog(ctx, s, handle) {
        super::fades_sync_ask::dialog(ctx, s, handle);
    }
    let mut host = handle.borrow_mut();
    let Some((id, name, ask)) = host.scope.forget.take() else {
        return;
    };
    let mut slot = Some(ask);
    let answer = modal::show(ctx, &mut slot);
    match (slot, answer) {
        (Some(ask), _) => host.scope.forget = Some((id, name, ask)),
        (None, Some(())) => {
            s.fades_sync = s.fades_sync.without_device(&id);
            host.note(format!("{} {name}", tr("Removed")));
        }
        (None, None) => {}
    }
}
