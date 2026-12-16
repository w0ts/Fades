use std::path::{Path, PathBuf};

use eframe::egui;
use fades_formats::nml::SampleSet;
use fades_library::clock::LocalTime;

use crate::App;
use crate::i18n::tr;
use crate::set_folder;
use crate::toolkit::popup::{self, Answer, Popup, Size};

pub(crate) struct SetImport {
    folder: PathBuf,
    set: SampleSet,
    title: String,
}

impl App {
    pub(crate) fn export_set(&mut self, id: i64) {
        if self.browser.library_set(id).is_none() {
            return;
        }
        self.dialog.open(
            || crate::native_dialog::FileDialog::new().pick_folder(),
            move |app: &mut Self, parent| app.export_set_to(id, &parent),
        );
    }

    fn export_set_to(&mut self, id: i64, parent: &Path) {
        let Some(row) = self.browser.library_set(id) else {
            return;
        };
        let files: Vec<Option<PathBuf>> = row
            .tracks
            .iter()
            .map(|t| {
                let path = self.browser.library_track((*t)?)?.path;
                Some(PathBuf::from(fades_library::drives::file_part(&path)))
            })
            .collect();
        match set_folder::export(&row.set, &files, parent, LocalTime::now()) {
            Ok(folder) => crate::toast::info(format!("Exported to {}", folder.display())),
            Err(e) => crate::toast::error(format!("Could not export the Sample Set: {e}")),
        }
    }

    pub(crate) fn import_set(&mut self) {
        self.dialog.open(
            || crate::native_dialog::FileDialog::new().pick_folder(),
            |app: &mut Self, folder| app.import_set_from(folder),
        );
    }

    fn import_set_from(&mut self, folder: PathBuf) {
        let set = match set_folder::read(&folder) {
            Ok((set, _)) => set,
            Err(e) => {
                crate::toast::error(format!("Not a Sample Set folder: {e}"));
                return;
            }
        };
        if self.browser.library_set_by_title(&set.title).is_some() {
            let title = set.title.clone();
            self.set_import = Some(SetImport { folder, set, title });
        } else {
            let title = set.title.clone();
            self.finish_import(&folder, set, &title);
        }
    }

    fn finish_import(&mut self, folder: &Path, mut set: SampleSet, title: &str) {
        if let Err(away) = crate::storage::folders::ready(&self.settings) {
            crate::toast::error(away);
            return;
        }
        let sets = crate::storage::folders::sample_sets(&self.settings);
        let kept = match set_folder::copy_in(folder, &sets, title, LocalTime::now()) {
            Ok(kept) => kept,
            Err(e) => {
                crate::toast::error(format!("Could not import the Sample Set: {e}"));
                return;
            }
        };
        let files = match set_folder::read(&kept) {
            Ok((_, files)) => files,
            Err(e) => {
                crate::toast::error(e);
                return;
            }
        };
        let present: Vec<PathBuf> = files.iter().flatten().cloned().collect();
        let mut ids = self.browser.add_files_keyed(&present).into_iter();
        let tracks: Vec<Option<i64>> = files
            .iter()
            .map(|f| f.as_ref().and_then(|_| ids.next().flatten()))
            .collect();
        title.clone_into(&mut set.title);
        set.location = None;
        set.import_date = Some(LocalTime::now().date_text());
        if self.browser.save_library_set(None, &set, &tracks).is_some() {
            crate::toast::info(format!("Imported Sample Set {title}"));
            self.refresh_set_menus();
        }
    }

    fn refresh_set_menus(&mut self) {
        let sets: Vec<(i64, String)> = self
            .browser
            .library_sets()
            .into_iter()
            .map(|s| (s.id, s.set.title))
            .collect();
        for deck in &mut self.decks {
            if let Some(view) = &mut deck.sample_deck {
                view.library_sets.clone_from(&sets);
            }
        }
    }

    pub(crate) fn set_import_dialog(&mut self, ctx: &egui::Context) {
        let Some(import) = &mut self.set_import else {
            return;
        };
        let title = import.title.trim().to_owned();
        let taken = !title.is_empty() && self.browser.library_set_by_title(&title).is_some();
        let error = if taken {
            tr("Your collection already has a sample set with this name.")
        } else {
            ""
        };
        let popup = Popup::new("sample-set-import", "Sample Set Name")
            .size(Size::Medium)
            .cancel("Cancel")
            .primary("Import")
            .enabled(!title.is_empty() && !taken)
            .error(error);
        let Some(import) = &mut self.set_import else {
            return;
        };
        let answer = popup
            .show(ctx, |ui| {
                popup::lead(
                    ui,
                    "The folder you are trying to import contains a Sample Set that already \
                     exists in your Collection.",
                );
                popup::hint(
                    ui,
                    "Please provide a new name for the imported Sample Set to continue \
                     importing or click Cancel to abort the import.",
                );
                popup::field(ui, "Name", |ui| ui.text_edit_singleline(&mut import.title));
            })
            .answer;
        match answer {
            Some(Answer::Primary) => {
                if let Some(import) = self.set_import.take() {
                    self.finish_import(&import.folder, import.set, &title);
                }
            }
            Some(Answer::Cancel) => self.set_import = None,
            Some(Answer::Extra(_)) | None => {}
        }
    }
}
