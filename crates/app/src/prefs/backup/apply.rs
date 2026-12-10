//! The app's side of a restore: starting the dry run, and applying it with
//! copies of everything it replaces kept first.

use eframe::egui;
use fades_library::backup::Archive;
use fades_library::clock::LocalTime;
use fades_wifisync::items::CAT_KITS;

use super::restore::{self, KITS_FOLDER, MAPPINGS_ENTRY, PrepareJob, Prepared, SETTINGS_ENTRY};
use super::{Dialog, Done, now_unix};
use crate::App;
use crate::kits::sync as kit_sync;
use crate::wifi_sync::things::backup::{self, Before};

/// The kit's file that holds its text.
const KIT_TEXT: &str = "kit.json";

impl App {
    /// The dry run: checks the backup, builds the new library file beside the
    /// live one, and shows what would change.
    pub(super) fn prepare_restore(&mut self, ctx: &egui::Context, zip: std::path::PathBuf) {
        self.drop_prepared();
        let Some(live) = self
            .browser
            .library()
            .and_then(|l| l.live_for_restore().ok())
        else {
            self.prefs.backup.dialog = Some(Dialog::Failed("The library is not open.".to_owned()));
            return;
        };
        let job = PrepareJob {
            zip: zip.clone(),
            live,
            target: self.prefs.backup.config.work_dir.join("restoring.sqlite"),
            kits_here: kit_sync::ids_in(self.fx.kits.folder_path()),
        };
        self.prefs.backup.dialog = Some(Dialog::Preparing(zip));
        self.prefs.backup.spawn(ctx, move || {
            Done::Prepared(restore::prepare(&job).map(Box::new))
        });
    }

    /// Forgets a prepared restore and removes its waiting file.
    pub(super) fn drop_prepared(&mut self) {
        let st = &mut self.prefs.backup;
        if let Some(Dialog::Ready { prepared, .. }) = &st.dialog {
            fades_library::backup::remove_library_files(&prepared.target);
        }
        st.dialog = None;
    }

    pub(super) fn apply_prepared(&mut self, _ctx: &egui::Context, with_device: bool) {
        let Some(Dialog::Ready { prepared, .. }) = self.prefs.backup.dialog.take() else {
            return;
        };
        let result = self.apply_restore(&prepared, with_device);
        fades_library::backup::remove_library_files(&prepared.target);
        self.prefs.backup.dialog = Some(match result {
            Ok(text) => Dialog::Done(text),
            Err(e) => Dialog::Failed(e),
        });
        self.prefs
            .backup
            .request
            .get_or_insert(super::Request::Refresh);
    }

    fn apply_restore(&mut self, p: &Prepared, with_device: bool) -> Result<String, String> {
        if self.playing.contains(&true) {
            return Err("A deck is playing: stop it first. Nothing was changed.".to_owned());
        }
        let tasks = self.browser.running_tasks();
        if !tasks.is_empty() {
            return Err(format!(
                "These are still running: {}. Let them finish first. Nothing was changed.",
                tasks.join(", ")
            ));
        }
        let archive = Archive::open_quick(&p.zip).map_err(|e| e.to_string())?;
        let cfg = self.prefs.backup.config.clone();
        // 1. The current library, kept in the Backup folder.
        let lib = self.browser.library().ok_or("The library is not open.")?;
        lib.backup_to(&cfg.library_backup_dir, LocalTime::now())
            .map_err(|e| {
                format!(
                    "Could not keep a copy of the current library, so nothing was replaced: {e}"
                )
            })?;
        // 2. What the settings part replaces, kept the way Take now keeps it.
        let before = self.before_restoring(&archive, p);
        backup::write(
            &cfg.sync_backup_dir,
            &format!("Backup of {}", p.device_name),
            now_unix(),
            &before,
        )
        .map_err(|e| {
            format!("Could not keep a copy of the current settings, so nothing was replaced: {e}")
        })?;
        // 3. The library, swapped in one step.
        let lib = self.browser.library().ok_or("The library is not open.")?;
        lib.adopt_file(&p.target)
            .map_err(|e| format!("{e}. The current library is as it was."))?;
        self.browser.refresh();
        // 4. The settings.
        let notes = self.put_in_settings(&archive, with_device);
        let mut text = format!(
            "Restored the library ({} tracks, {} playlists). Restart Fades so every part reads it.",
            p.plan.backup.tracks, p.plan.backup.playlists
        );
        for note in notes {
            text.push('\n');
            text.push_str(&note);
        }
        Ok(text)
    }

