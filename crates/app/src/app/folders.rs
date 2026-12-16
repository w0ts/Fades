//! The music folders and the drives they live on: the collections the
//! FOLDERS section edits, scan times, and a scan when a drive comes back.

use std::path::PathBuf;

use crate::App;
use crate::collections::{CollectionAction, Collections};
use crate::music_folders;

impl App {
    /// Takes what the drive watch found; a music folder whose drive came
    /// back (or that was found again) is scanned once, when folders are
    /// scanned at startup.
    pub(crate) fn update_drives(&mut self, ctx: &eframe::egui::Context) {
        self.browser
            .set_not_guest_drives(&self.settings.not_guest_drives);
        self.browser
            .set_guest_collections(&self.settings.guest_collections);
        let back = self.browser.poll_drives(ctx);
        self.say_music_folder();
        self.guests_left();
        if back.is_empty() || !self.settings.import_folders_at_startup {
            return;
        }
        let folders = self.browser.folders_back(&back);
        if !folders.is_empty() {
            self.browser.import_folders(folders);
        }
    }

    /// Says once that the music folder is not there: nothing is written
    /// until it is.
    fn say_music_folder(&mut self) {
        let away = self.browser.music_folder_away();
        if let Some(root) = away.filter(|_| !self.music_folder.away) {
            crate::toast::warning(crate::storage::folders::away_text(root));
        }
        self.music_folder.away = away.is_some();
    }

    /// The active collections' music folders as one list (the FOLDERS
    /// section edits it so): a folder gone leaves every
    /// active collection, a new one joins the first active collection.
    /// The settings are the one source of truth; the scan times of every
    /// collection's folders are kept.
    pub(crate) fn set_music_folders(&mut self, folders: &[PathBuf]) {
        let collections = self.settings.collections.with_active_folders(folders);
        self.set_collections(collections);
    }

    /// The collections as they are now, for the settings and the browser.
    pub(super) fn set_collections(&mut self, collections: Collections) {
        self.settings.folder_scans =
            music_folders::scans_of(&self.settings.folder_scans, &collections.all_folders());
        self.browser.set_collections(collections.clone());
        self.browser
            .set_folder_scans(self.settings.folder_scans.clone());
        self.settings.collections = collections;
    }

    /// Does what the Collection menu asked. Folders that come into use
    /// (a collection switched on, a folder added to one on) are scanned
    /// for new files, as at start.
    pub(crate) fn apply_collection_action(&mut self, action: CollectionAction) {
        let current = &self.settings.collections;
        let synced = self.browser.synced_collection_names();
        let next = match action {
            CollectionAction::Toggle(index) => current.toggled(index),
            CollectionAction::Create(name) => Self::named(current.created(&name)),
            CollectionAction::Rename(index, name) => {
                let next = Self::named(current.renamed(index, &name));
                // Pairings and people's choices follow the name.
                if next.is_some()
                    && let Some(old) = current.list().get(index)
                {
                    self.settings.fades_sync = self
                        .settings
                        .fades_sync
                        .with_collection_renamed(&old.name, &name);
                }
                next
            }
            CollectionAction::Delete(index) => {
                let next = current.deleted(index, &synced);
                // A collection deleted here is no longer shared: nothing of
                // it is deleted on the other devices.
                if next.is_some()
                    && let Some(gone) = current.list().get(index)
                {
                    let own = self.sync.borrow().own_text();
                    self.settings.fades_sync = self
                        .settings
                        .fades_sync
                        .with_collection_unticked(&gone.id, &own);
                }
                next
            }
            CollectionAction::AddFolder(index, folder) => current.with_folder(index, folder),
            CollectionAction::RemoveFolder(index, folder) => current.without_folder(index, &folder),
            CollectionAction::MoveFolder(folder, to) => current.moved_folder(&folder, to),
            CollectionAction::Receive(index, folder) => {
                // A folder picked from the list is made now, while its
                // drive is there (never later, in its absence).
                if let Some(f) = folder.as_ref().filter(|f| !f.exists())
                    && let Err(e) = std::fs::create_dir_all(f)
                {
                    crate::toast::warning(format!("{}: {e}", f.display()));
                    return;
                }
                current.with_receive(index, folder)
            }
        };
        let Some(next) = next else { return };
        let before = current.folders();
        let new: Vec<PathBuf> = next
            .folders()
            .into_iter()
            .filter(|f| !before.contains(f))
            .collect();
        self.release_unused(&current.all_folders(), &next.all_folders());
        self.set_collections(next);
        if !new.is_empty() && self.settings.import_folders_at_startup {
            self.browser.import_folders(new);
        }
    }

    /// A picked folder no collection holds any more gives its access back
    /// (on an iPad), unless another setting still uses it.
    pub(super) fn release_unused(&self, before: &[PathBuf], after: &[PathBuf]) {
        let s = &self.settings;
        let other_uses = [
            Some(&s.recordings_dir),
            Some(&s.samples_dir),
            Some(&s.sets_dir),
            Some(&s.stems_dir),
            s.foreign_stems_dir.as_ref(),
            s.storage_root.as_ref(),
        ];
        for gone in before.iter().filter(|f| !after.contains(f)) {
            let before = s.storage_before.iter().any(|(root, _)| root == gone);
            if !before && !other_uses.iter().flatten().any(|u| *u == gone) {
                crate::native_dialog::release_access(gone);
            }
        }
    }

    /// The collections after a rename or a new one; a refused name is
    /// said in a toast (the name dialog checks it first).
    fn named(result: Result<Collections, crate::collections::NameError>) -> Option<Collections> {
        result
            .map_err(|e| crate::toast::warning(crate::i18n::tr(e.text())))
            .ok()
    }

    /// Remembers when `folders` were scanned: now.
    pub(crate) fn folders_scanned(&mut self, folders: &[PathBuf]) {
        let now = music_folders::now();
        for folder in folders {
            if self.settings.collections.all_folders().contains(folder) {
                self.settings.folder_scans.insert(folder.clone(), now);
            }
        }
        self.browser
            .set_folder_scans(self.settings.folder_scans.clone());
    }
}
