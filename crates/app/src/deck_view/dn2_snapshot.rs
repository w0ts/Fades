//! An Overbridge deck's snapshots: the button that saves the box's project
//! (a popup asks the name), the line that says how the work goes, and the
//! deck as a place to drop a snapshot from the library (the app asks
//! before it loads).

use eframe::egui::{self, Response, Sense, Ui, vec2};

use super::layout_menu::ROW;
use super::{DeckEvent, DeckView, Dn2Popup};
use crate::dn2::Look;
use crate::dn2::snapshot_job::Work;
use crate::i18n::tr;
use crate::snapshots::{SnapshotDrag, rules};
use crate::toolkit::popup::{self, Popup, Size};
use crate::toolkit::{self, Icon};

/// The save button: enabled while the box plays and what it runs is known.
/// Whether it was clicked.
pub(super) fn save_button(ui: &mut Ui, look: &Look) -> bool {
    let hint = if look.untried() {
        tr("Save the box's whole project as a snapshot (not tried on this box yet)")
    } else {
        tr("Save the box's whole project as a snapshot")
    };
    ui.add_enabled(
        look.can_save(),
        toolkit::Button::icon(Icon::Download).size(vec2(ROW, ROW)),
    )
    .on_hover_text(hint)
    .on_disabled_hover_text(hint)
    .clicked()
}

/// What the line under the buttons says, and in which ink.
fn line(work: &Work) -> Option<(String, toolkit::ink::Ink)> {
    use toolkit::ink::Ink;
    match work {
        Work::Idle => None,
        Work::Busy { text, fraction } => Some((
            fraction.map_or_else(|| text.clone(), |f| format!("{text} {:.0} %", f * 100.0)),
            Ink::Dim,
        )),
        Work::Note(text) => Some((text.clone(), Ink::Text)),
        Work::Trouble(text) => Some((text.clone(), Ink::Danger)),
    }
}

impl DeckView {
    /// How the deck's snapshot work goes, in a line; a note ends with a
    /// click on it.
    pub(super) fn snapshot_line(&mut self, ui: &mut Ui, width: f32) {
        let Some(look) = &self.dn2.look else {
            return;
        };
        let Some((text, ink)) = line(&look.snapshot) else {
            return;
        };
        let busy = look.snapshot.busy();
        let label = egui::Label::new(toolkit::ink::rich(text, ink))
            .wrap()
            .sense(Sense::click());
        let response = ui.allocate_ui(vec2(width, 0.0), |ui| ui.add(label)).inner;
        if !busy && response.on_hover_text(tr("Click to clear")).clicked() {
            self.events
                .push(DeckEvent::OverbridgeSnapshotDismiss(self.index));
        }
    }

    /// A snapshot dropped on the deck's panel: the app asks before it
    /// loads it.
    pub(super) fn snapshot_drop(&mut self, ui: &Ui, room: &Response) {
        if !egui::DragAndDrop::has_payload_of_type::<SnapshotDrag>(ui.ctx()) {
            return;
        }
        if room.contains_pointer() {
            crate::widgets::hover_outline(ui, room);
        }
        if let Some(drag) = crate::widgets::released::<SnapshotDrag>(room) {
            self.events.push(DeckEvent::OverbridgeSnapshotLoad {
                deck: self.index,
                path: drag.0.clone(),
            });
        }
    }

    /// The save button was clicked: the name popup opens with the default
    /// name.
    pub(super) fn open_snapshot_popup(&mut self) {
        let Some(device_type) = self.dn2.look.as_ref().and_then(|l| l.device_type.clone()) else {
            return;
        };
        let now = fades_library::clock::LocalTime::now();
        self.dn2_popup = Dn2Popup::SnapshotName(rules::default_name(&device_type, now));
    }

    /// The name popup, while open: Save sends the deck's ask.
    pub(super) fn snapshot_popup(&mut self, ctx: &egui::Context) {
        let Dn2Popup::SnapshotName(name) = &self.dn2_popup else {
            return;
        };
        let mut name = name.clone();
        let untried = self.dn2.look.as_ref().is_some_and(Look::untried);
        let shown = Popup::new(("snapshot name", self.index), "Save Snapshot")
            .size(Size::Small)
            .cancel("Cancel")
            .primary("Save")
            .enabled(!name.trim().is_empty())
            .show(ctx, |ui| {
                popup::lead(
                    ui,
                    "The box's whole project (patterns, kits, sounds) is copied into Fades. The box keeps it as it is.",
                );
                popup::field(ui, "Name", |ui| ui.text_edit_singleline(&mut name));
                if untried {
                    popup::hint(ui, "Not tried on this box yet.");
                }
            });
        match shown.answer {
            Some(popup::Answer::Primary) => self.events.push(DeckEvent::OverbridgeSnapshotSave {
                deck: self.index,
                name: name.trim().to_string(),
            }),
            Some(_) => {}
            None => {
                self.dn2_popup = Dn2Popup::SnapshotName(name);
                return;
            }
        }
        self.dn2_popup = Dn2Popup::Closed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_how_far_and_how_it_ended() {
        assert_eq!(line(&Work::Idle), None);
        let busy = Work::Busy {
            text: "Reading".into(),
            fraction: Some(0.5),
        };
        assert_eq!(line(&busy).unwrap().0, "Reading 50 %");
        assert!(matches!(
            line(&Work::Trouble("x".into())),
            Some((_, toolkit::ink::Ink::Danger))
        ));
    }
}
