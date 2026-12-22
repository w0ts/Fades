//! OVERBRIDGE in the library's left pane: the boxes' snapshots, a folder
//! per device type. Shown while there are snapshots or a box is plugged
//! in. A snapshot is dragged onto an Overbridge deck, or loaded onto one
//! from its menu (the app asks first); it is deleted from its menu too.
//! A click on OVERBRIDGE or on a device type lists those snapshots in the
//! right pane (`snapshots_page`), with the drag and the menu; only the
//! arrow opens or closes the section.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};
use fades_engine::DECKS;

use super::dialogs::BrowserAsk;
use super::{Browser, BrowserAction, ListPage};
use crate::i18n::tr;
use crate::modal::Ask;
use crate::snapshots::rules::{self, DeckBox};
use crate::snapshots::{Entry, Store};
use crate::toolkit::Icon;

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
    /// What the right pane lists while it shows the snapshots: one device
    /// type's, or all of them.
    pub(super) listed: Option<String>,
    pub(super) sort: crate::snapshots::listing::Sort,
    /// The row picked in the right pane.
    pub(super) picked: Option<PathBuf>,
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

    /// Whether OVERBRIDGE's device types show under it.
    #[cfg(test)]
    pub(crate) fn overbridge_open(&self) -> bool {
        self.is_open(&super::walk::Fold::Group(super::walk::Group::Caption(
            "overbridge",
        )))
    }

    /// Opens or closes OVERBRIDGE as its arrow does, on the next frame.
    #[cfg(test)]
    pub(crate) fn fold_overbridge(&mut self, open: bool) {
        let fold = super::walk::Fold::Group(super::walk::Group::Caption("overbridge"));
        self.folds.insert(fold.clone(), open);
        self.toggled = Some(fold);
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

    /// OVERBRIDGE as one row like Collections: its arrow opens or closes the
    /// device types under it, its name lists every snapshot in the right
    /// pane. Each device type is one row that lists its snapshots there;
    /// the snapshots themselves are rows of the right pane only.
    pub(super) fn overbridge_section(&mut self, ui: &mut Ui) {
        self.rename_popup(ui.ctx());
        if !self.overbridge_shown() {
            return;
        }
        let group = super::walk::Group::Caption("overbridge");
        let fold = super::walk::Fold::Group(group);
        let forced = self.forced_open(&fold);
        let selected = self.lists_snapshots(None);
        let ((open, arrow), _) = crate::widgets::plus_row(ui, None, |ui| {
            let (open, arrow) = crate::widgets::fold_arrow(ui, "overbridge", forced);
            let name =
                crate::widgets::tree_head_item_with(ui, selected, Icon::Elektron, "OVERBRIDGE")
                    .on_hover_text(tr("Click to list every snapshot"));
            crate::widgets::arrow_over_selected_bar(ui, &name, open, selected);
            if name.clicked() {
                self.open_snapshots(None);
            }
            (open, arrow)
        });
        if self.tree_cursor_on(group) {
            super::tree::mark_cursor(ui, arrow.rect);
        }
        self.folds.insert(fold, open);
        if !open {
            return;
        }
        let device_types: Vec<String> = rules::folders(&self.overbridge.entries)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        super::tree::one_step_in(ui, |ui| {
            for device_type in device_types {
                let selected = self.lists_snapshots(Some(&device_type));
                let row =
                    crate::widgets::tree_item_icon(ui, selected, Some(Icon::Folder), &device_type)
                        .on_hover_text(tr("Click to list its snapshots"));
                if row.clicked() {
                    self.open_snapshots(Some(device_type));
                }
            }
        });
    }

    /// Whether the right pane lists the snapshots of `device_type` (all
    /// of them for `None`).
    fn lists_snapshots(&self, device_type: Option<&str>) -> bool {
        self.list_page == Some(ListPage::Snapshots)
            && self.overbridge.listed.as_deref() == device_type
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
