//! What an add-on plugs into the app.
//!
//! The app names no add-on and no add-on feature. An edition of the app that carries one
//! hands it to [`crate::run`], which registers it before the window opens; the app then asks
//! the registry here where it shows or uses such things: an entry per page in the library's
//! left pane, the page drawn in the right pane in place of the track list, rows at the
//! bottom of Preferences ▸ Tagging, a call every frame, at start and at quit. Without an add-on every list is empty and the app works on its own.
//!
//! An add-on gets the app through [`Host`] (the library, the selection, the tracks on the
//! decks) and keeps what it needs from [`Services`] (the encrypted keys, the network, the
//! data folder), handed over once at start.

mod host;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

pub use eframe::egui;
/// The table the library's track list is built with, for lists drawn the same way.
pub use egui_extras;
pub use fades_engine as engine;
pub use fades_library as library;
pub use fades_library::outside::guest::{GuestMarks, GuestRead, GuestReader};
pub use fades_library::retag::client::{Request, Response, Transport};

/// The app's own painted icons, for a page's entry.
pub use crate::toolkit::Icon;
/// An add-on's own icon for a page's entry, given as pixels.
pub use crate::toolkit::Picture;

/// The app's own controls and colours, for an add-on's pages and windows to look and
/// behave like the rest of the app (`docs/design.md`).
pub mod widgets {
    pub use crate::modal::{Ask, show as ask};
    pub use crate::select::{Select, select};
    /// The app's colours: it has one theme.
    pub use crate::theme::DARK as THEME;
    /// Windows closed by the app's own close button.
    pub use crate::theme::WindowExt;
    pub use crate::theme::accent_hover;
    pub use crate::widgets::{
        Sorted, check, column_head, heading, hud_label, icon_toggle, rail_slider, section_title,
        toggle, tree_item_lit, tree_pane,
    };

    /// Rows of Preferences that its search finds, for an add-on's settings.
    pub mod setting {
        pub use crate::prefs::search::{check, heading, title};
    }
}

/// An add-on. Every method but [`Addon::name`] has a default that does nothing.
pub trait Addon {
    /// Its name, as the user sees it.
    fn name(&self) -> String;

    /// Its pages, in the order their entries show in the library's left pane. Asked every
    /// frame: an add-on that hides itself returns none.
    fn pages(&self) -> Vec<Page> {
        Vec::new()
    }

    /// Draws the page `id` in the library's right pane.
    fn page_ui(&mut self, id: &str, ui: &mut egui::Ui, host: &mut dyn Host) {
        let _ = (id, ui, host);
    }

    /// Its rows at the bottom of Preferences ▸ Tagging: its own settings, and whether it
    /// shows at all.
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let _ = ui;
    }

    /// The app has started: what the add-on keeps of it.
    fn start(&mut self, services: Services, host: &mut dyn Host) {
        let _ = (services, host);
    }

    /// Called every frame, its pages shown or not: background work reports here.
    fn tick(&mut self, ctx: &egui::Context, host: &mut dyn Host) {
        let _ = (ctx, host);
    }

    /// The app is quitting.
    fn quit(&mut self) {}

    /// Its readers of guest drives, asked once at start: on every drive
    /// that opens as a guest they are asked first, before the app's own
    /// readers. They run on threads of their own.
    fn guest_readers(&self) -> Vec<Arc<dyn GuestReader>> {
        Vec::new()
    }
}

/// One page of an add-on: an entry in the library's left pane that shows it in the right
/// pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub id: String,
    pub title: String,
    /// The entry's tooltip.
    pub hint: String,
    /// Shown on the entry as busy (work under way, or waiting for the user).
    pub busy: bool,
    /// Drawn before the title; `None` for the title alone.
    pub icon: Option<Icon>,
    /// Drawn in place of `icon`: only its shape is kept, coloured like the app's icons.
    pub picture: Option<Picture>,
    /// Its job runs: the icon turns blue.
    pub running: bool,
}

/// What the app lends an add-on while it draws or works, one frame at a time.
pub trait Host {
    /// The library; `None` when it could not be opened.
    fn library(&mut self) -> Option<&mut library::Library>;
    /// The track under the browser's cursor.
    fn selected_track(&self) -> Option<i64>;
    /// The tracks on the decks: their files must not change underneath them.
    fn loaded_tracks(&self) -> Vec<i64>;
    /// The file of track `id` changed: read it again and refresh the views.
    fn track_changed(&mut self, id: i64);
    /// Tracks or playlists were added or changed: refresh the browser.
    fn library_changed(&mut self);
    /// A short message for the user.
    fn notify(&mut self, text: &str);
    /// Sends `command` to the browser's preview player (it plays on the cue output).
    fn preview(&mut self, command: engine::DeckCommand);
    /// The preview player now: what it holds, where it plays.
    fn preview_state(&mut self) -> engine::DeckState;
    /// The height of a row of the library's track list (a setting), for lists drawn the
    /// same way.
    fn row_height(&self) -> f32;
}

