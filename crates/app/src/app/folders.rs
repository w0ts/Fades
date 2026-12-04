//! The music folders and the drives they live on: the Preferences list's
//! requests, scan times, and a scan when a drive comes back.

use std::path::PathBuf;

use crate::App;
use crate::browser::Browser;
use crate::music_folders::{self, FolderAction, FolderState};

impl App {
    /// Takes what the drive watch found; a music folder whose drive came
    /// back (or that was found again) is scanned once, when folders are
    /// scanned at startup.
    pub(crate) fn update_drives(&mut self, ctx: &eframe::egui::Context) {
        self.browser
            .set_not_guest_drives(&self.settings.not_guest_drives);
        let back = self.browser.poll_drives(ctx);
        self.guests_left();
        if back.is_empty() || !self.settings.import_folders_at_startup {
            return;
        }
        let folders = self.browser.folders_back(&back);
        if !folders.is_empty() {
            self.browser.import_folders(folders);
        }
    }

    /// The list of music folders, the one source of truth, and the scan
    /// times of the folders still in it.
    pub(crate) fn set_music_folders(&mut self, folders: Vec<PathBuf>) {
        self.settings.folder_scans = music_folders::scans_of(&self.settings.folder_scans, &folders);
        self.settings.music_folders = folders;
    }

    /// Remembers when `folders` were scanned: now.
    pub(crate) fn folders_scanned(&mut self, folders: &[PathBuf]) {
        let now = music_folders::now();
        for folder in folders {
            if self.settings.music_folders.contains(folder) {
                self.settings.folder_scans.insert(folder.clone(), now);
            }
        }
    }

    /// Hands the Preferences list the folders as they are now.
    pub(crate) fn show_folder_rows(&mut self) {
        self.prefs.folders.rows = self.browser.folder_rows(&self.settings.folder_scans);
        self.prefs.folders.now = music_folders::now();
    }

    /// Does what the Preferences list asked.
    pub(crate) fn apply_folder_actions(&mut self) {
        for action in std::mem::take(&mut self.prefs.folders.actions) {
            self.apply_folder_action(action);
        }
    }

    fn apply_folder_action(&mut self, action: FolderAction) {
        match action {
            FolderAction::Add(folder) => {
                if let Some(folders) = self.browser.add_music_folder(folder.clone()) {
                    self.set_music_folders(folders);
                    self.browser.import_folders(vec![folder]);
                }
            }
            FolderAction::Rescan(folder) => match self.browser.folder_state(&folder) {
                FolderState::Present => self.browser.import_folders(vec![folder]),
                FolderState::DriveAway(name) => crate::toast::warning(Browser::away_text(&name)),
                FolderState::Missing => crate::toast::warning(format!(
                    "{} {}",
                    crate::i18n::tr("Folder not found:"),
                    folder.display()
                )),
            },
            FolderAction::RescanAll => {
                let present = self
                    .settings
                    .music_folders
                    .iter()
                    .filter(|f| self.browser.folder_state(f) == FolderState::Present)
                    .cloned()
                    .collect();
                self.browser.import_folders(present);
            }
            FolderAction::Show(folder) => Browser::show_folder(&folder),
            FolderAction::Remove { folder, tracks } => {
                let folders = self.browser.remove_folder(&folder, tracks);
                self.set_music_folders(folders);
            }
        }
    }
}
