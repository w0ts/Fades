//! OVERBRIDGE in the library's left pane: the boxes' snapshots, a folder
//! per device type. Shown while there are snapshots or a box is plugged
//! in. A snapshot is dragged onto an Overbridge deck, or loaded onto one
//! from its menu (the app asks first); it is deleted from its menu too.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};
use fades_engine::DECKS;

use super::dialogs::BrowserAsk;
use super::{Browser, BrowserAction};
use crate::i18n::tr;
use crate::modal::Ask;
use crate::snapshots::{Entry, SnapshotDrag, Store, rules};
use crate::toolkit::Icon;
use crate::widgets::StyledMenu;

const DECK_NAMES: [&str; DECKS] = ["A", "B", "C", "D"];

/// What the section shows.
#[derive(Debug, Default)]
pub(super) struct Section {
    store: Store,
    entries: Vec<Entry>,
    /// The device types of the boxes plugged in.
    plugged: Vec<String>,
    /// Each deck's box's device type, while it is an Overbridge deck whose
    /// box Fades knows.
    decks: [Option<String>; DECKS],
    /// The snapshot being renamed, and the name typed so far.
    renaming: Option<(PathBuf, String)>,
    /// A device-type folder whose name was clicked: it opens or closes on
    /// the next frame (its arrow keeps the state between runs).
    toggle: Option<(String, bool)>,
}

/// The fold key of a device type's folder.
fn folder_key(device_type: &str) -> String {
    format!("overbridge/{device_type}")
}

/// The decks a snapshot of `device_type` may go onto.
fn decks_for(decks: &[Option<String>; DECKS], device_type: &str) -> Vec<usize> {
    (0..DECKS)
        .filter(|&d| decks[d].as_deref() == Some(device_type))
        .collect()
}

/// A snapshot's tooltip: when, what project, what firmware.
fn tooltip(e: &Entry) -> String {
    let m = &e.meta;
    let mut lines = vec![format!(
        "{} {}",
        tr("Saved"),
        fades_library::clock::LocalTime::from_unix(m.saved_at).date_text()
    )];
    if !m.project_name.is_empty() {
        lines.push(format!("{} {}", tr("Project:"), m.project_name));
    }
    let firmware = [m.os_version.as_str(), m.wishes_version.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" / ");
    if !firmware.is_empty() {
        lines.push(format!("{} {firmware}", tr("Firmware:")));
    }
    lines.push(tr("Drag it onto an Overbridge deck of the same box to load it").to_string());
    lines.join("\n")
}

impl Browser {
    /// Where the snapshots are kept (the app's data; none in tests).
    pub fn set_snapshot_store(&mut self, store: Store) {
        self.overbridge.store = store;
        self.refresh_snapshots();
    }

    pub fn snapshot_store(&self) -> &Store {
        &self.overbridge.store
    }

    /// Reads the list of snapshots again (after one was saved).
    pub fn refresh_snapshots(&mut self) {
        self.overbridge.entries = self.overbridge.store.list();
    }

    #[cfg(test)]
    pub fn snapshot_entries(&self) -> &[Entry] {
        &self.overbridge.entries
    }

    /// The boxes plugged in, and each deck's box's device type.
    pub fn set_overbridge_boxes(&mut self, plugged: Vec<String>, decks: [Option<String>; DECKS]) {
        self.overbridge.plugged = plugged;
        self.overbridge.decks = decks;
    }

    /// Whether the pane shows the section.
    pub(crate) fn overbridge_shown(&self) -> bool {
        rules::section_shown(
            &self.overbridge.entries,
            !self.overbridge.plugged.is_empty(),
        )
    }

    pub(super) fn delete_snapshot(&mut self, path: &Path) {
        if let Err(e) = self.overbridge.store.delete(path) {
            crate::toast::error(format!("{}: {e}", tr("The snapshot cannot be deleted")));
        }
        self.refresh_snapshots();
    }

    /// Gives a snapshot the name typed (its file's).
    pub(super) fn rename_snapshot(&mut self, path: &Path, name: &str) {
        if let Err(e) = self.overbridge.store.rename(path, name) {
            crate::toast::error(format!("{}: {e}", tr("The snapshot cannot be renamed")));
        }
        self.refresh_snapshots();
    }

    /// The rename popup, while open.
    fn rename_popup(&mut self, ctx: &egui::Context) {
        use crate::toolkit::popup::{self, Answer, Popup, Size};
        let Some((path, mut name)) = self.overbridge.renaming.take() else {
            return;
        };
        let shown = Popup::new("rename snapshot", "Rename Snapshot")
            .size(Size::Small)
            .cancel("Cancel")
            .primary("Rename")
            .enabled(!name.trim().is_empty())
            .show(ctx, |ui| {
                popup::field(ui, "Name", |ui| ui.text_edit_singleline(&mut name));
            });
        match shown.answer {
            Some(Answer::Primary) => self.rename_snapshot(&path, name.trim()),
            Some(_) => {}
            None => self.overbridge.renaming = Some((path, name)),
        }
    }

