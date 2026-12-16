//! Library › File management: how long deleted files stay in Fades' own
//! trash, and Empty Trash. Only where the trash is the app's own (iPhone,
//! iPad): elsewhere the system keeps and empties its own.

use eframe::egui::Ui;

use super::{Global, search};
use crate::browser::TrashHeld;
use crate::i18n::tr;
use crate::toolkit::{Button, Role, Space, text};
use crate::trash::KeepFor;

/// What was asked: to empty it, or to keep files for another time.
pub(super) fn section(ui: &mut Ui, held: TrashHeld) -> Option<Global> {
    let mut chosen = held.keep;
    search::heading(ui, "Trash");
    search::title_with(ui, "Keep deleted files for", tr("Empty Trash"));
    ui.horizontal_wrapped(|ui| {
        for keep in KeepFor::ALL {
            search::radio(ui, &mut chosen, keep, keep.name());
        }
    });
    text::note(ui, chosen.line());
    ui.add_space(Space::S);
    let clicked = ui
        .horizontal(|ui| {
            let button = Button::new(tr("Empty Trash")).role(Role::Danger);
            let clicked = ui.add_enabled(held.can_empty(), button).clicked();
            text::note(ui, held.text());
            clicked
        })
        .inner;
    ui.add_space(Space::L);
    if clicked {
        return Some(Global::EmptyTrash);
    }
    (chosen != held.keep).then_some(Global::KeepDeletedFor(chosen))
}
