//! OVERBRIDGE in the library's left pane: the boxes' snapshots, a folder
//! per device type. Shown while there are snapshots or a box is plugged
//! in. A snapshot is dragged onto an Overbridge deck, or loaded onto one
//! from its menu (the app asks first); it is deleted from its menu too.
//! A click on OVERBRIDGE or on a device type's name lists those snapshots
//! in the right pane (`snapshots_page`), with the same drag and menu.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};
use fades_engine::DECKS;

use super::dialogs::BrowserAsk;
use super::{Browser, BrowserAction, ListPage};
use crate::i18n::tr;
use crate::modal::Ask;
use crate::snapshots::rules::{self, DeckBox};
use crate::snapshots::{Entry, SnapshotDrag, Store};
use crate::toolkit::Icon;
use crate::widgets::StyledMenu;

const DECK_NAMES: [&str; DECKS] = ["A", "B", "C", "D"];

/// What the section shows.
#[derive(Debug, Default)]
pub(super) struct Section {
    store: Store,
    pub(super) entries: Vec<Entry>,
    /// The device types of the boxes plugged in.
    plugged: Vec<String>,
    /// Each deck's box's device type, while it is an Overbridge deck whose
    /// box Fades knows.
    decks: [Option<DeckBox>; DECKS],
    /// The snapshot being renamed, and the name typed so far.
    renaming: Option<(PathBuf, String)>,
    /// A device-type folder whose name was clicked: it opens or closes on
    /// the next frame (its arrow keeps the state between runs).
    toggle: Option<(String, bool)>,
    /// What the right pane lists while it shows the snapshots: one device
    /// type's, or all of them.
    pub(super) listed: Option<String>,
    pub(super) sort: crate::snapshots::listing::Sort,
    /// The row picked in the right pane.
    pub(super) picked: Option<PathBuf>,
}

/// The fold key of a device type's folder.
fn folder_key(device_type: &str) -> String {
    format!("overbridge/{device_type}")
}

/// The decks the snapshot `entry` may go onto.
fn decks_for(decks: &[Option<DeckBox>; DECKS], entry: &Entry) -> Vec<usize> {
    (0..DECKS)
        .filter(|&d| {
            decks[d]
                .as_ref()
                .is_some_and(|b| rules::fits(&entry.device_type, &entry.meta, b))
        })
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
    pub fn set_overbridge_boxes(&mut self, plugged: Vec<String>, decks: [Option<DeckBox>; DECKS]) {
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
        let (open, caption) = self.caption_row(ui, "overbridge", Icon::Sequencer, "OVERBRIDGE");
        if caption.clicked() {
            // Its name lists every snapshot; the section stays open (its
            // arrow alone closes it).
            self.open_snapshots(None);
            if !open {
                let fold = super::walk::Fold::Group(super::walk::Group::Caption("overbridge"));
                self.folds.insert(fold.clone(), true);
                self.toggled = Some(fold);
                ui.ctx().request_repaint();
                return;
            }
        }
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

    /// A device type's folder row: its fold arrow (a click opens or closes
    /// it), then its name (a click lists its snapshots in the right pane and
    /// opens it). Returns whether it is open.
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
            self.open_snapshots(Some(device_type.to_string()));
            if !open {
                self.overbridge.toggle = Some((device_type.to_string(), true));
                ui.ctx().request_repaint();
            }
        }
        open
    }

    fn snapshot_row(&mut self, ui: &mut Ui, entry: &Entry) {
        let row = crate::widgets::tree_item_icon(ui, false, Some(Icon::File), &entry.name)
            .interact(egui::Sense::drag())
            .on_hover_text(tooltip(entry));
        row.dnd_set_drag_payload(SnapshotDrag(entry.path.clone()));
        let entry = entry.clone();
        row.styled_menu(|ui| self.snapshot_menu(ui, &entry));
    }

    /// Shows the snapshots in the right pane: `device_type`'s, or all.
    pub(crate) fn open_snapshots(&mut self, device_type: Option<String>) {
        self.open_list_page(ListPage::Snapshots);
        self.overbridge.listed = device_type;
    }

    /// A snapshot's menu, the same in the left pane and the right: load it
    /// onto a deck of its device type, rename it, delete it.
    pub(super) fn snapshot_menu(&mut self, ui: &mut Ui, entry: &Entry) {
        let decks = decks_for(&self.overbridge.decks, entry);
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
                    path: entry.path.clone(),
                });
                ui.close();
            }
        }
        if rules::untried(entry.meta.usb_pid) {
            crate::toolkit::text::note(ui, tr("Not tried on this box yet"));
        }
        if crate::widgets::menu_item(ui, tr("Rename…")).clicked() {
            ui.close();
            self.overbridge.renaming = Some((entry.path.clone(), entry.name.clone()));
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
                BrowserAsk::DeleteSnapshot(entry.path.clone()),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_is_offered_to_the_decks_of_its_model_and_firmware() {
        let deck = |wishes| {
            Some(DeckBox {
                device_type: "Digitone II".into(),
                wishes,
            })
        };
        let decks = [deck(true), None, deck(false), deck(true)];
        let entry = |device_type: &str, firmware: &str| Entry {
            device_type: device_type.into(),
            name: "x".into(),
            path: "x.fsnap".into(),
            meta: crate::snapshots::fsnap::Meta {
                device_type: device_type.into(),
                firmware: firmware.into(),
                ..Default::default()
            },
        };
        assert_eq!(decks_for(&decks, &entry("Digitone II", "wishes")), [0, 3]);
        assert_eq!(decks_for(&decks, &entry("Digitone II", "stock")), [0, 2, 3]);
        assert_eq!(
            decks_for(&decks, &entry("Wishes", "")),
            [0, 3],
            "an earlier one"
        );
        assert_eq!(
            decks_for(&decks, &entry("Syntakt", "stock")),
            Vec::<usize>::new()
        );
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