    pub(super) fn overbridge_section(&mut self, ui: &mut Ui) {
        self.rename_popup(ui.ctx());
        if !self.overbridge_shown() {
            return;
        }
        let (open, _) = self.caption_row(ui, "overbridge", Icon::Sequencer, "OVERBRIDGE");
        if !open {
            return;
        }
        let folders: Vec<(String, Vec<Entry>)> =
            rules::folders(&self.overbridge.entries, &self.overbridge.plugged)
                .into_iter()
                .map(|(t, e)| (t, e.into_iter().cloned().collect()))
                .collect();
        super::tree::one_step_in(ui, |ui| {
            for (device_type, entries) in folders {
                if !self.device_folder(ui, &device_type) {
                    continue;
                }
                super::tree::one_step_in(ui, |ui| {
                    for entry in &entries {
                        self.snapshot_row(ui, entry);
                    }
                });
            }
        });
    }

    /// A device type's folder row: its fold arrow, then its name (a click
    /// on either opens or closes it). Returns whether it is open.
    fn device_folder(&mut self, ui: &mut Ui, device_type: &str) -> bool {
        let forced = self
            .overbridge
            .toggle
            .take_if(|(t, _)| t == device_type)
            .map(|(_, open)| open);
        let ((open, header), _) = crate::widgets::plus_row(ui, None, |ui| {
            let (open, _) = crate::widgets::fold_arrow(ui, &folder_key(device_type), forced);
            let header = crate::widgets::tree_head_item_mark(
                ui,
                Some(crate::widgets::Mark::Icon(Icon::Folder)),
                crate::widgets::Work::default(),
                device_type,
            );
            (open, header)
        });
        if header.clicked() {
            self.overbridge.toggle = Some((device_type.to_string(), !open));
            ui.ctx().request_repaint();
        }
        open
    }

    fn snapshot_row(&mut self, ui: &mut Ui, entry: &Entry) {
        let row = crate::widgets::tree_item_icon(ui, false, Some(Icon::File), &entry.name)
            .interact(egui::Sense::drag())
            .on_hover_text(tooltip(entry));
        row.dnd_set_drag_payload(SnapshotDrag(entry.path.clone()));
        let decks = decks_for(&self.overbridge.decks, &entry.device_type);
        let untried = rules::untried(entry.meta.usb_pid);
        let path: PathBuf = entry.path.clone();
        row.styled_menu(|ui| {
            for d in 0..DECKS {
                let label = format!("{} {}", tr("Load onto Deck"), DECK_NAMES[d]);
                let item = ui
                    .add_enabled_ui(decks.contains(&d), |ui| {
                        crate::widgets::menu_item(ui, &label)
                    })
                    .inner;
                if item.clicked() {
                    self.tree_actions.push(BrowserAction::LoadSnapshot {
                        deck: d,
                        path: path.clone(),
                    });
                    ui.close();
                }
            }
            if untried {
                crate::toolkit::text::note(ui, tr("Not tried on this box yet"));
            }
            if crate::widgets::menu_item(ui, tr("Rename…")).clicked() {
                ui.close();
                self.overbridge.renaming = Some((path.clone(), entry.name.clone()));
            }
            if crate::widgets::menu_item(ui, tr("Delete…")).clicked() {
                ui.close();
                self.ask = Some(Ask::destructive(
                    "Delete Snapshot",
                    format!(
                        "{} \"{}\"? {}",
                        tr("Delete the snapshot"),
                        entry.name,
                        tr("Its file is deleted; the box is not touched.")
                    ),
                    "Delete",
                    BrowserAsk::DeleteSnapshot(path.clone()),
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_is_offered_to_the_decks_of_its_device_type() {
        let decks = [
            Some("Wishes".to_string()),
            None,
            Some("Digitone II".to_string()),
            Some("Wishes".to_string()),
        ];
        assert_eq!(decks_for(&decks, "Wishes"), [0, 3]);
        assert_eq!(decks_for(&decks, "Digitone II"), [2]);
        assert_eq!(decks_for(&decks, "Syntakt"), Vec::<usize>::new());
    }

    #[test]
    fn the_section_shows_with_snapshots_or_a_plugged_box() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Browser::in_memory();
        assert!(!b.overbridge_shown());
        b.set_overbridge_boxes(vec!["Syntakt".into()], Default::default());
        assert!(b.overbridge_shown(), "a box plugged in");
        b.set_overbridge_boxes(Vec::new(), Default::default());
        let store = Store::at(dir.path());
        let meta = crate::snapshots::fsnap::Meta {
            name: "Live".into(),
            device_type: "Wishes".into(),
            ..Default::default()
        };
        let path = store.save(&meta, b"bytes").unwrap();
        b.set_snapshot_store(store);
        assert!(b.overbridge_shown(), "a snapshot");
        assert_eq!(b.snapshot_entries().len(), 1);
        b.rename_snapshot(&path, "Live 2");
        assert_eq!(b.snapshot_entries()[0].name, "Live 2");
        let path = b.snapshot_entries()[0].path.clone();
        b.answer(BrowserAsk::DeleteSnapshot(path));
        assert!(!b.overbridge_shown(), "deleted, nothing plugged");
    }
}