    fn before_restoring(&self, archive: &Archive, p: &Prepared) -> Vec<Before> {
        let data = &self.prefs.backup.config.data_dir;
        let mut before = Vec::new();
        let file = |name: &str| Before {
            cat: "files".to_owned(),
            name: name.to_owned(),
            bytes: std::fs::read(data.join(name)).ok(),
        };
        if archive.entry(SETTINGS_ENTRY).is_some() {
            before.push(file("settings.json"));
        }
        if archive.entry(MAPPINGS_ENTRY).is_some() {
            before.push(file("mappings.json"));
        }
        for id in p.kits_new.iter().chain(&p.kits_replaced) {
            before.push(Before {
                cat: CAT_KITS.to_owned(),
                name: id.clone(),
                bytes: kit_sync::bundle_in(self.fx.kits.folder_path(), id).ok(),
            });
        }
        before
    }

    fn put_in_settings(&mut self, archive: &Archive, with_device: bool) -> Vec<String> {
        let mut notes = Vec::new();
        match archive.read(SETTINGS_ENTRY) {
            Ok(bytes) => {
                match restore::merge_settings(&self.settings, &bytes, with_device) {
                    Ok((next, refused)) => {
                        self.settings = next;
                        notes.extend(refused.into_iter().map(|f| {
                            format!("Setting not taken (this version cannot read it): {f}")
                        }));
                    }
                    Err(e) => notes.push(format!("The settings were not restored: {e}")),
                }
            }
            Err(fades_library::backup::BackupError::Incomplete(_)) => {}
            Err(e) => notes.push(format!("The settings were not restored: {e}")),
        }
        self.put_in_mappings(archive, &mut notes);
        self.put_in_kits(archive, &mut notes);
        notes
    }

    fn put_in_mappings(&mut self, archive: &Archive, notes: &mut Vec<String>) {
        let Ok(bytes) = archive.read(MAPPINGS_ENTRY) else {
            return;
        };
        let parsed = std::str::from_utf8(&bytes)
            .map_err(|e| e.to_string())
            .and_then(|t| fades_control::MappingSet::from_json(t).map_err(|e| e.to_string()));
        match (parsed, &mut self.controls) {
            (Ok((set, _)), Some(controls)) => controls.replace_set(set),
            (Ok(_), None) => {
                notes.push("Mappings are not available now, so they were not restored.".to_owned());
            }
            (Err(e), _) => notes.push(format!("The mappings were not restored: {e}")),
        }
    }

    fn put_in_kits(&mut self, archive: &Archive, notes: &mut Vec<String>) {
        for id in restore::kit_ids(archive) {
            let prefix = format!("{KITS_FOLDER}/{id}/");
            let mut text = None;
            let mut files = Vec::new();
            for name in archive.under(KITS_FOLDER) {
                let Some(file) = name.strip_prefix(&prefix) else {
                    continue;
                };
                match archive.read(name) {
                    Ok(bytes) if file == KIT_TEXT => text = String::from_utf8(bytes).ok(),
                    Ok(bytes) => files.push((file.to_owned(), bytes)),
                    Err(e) => notes.push(format!("Kit {id}: {e}")),
                }
            }
            let Some(text) = text else {
                notes.push(format!("Kit {id} has no kit file, so it was not restored."));
                continue;
            };
            let bundle = crate::kits::bundle::pack(&text, &files);
            if let Err(e) = self.fx.kits.sync_replace(&id, &bundle) {
                notes.push(format!("Kit {id} was not restored: {e}"));
            }
        }
    }
}
