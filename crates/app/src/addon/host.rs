//! The app's side of the add-on hook: what it lends an add-on, and where it calls it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;

use super::{CollectionInfo, Host, Icon, PageTracks, Secrets, Services};
use crate::App;
use crate::deck_view::DeckView;
use crate::retag::secrets::Secrets as Keys;

impl Secrets for Keys {
    fn get(&self, name: &str) -> String {
        Keys::get(self, name)
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        Keys::set(self, name, value)
    }
}

impl Host for App {
    fn library(&mut self) -> Option<&mut fades_library::Library> {
        self.browser.library()
    }

    fn selected_track(&self) -> Option<i64> {
        self.browser.selected()
    }

    fn track_of_file(&self, path: &str) -> Option<i64> {
        self.browser.track_of_file(path)
    }

    fn list_tracks(&mut self, tracks: PageTracks) -> Option<usize> {
        self.browser.list_page_tracks(tracks)
    }

    fn track_menu(
        &mut self,
        row: &egui::Response,
        id: Option<i64>,
        caption: &str,
        entries: &[(Icon, String)],
    ) -> Option<usize> {
        let decks = self.settings.deck_count;
        self.browser
            .page_track_menu(row, id, decks, (caption, entries))
    }

    fn loaded_tracks(&self) -> Vec<i64> {
        self.decks.iter().filter_map(DeckView::track_id).collect()
    }

    fn track_changed(&mut self, id: i64) {
        if let Some(library) = self.browser.library()
            && let Err(e) = library.update_from_file(id)
        {
            log::warn!("add-on: cannot read track {id} again: {e}");
        }
        self.browser.refresh_track(id);
    }

    fn audio_replaced(&mut self, ids: &[i64]) {
        for &id in ids {
            if let Some(library) = self.browser.library() {
                let read = library
                    .update_from_file(id)
                    .and_then(|()| library.set_stem_hash(id, None));
                if let Err(e) = read {
                    log::warn!("add-on: cannot read track {id} again: {e}");
                }
            }
            self.browser.refresh_track(id);
        }
        self.browser.reanalyse_replaced(ids);
    }

    fn library_changed(&mut self) {
        self.browser.refresh_soon();
        // Not while files are half moved: after that.
        if !self.moving.at_rest() {
            self.music_folder.import_waits = true;
        } else if !self.music_folder.import_waits {
            self.browser.import_music_folders();
        }
    }

    fn look_up_new(&mut self, files: &[PathBuf]) {
        self.browser.look_up_new(files);
    }

    fn notify(&mut self, text: &str) {
        crate::toast::info(text);
    }

    fn preview(&mut self, command: fades_engine::DeckCommand) {
        self.outbox.push(fades_engine::Command::Preview(command));
    }

    fn preview_state(&mut self) -> fades_engine::DeckState {
        self.engine_state().preview
    }

    fn row_height(&self) -> f32 {
        self.browser.row_height
    }

    fn search(&self) -> &str {
        self.browser.search_text()
    }

    fn check_for_updates(&mut self) {
        self.recheck_updates();
    }

    fn collections(&self) -> Vec<CollectionInfo> {
        self.browser.collection_infos()
    }

    fn collection_members(&self, ids: &[String]) -> HashSet<i64> {
        self.browser.members_of_ids(ids)
    }
}

impl App {
    fn addon_services(&self) -> Services {
        let settings = crate::prefs::settings_path();
        Services {
            secrets: Arc::new(Keys::beside_settings()),
            transport: Arc::new(crate::retag::http::Http::default()),
            user_agent: crate::retag::http::user_agent(),
            data_dir: settings
                .parent()
                .map_or_else(crate::dirs::data, Path::to_path_buf),
            music_folders: self.settings.collections.folders(),
            pace: super::BackgroundPace(self.browser.background_pace()),
        }
    }

    /// Starts the add-ons, once the app is built.
    pub(crate) fn start_addons(&mut self) {
        let services = self.addon_services();
        super::start(&services, self);
        self.browser.set_guest_readers(super::guest_readers());
    }

    /// The add-ons' work and windows, every frame.
    pub(crate) fn addon_frame(&mut self, ctx: &egui::Context) {
        super::frame(ctx, self);
    }

    /// The add-on page the library shows, in the place the browser kept for
    /// it (where the track list goes). A page no add-on offers any more
    /// gives the place back to the track list.
    pub(crate) fn addon_page(&mut self, ui: &mut egui::Ui) {
        let Some((key, rect)) = self.browser.addon_place() else {
            return;
        };
        let shown = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                super::page_ui(&key, ui, self)
            })
            .inner;
        if !shown {
            self.browser.close_addon_page();
        }
    }
}