/// The app's encrypted keys (Preferences ▸ Tagging keeps the same ones).
pub trait Secrets: Send + Sync {
    /// The secret called `name`; empty when there is none.
    fn get(&self, name: &str) -> String;
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
    /// The streaming catalogue's developer app: (client id, secret), when both are set.
    fn spotify_key(&self) -> Option<(String, String)>;
}

/// What the app hands an add-on once, at start.
#[derive(Clone)]
pub struct Services {
    pub secrets: Arc<dyn Secrets>,
    /// The network for HTTP requests.
    pub transport: Arc<dyn Transport>,
    /// How the app names itself to web services.
    pub user_agent: String,
    /// The folder beside the settings, where the app keeps its own files.
    pub data_dir: PathBuf,
    /// The music folders set in Preferences.
    pub music_folders: Vec<PathBuf>,
}

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Services")
            .field("user_agent", &self.user_agent)
            .field("data_dir", &self.data_dir)
            .field("music_folders", &self.music_folders)
            .finish_non_exhaustive()
    }
}

/// The language the app speaks, as an ISO 639-1 code, for an add-on's own strings: always
/// English.
pub fn language() -> &'static str {
    "en"
}

struct Registered {
    addon: Box<dyn Addon>,
}

thread_local! {
    /// The add-ons, on the UI thread that draws them.
    static ADDONS: RefCell<Vec<Registered>> = const { RefCell::new(Vec::new()) };
}

/// Plugs `addons` in (once, before the window opens).
pub(crate) fn register(addons: Vec<Box<dyn Addon>>) {
    ADDONS.with_borrow_mut(|all| {
        all.extend(addons.into_iter().map(|addon| Registered { addon }));
    });
}

/// Takes every add-on out again (tests register their own).
#[cfg(test)]
pub(crate) fn unregister_all() {
    ADDONS.with_borrow_mut(Vec::clear);
}

fn each(mut f: impl FnMut(&mut Registered)) {
    ADDONS.with_borrow_mut(|all| all.iter_mut().for_each(&mut f));
}

pub(crate) fn start(services: &Services, host: &mut dyn Host) {
    each(|r| r.addon.start(services.clone(), host));
}

pub(crate) fn quit() {
    each(|r| r.addon.quit());
}

/// Every add-on's guest readers, in order.
pub(crate) fn guest_readers() -> Vec<Arc<dyn GuestReader>> {
    let mut all = Vec::new();
    each(|r| all.extend(r.addon.guest_readers()));
    all
}

/// The add-ons' rows at the bottom of Preferences ▸ Tagging.
pub(crate) fn settings_rows(ui: &mut egui::Ui) {
    each(|r| {
        ui.add_space(12.0);
        ui.push_id(r.addon.name(), |ui| r.addon.settings_ui(ui));
    });
}

/// Which add-on page the library shows: the add-on's name and the page's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageKey {
    pub addon: String,
    pub page: String,
}

/// Every add-on's pages, in order, each with its key.
pub(crate) fn pages() -> Vec<(PageKey, Page)> {
    let mut all = Vec::new();
    each(|r| {
        let addon = r.addon.name();
        all.extend(r.addon.pages().into_iter().map(|page| {
            let key = PageKey {
                addon: addon.clone(),
                page: page.id.clone(),
            };
            (key, page)
        }));
    });
    all
}

/// Draws the page `key` in `ui`; false when no add-on offers it any more.
pub(crate) fn page_ui(key: &PageKey, ui: &mut egui::Ui, host: &mut dyn Host) -> bool {
    let mut drawn = false;
    each(|r| {
        if r.addon.name() == key.addon && r.addon.pages().iter().any(|p| p.id == key.page) {
            ui.push_id((&key.addon, &key.page), |ui| {
                r.addon.page_ui(&key.page, ui, host);
            });
            drawn = true;
        }
    });
    drawn
}

/// Every frame: the add-ons' work.
pub(crate) fn frame(ctx: &egui::Context, host: &mut dyn Host) {
    each(|r| r.addon.tick(ctx, host));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Probe {
        started: std::rc::Rc<std::cell::Cell<u32>>,
    }

    impl Addon for Probe {
        fn name(&self) -> String {
            "probe".into()
        }

        fn start(&mut self, _services: Services, _host: &mut dyn Host) {
            self.started.set(self.started.get() + 1);
        }
    }

    #[test]
    fn a_registered_addon_is_started_with_the_app() {
        let probe = Probe::default();
        let started = probe.started.clone();
        register(vec![Box::new(probe)]);
        let (mut app, _renderer) = crate::App::offline();
        app.start_addons();
        assert_eq!(started.get(), 1);
        unregister_all();
    }
}
