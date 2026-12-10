//! A music folder in the FOLDERS section: its right-click menu (scans,
//! the file manager, its collection, removing it, asking first) and the
//! picker that asks which collection a folder added there joins. The
//! rules live in `crate::collections` and `crate::music_folders`.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};

use crate::collections::CollectionAction;
use crate::i18n::tr;
use crate::modal::Ask;
use crate::music_folders::FolderState;
use crate::toolkit::popup::{self, Answer, Popup};

use super::dialogs::BrowserAsk;
use super::{Browser, Source};

/// Folders picked with FOLDERS' +, waiting for the collection they join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Adding {
    pub(crate) folders: Vec<PathBuf>,
    /// The collection chosen so far (the first active one at first).
    pub(crate) to: usize,
}

/// "Show in Finder" on macOS, the file manager's name elsewhere.
fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in Files"
    }
}

impl Browser {
    /// The right-click menu of music folder `root`.
    pub(super) fn music_folder_menu(&mut self, ui: &mut Ui, root: &Path) {
        self.folder_menu(ui, root);
        let present = self.folder_state(root) == FolderState::Present;
        let why = self.unreachable_text(root);
        crate::widgets::submenu(ui, tr("Scan"), |ui| {
            let new = ui
                .add_enabled(present, egui::Button::new(tr("Scan for New Files")))
                .on_hover_text(tr("Adds the folder's new tracks now"))
                .on_disabled_hover_text(&why);
            if new.clicked() {
                self.import_folders(vec![root.to_path_buf()]);
                ui.close();
            }
            for (label, quick) in [("Full Rescan", false), ("Quick Scan", true)] {
                if crate::widgets::menu_item(ui, tr(label)).clicked() {
                    self.subdirs.clear();
                    self.recompute();
                    let tracks = self.folder_tracks(root);
                    self.ask_rescan(tracks, quick);
                    ui.close();
                }
            }
            ui.separator();
            let all = self.present_folders();
            let every = ui
                .add_enabled(
                    !all.is_empty(),
                    egui::Button::new(tr("Scan All Folders for New Files")),
                )
                .on_hover_text(tr("Adds the new tracks of every folder that is there"));
            if every.clicked() {
                self.import_folders(all);
                ui.close();
            }
        });
        let reveal = ui
            .add_enabled(present, egui::Button::new(tr(reveal_label())))
            .on_disabled_hover_text(&why);
        if reveal.clicked() {
            Self::show_folder(root);
            ui.close();
        }
        self.move_folder_menu(ui, root);
        ui.separator();
        if crate::widgets::menu_item(ui, tr("Remove from List…")).clicked() {
            self.ask_remove_folder(root);
            ui.close();
        }
    }

    /// Why a music folder cannot be scanned or shown now (empty when it
    /// can).
    fn unreachable_text(&self, folder: &Path) -> String {
        match self.folder_state(folder) {
            FolderState::Present => String::new(),
            FolderState::DriveAway(name) => Self::away_text(&name),
            FolderState::Missing => tr("The folder is not there").to_owned(),
        }
    }

    /// The music folders that are there now.
    fn present_folders(&self) -> Vec<PathBuf> {
        self.folders
            .iter()
            .filter(|f| self.folder_state(f) == FolderState::Present)
            .cloned()
            .collect()
    }

    /// "Move to Collection": the collections that do not hold `root` yet.
    fn move_folder_menu(&mut self, ui: &mut Ui, root: &Path) {
        let collections = self.collections.list.clone();
        let holding = collections.holding(root);
        let others: Vec<(usize, &str)> = collections
            .list()
            .iter()
            .enumerate()
            .filter(|(i, _)| !holding.contains(i))
            .map(|(i, c)| (i, c.name.as_str()))
            .collect();
        if others.is_empty() {
            return;
        }
        crate::widgets::submenu(ui, tr("Move to Collection"), |ui| {
            for (index, name) in others {
                if ui.button(name).clicked() {
                    self.move_folder(root, index);
                    ui.close();
                }
            }
        });
    }

    /// Moves music folder `root` to collection `to`; its tracks follow.
    pub(crate) fn move_folder(&mut self, root: &Path, to: usize) {
        self.choose_collection(CollectionAction::MoveFolder(root.to_path_buf(), to));
    }

    /// Asks before taking `root` off the list: its tracks stay in the
    /// collection, or leave it too.
    pub(crate) fn ask_remove_folder(&mut self, root: &Path) {
        let tracks = self.tracks_under(root).len();
        let text = format!(
            "{} {}\n{} {}",
            tr("Remove from the folders to scan:"),
            root.display(),
            tr("Tracks in it:"),
            super::analysis::count(tracks)
        );
        let ask = Ask::new("Remove folder", text).cancel("Cancel").button(
            "Keep Its Tracks",
            BrowserAsk::RemoveFolder(root.to_path_buf(), false),
        );
        self.ask = Some(if tracks == 0 {
            ask
        } else {
            ask.danger(
                "Remove Its Tracks Too",
                BrowserAsk::RemoveFolder(root.to_path_buf(), true),
            )
        });
    }

    /// Folders picked with FOLDERS' +: with one collection they join it;
    /// with more, the picker asks which.
    pub(crate) fn add_music_folders(&mut self, dirs: Vec<PathBuf>) {
        let folders: Vec<PathBuf> = dirs.into_iter().filter(|d| d.is_dir()).collect();
        if folders.is_empty() {
            return;
        }
        if self.collections.list.list().len() == 1 {
            self.add_to_collection(0, &folders);
            return;
        }
        self.collections.adding = Some(Adding {
            folders,
            to: self.collections.list.target(),
        });
    }

    /// Adds `folders` to collection `index` (scanned when it is on, as
    /// at start) and shows the first when it is on.
    pub(crate) fn add_to_collection(&mut self, index: usize, folders: &[PathBuf]) {
        for folder in folders {
            self.choose_collection(CollectionAction::AddFolder(index, folder.clone()));
        }
        if self.collections.list.is_active(index)
            && let Some(first) = folders.first()
        {
            self.show(Source::Folder(first.clone()));
        }
    }

    /// The picker of the collection the folders added join.
    pub(super) fn add_folder_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut adding) = self.collections.adding.take() else {
            return;
        };
        let names: Vec<String> = self
            .collections
            .list
            .list()
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let answer = Popup::new("add-folder-collection", "Add Folder")
            .cancel("Cancel")
            .primary("Add")
            .show(ctx, |ui| {
                popup::lead(ui, "The collection the folder belongs to:");
                for (index, name) in names.iter().enumerate() {
                    crate::widgets::radio(ui, &mut adding.to, index, name.clone());
                }
            })
            .answer;
        match answer {
            Some(Answer::Primary) => self.add_to_collection(adding.to, &adding.folders),
            Some(_) => {}
            None => self.collections.adding = Some(adding),
        }
    }

    /// The folders waiting for their collection, while the picker is
    /// open (tests).
    #[cfg(test)]
    pub(crate) fn folders_adding(&self) -> Option<&Adding> {
        self.collections.adding.as_ref()
    }
}
