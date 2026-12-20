//! What an add-on plugs into the app.
//!
//! The app names no add-on and no add-on feature. An edition of the app that carries one
//! hands it to [`crate::run`], which registers it before the window opens; the app then asks
//! the registry here where it shows or uses such things: an entry per page in the library's
//! left pane, the page drawn in the right pane in place of the track list, a Preferences
//! page of its own and rows under its page's Updates, a second source for the Tagging page's lookups
//! ([`TrackCatalogue`]), a call every frame, at start and at quit. Without an add-on every
//! list is empty and the app works on its own.
//!
//! An add-on gets the app through [`Host`] (the library, the selection, the tracks on the
//! decks) and keeps what it needs from [`Services`] (the encrypted keys, the network, the
//! data folder), handed over once at start.

pub mod files;
mod host;
pub mod mark;

use crate::toolkit::Space;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

pub use eframe::egui;
/// The table the library's track list is built with, for lists drawn the same way.
pub use egui_extras;
pub use fades_engine as engine;
pub use fades_library as library;
pub use fades_library::outside::guest::{GuestMarks, GuestRead, GuestReader};
/// A second source for the lookups, asked about what the release database could not settle.
pub use fades_library::retag::catalogue::{
    CatalogueError, CatalogueSession, RunContext, TrackCatalogue, TrackDetails,
};
pub use fades_library::retag::client::{Request, Response, Transport};

/// Where an edition's updates come from, and how GitHub answers a token.
pub use crate::support::update::{Access, Answered, UpdateSource, Updates};

/// One of the app's collections: its id, name, and whether it is ticked in the library.
pub use crate::collections::CollectionInfo;

/// How GitHub answers `source` now (one request for its releases): a
/// token's test. Blocks: call it off the UI thread.
pub fn update_access(source: &UpdateSource) -> Access {
    crate::support::update::access(source)
}

/// The app's own painted icons, for a page's entry.
pub use crate::toolkit::Icon;
/// An add-on's own icon for a page's entry, given as pixels.
pub use crate::toolkit::Picture;

/// The app's own controls and colours, for an add-on's pages and windows to look and
/// behave like the rest of the app (`docs/design.md`).
pub mod widgets {
    pub use crate::modal::{
        Ask, Key as PopupKey, cancelled as popup_cancelled, confirmed as popup_confirmed,
        key as popup_key, show as ask,
    };
    pub use crate::select::{Select, select};
    /// The one text style: ink colours that read on every ground
    /// (`docs/design.md`, Text).
    pub use crate::toolkit::ink::{self, Ink};
    /// The one popup: frame, close box, footer, Enter and Esc
    /// (`docs/design.md`, Popups).
    pub use crate::toolkit::popup::{
        Answer as PopupAnswer, Popup, Shown as PopupShown, Size as PopupSize, error as popup_error,
        field as popup_field, hint as popup_hint, lead as popup_lead,
    };
    /// Tabs across a page or a popup (`docs/design.md`, Tabs).
    pub use crate::toolkit::tabs::{Count as TabCount, Tab, tabs};
    /// The toolkit's button, with its roles (primary, danger) for footers.
    pub use crate::toolkit::{Button, Lit, Role};
    /// The pieces of a page: header, toolbar, progress line, empty state,
    /// footer line (`docs/design.md`, Pages).
    pub mod page {
        pub use crate::toolkit::page::{
            PROGRESS, content, empty, footer, header, part, progress, progress_line, run_switch,
            settings_button, toolbar,
        };
    }
    /// The app's colours: it has one theme.
    pub use crate::theme::DARK as THEME;
    /// Windows closed by the app's own close button.
    pub use crate::theme::WindowExt;
    pub use crate::theme::accent_hover;
    pub use crate::toolkit::text::{heading, section_title};
    pub use crate::widgets::{
        Sorted, check, column_head, hud_label, icon_toggle, rail_slider, toggle, tree_item_lit,
        tree_pane,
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

    /// The title of its Preferences page: its name unless it has a shorter one.
    /// (`name` stays the key saved pages are found by.)
    fn settings_title(&self) -> String {
        self.name()
    }

    /// Its pages, in the order their entries show in the library's left pane. Asked every
    /// frame: an add-on that hides itself returns none.
    fn pages(&self) -> Vec<Page> {
        Vec::new()
    }

    /// Draws the page `id` in the library's right pane.
    fn page_ui(&mut self, id: &str, ui: &mut egui::Ui, host: &mut dyn Host) {
        let _ = (id, ui, host);
    }

    /// Whether the page `id` uses `key`, pressed alone, while it is shown: the key then
    /// reaches the page in its frame's input, and does not do what it is mapped to.
    fn takes_key(&self, id: &str, key: egui::Key) -> bool {
        let _ = (id, key);
        false
    }

    /// Its own page of Preferences, named after the add-on: its settings, and whether it
    /// shows at all.
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let _ = ui;
    }

    /// Its rows under Preferences ▸ its page ▸ Updates: how its edition gets its new
    /// versions.
    fn updates_ui(&mut self, ui: &mut egui::Ui) {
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

    /// The rows of the list `list` under page `page`, asked every frame it is the list shown:
    /// the same `Arc` until something in them changed. `None` when there is no such list
    /// any more.
    fn list_rows(&mut self, page: &str, list: &str) -> Option<Arc<[ListRow]>> {
        let _ = (page, list);
        None
    }

    /// The titles of the list's own columns, in order (at most
    /// [`OWN_COLUMNS`]); each row fills them in [`ListRow::marks`]. Empty, the
    /// list shows Sync and Quality ([`ListRow::sync`], [`ListRow::quality`]).
    /// Asked whenever its rows change.
    fn list_columns(&mut self, page: &str, list: &str) -> Vec<String> {
        let _ = (page, list);
        Vec::new()
    }

    /// Over that list, when there is something to say.
    fn list_bar(&mut self, page: &str, list: &str, ui: &mut egui::Ui) {
        let _ = (page, list, ui);
    }

    /// The menu of a page's entry with lists (its + too), or of its list `list`.
    fn entry_menu(&mut self, page: &str, list: Option<&str>, ui: &mut egui::Ui) {
        let _ = (page, list, ui);
    }

    /// Its own entries in the track list's right-click panel, for the rows of `list` at the
    /// places `rows`.
    fn rows_menu(&mut self, page: &str, list: &str, rows: &[usize]) -> Vec<(Icon, String)> {
        let _ = (page, list, rows);
        Vec::new()
    }

    /// The entry of [`Addon::rows_menu`] at the place `entry` was picked.
    fn rows_picked(&mut self, page: &str, list: &str, rows: &[usize], entry: usize) {
        let _ = (page, list, rows, entry);
    }

    /// What it is doing now that quitting would cut off, as the quit question lists it.
    fn quit_task(&self) -> Option<&'static str> {
        None
    }

    /// The app is quitting.
    fn quit(&mut self) {}

    /// Where the app looks for its new versions: the app's own releases
    /// unless the add-on's edition has its own. Asked when a check starts
    /// (at start, and after [`Host::check_for_updates`]); never while
    /// `FADES_NO_UPDATE_CHECK` is set.
    fn updates(&self) -> Updates {
        Updates::App
    }

    /// Its readers of guest drives, asked once at start: on every drive
    /// that opens as a guest they are asked first, before the app's own
    /// readers. They run on threads of their own.
    fn guest_readers(&self) -> Vec<Arc<dyn GuestReader>> {
        Vec::new()
    }

    /// Its catalogue for the Tagging page's lookups: asked about the tracks the release
    /// database could not settle. Asked whenever the page needs it: an add-on that hides
    /// itself returns none.
    fn track_catalogue(&self) -> Option<Arc<dyn TrackCatalogue>> {
        None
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
    /// Its lists, under the entry, which opens and closes them instead of showing a page;
    /// `None` for a page.
    pub lists: Option<Vec<ListEntry>>,
    /// The tooltip of the + on the entry of such lists; empty for none.
    pub add_hint: String,
}

/// A list of an add-on's under its page's entry: the app's track list shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListEntry {
    pub id: String,
    pub name: String,
    /// The entry's tooltip.
    pub hint: String,
    /// Shown after the name, each in its colour.
    pub marks: Vec<(String, egui::Color32)>,
}

/// A row of an add-on's list: the library's track with its file, or what the add-on knows
/// of a track the library has not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListRow {
    /// The track's file; empty while there is none.
    pub file: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration_s: f64,
    /// The columns only an add-on's list has, always shown there.
    pub sync: RowMark,
    pub quality: RowMark,
    /// Its own columns, in the order [`Addon::list_columns`] names them.
    pub marks: Vec<RowMark>,
}

/// The most columns of its own an add-on's list shows.
pub const OWN_COLUMNS: usize = crate::columns::BrowserColumn::OWN.len();

/// What an add-on's column says of a row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowMark {
    pub text: String,
    pub colour: egui::Color32,
    /// The cell's tooltip.
    pub tip: String,
    /// What the column sorts by, then by its text.
    pub order: f64,
}

/// What the app lends an add-on while it draws or works, one frame at a time.
pub trait Host {
    /// The library; `None` when it could not be opened.
    fn library(&mut self) -> Option<&mut library::Library>;
    /// The track under the browser's cursor.
    fn selected_track(&self) -> Option<i64>;
    /// The library's track with the file `path`.
    fn track_of_file(&self, path: &str) -> Option<i64> {
        let _ = path;
        None
    }
    /// Shows the list `list` of `addon`'s page `page` in the track list.
    fn show_list(&mut self, addon: &str, page: &str, list: &str) {
        let _ = (addon, page, list);
    }
    /// Shows `addon`'s page `page`, as a click on its entry does.
    fn show_page(&mut self, addon: &str, page: &str) {
        let _ = (addon, page);
    }
    /// The tracks on the decks: their files must not change underneath them.
    fn loaded_tracks(&self) -> Vec<i64>;
    /// The file of track `id` changed: read it again and refresh the views.
    fn track_changed(&mut self, id: i64);
    /// The audio of tracks `ids` was replaced by a better copy with the music at the
    /// same times: read the files again, forget their stems, and analyse them again
    /// (tempo and grid too; locked ones stay as they are).
    fn audio_replaced(&mut self, ids: &[i64]);
    /// Tracks, playlists or files in the music folders were added or changed: refresh
    /// the browser and add the music folders' new files to the library.
    fn library_changed(&mut self);
    /// The add-on put the new audio files `files` in the music folders: they are looked up
    /// once they are in the library, and their empty fields filled from the sure answers.
    /// Told again about a file, it asks nothing twice.
    fn look_up_new(&mut self, files: &[PathBuf]) {
        let _ = files;
    }
    /// The formats files were made from, by their path ("FLAC" for an MP3 encoded from
    /// one): the track list's Quality column says it. Takes the place of what was told
    /// before.
    fn came_from(&mut self, origins: HashMap<String, String>) {
        let _ = origins;
    }
    /// A short message for the user.
    fn notify(&mut self, text: &str);
    /// Sends `command` to the browser's preview player (it plays on the cue output; on a
    /// device without one, on the main output while no deck plays).
    fn preview(&mut self, command: engine::DeckCommand);
    /// The preview player now: what it holds, where it plays.
    fn preview_state(&mut self) -> engine::DeckState;
    /// The height of a row of the library's track list (a setting), for lists drawn the
    /// same way.
    fn row_height(&self) -> f32;
    /// The text in the search box over the library's left pane, as typed: a page
    /// that lists things of its own filters them by it, as the track list does.
    fn search(&self) -> &str;
    /// Looks for a new version again, asking [`Addon::updates`] (after its source
    /// changed). Done at the next frame.
    fn check_for_updates(&mut self);
    /// The app's collections in order, then those only another device sent. Guest
    /// drives are not among them.
    fn collections(&self) -> Vec<CollectionInfo>;
    /// The library tracks the collections `ids` (of [`Host::collections`]) hold together,
    /// by the rule the library's Collection list follows. Ids no longer known count for
    /// nothing; guest drives' tracks are never in it.
    fn collection_members(&self, ids: &[String]) -> HashSet<i64>;
    /// What Next ranks the library's tracks `ids` on, by track, for a drive's analysis
    /// file ([`library::drive_analysis`]): written beside them when they are copied to a
    /// drive, so Next can suggest them from that drive. Tracks it cannot read are left out.
    fn drive_analysis(
        &mut self,
        ids: &[i64],
    ) -> std::collections::HashMap<i64, library::drive_analysis::TrackAnalysis> {
        self.library()
            .map_or_else(std::collections::HashMap::new, |lib| {
                library::drive_analysis::from_library(lib, ids, fades_separate::embed::MODEL)
            })
    }
}

/// The app's encrypted keys (Preferences ▸ Library ▸ Tagging keeps the same ones).
pub trait Secrets: Send + Sync {
    /// The secret called `name`; empty when there is none.
    fn get(&self, name: &str) -> String;
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
}

/// The pace the app's own background work follows: full speed while
/// nothing plays; while sound plays (and a few seconds after), one track at
/// a time across all background work, at the lowest priority.
#[derive(Debug, Clone, Default)]
pub struct BackgroundPace(crate::background_pace::Pace);

impl BackgroundPace {
    /// Waits for the right to work on one track and holds it until the
    /// value returned is dropped (on the same thread).
    pub fn turn(&self) -> Box<dyn std::any::Any> {
        crate::background_pace::low_turn(&self.0)
    }

    /// Whether the background is held back now (sound plays).
    pub fn is_paced(&self) -> bool {
        self.0.is_paced()
    }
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
    /// The music folders of the collection in use at start.
    pub music_folders: Vec<PathBuf>,
    /// The pace heavy work follows, so it never takes the machine from a
    /// set.
    pub pace: BackgroundPace,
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
    /// The app's own (USB Export), not an add-on: it has no part in the add-ons'
    /// Preferences page.
    builtin: bool,
}

thread_local! {
    /// The add-ons, on the UI thread that draws them.
    static ADDONS: RefCell<Vec<Registered>> = const { RefCell::new(Vec::new()) };
}

/// Plugs `addons` in, not started yet.
pub(crate) fn register(addons: Vec<Box<dyn Addon>>) {
    ADDONS.with_borrow_mut(|all| {
        all.extend(addons.into_iter().map(|addon| Registered {
            addon,
            builtin: false,
        }));
    });
}

/// Plugs `addon` in while the app runs, and starts it.
pub(crate) fn plug_in(mut addon: Box<dyn Addon>, services: Services, host: &mut dyn Host) {
    addon.start(services, host);
    register(vec![addon]);
}

/// Plugs a page of the app's own in, the way an add-on's is.
#[cfg(not(target_os = "ios"))]
pub(crate) fn register_builtin(addon: Box<dyn Addon>) {
    ADDONS.with_borrow_mut(|all| {
        all.push(Registered {
            addon,
            builtin: true,
        });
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

/// Every add-on, the app's own left out.
fn each_addon(mut f: impl FnMut(&mut Registered)) {
    ADDONS.with_borrow_mut(|all| all.iter_mut().filter(|r| !r.builtin).for_each(&mut f));
}

pub(crate) fn start(services: &Services, host: &mut dyn Host) {
    each(|r| r.addon.start(services.clone(), host));
}

/// What the add-ons are doing that quitting would cut off.
pub(crate) fn quit_tasks() -> Vec<&'static str> {
    ADDONS.with_borrow(|all| all.iter().filter_map(|r| r.addon.quit_task()).collect())
}

pub(crate) fn quit() {
    each(|r| r.addon.quit());
}

/// Where the app's updates come from: the first add-on with a source of its own.
pub(crate) fn updates() -> Updates {
    let mut updates = Updates::App;
    each(|r| {
        if matches!(updates, Updates::App) {
            updates = r.addon.updates();
        }
    });
    updates
}

/// The first add-on's catalogue for the lookups; `None` without one.
pub(crate) fn track_catalogue() -> Option<Arc<dyn TrackCatalogue>> {
    let mut found = None;
    each(|r| {
        if found.is_none() {
            found = r.addon.track_catalogue();
        }
    });
    found
}

/// Every add-on's guest readers, in order.
pub(crate) fn guest_readers() -> Vec<Arc<dyn GuestReader>> {
    let mut all = Vec::new();
    each(|r| all.extend(r.addon.guest_readers()));
    all
}

/// Whether an add-on is plugged in: the public build has none.
pub(crate) fn present() -> bool {
    ADDONS.with_borrow(|all| all.iter().any(|r| !r.builtin))
}

/// The title of the add-ons' Preferences page: the add-on's name, or a
/// generic one for several; `None` without an add-on.
pub(crate) fn settings_title() -> Option<String> {
    let mut names = Vec::new();
    each_addon(|r| names.push(r.addon.settings_title()));
    match names.len() {
        0 => None,
        1 => names.pop(),
        _ => Some(crate::i18n::tr("Add-ons").to_owned()),
    }
}

/// The add-ons' own Preferences page, one under the other.
pub(crate) fn settings_rows(ui: &mut egui::Ui) {
    let mut first = true;
    each_addon(|r| {
        if !std::mem::take(&mut first) {
            ui.add_space(Space::XL);
        }
        ui.push_id(r.addon.name(), |ui| r.addon.settings_ui(ui));
    });
}

/// The add-ons' rows under Preferences ▸ its page ▸ Updates.
pub(crate) fn update_rows(ui: &mut egui::Ui) {
    each(|r| {
        ui.push_id(r.addon.name(), |ui| r.addon.updates_ui(ui));
    });
}

/// Which add-on page the library shows: the add-on's name and the page's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageKey {
    pub addon: String,
    pub page: String,
}

/// Which list of an add-on's the library shows: its page, and its id there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListKey {
    pub(crate) page: PageKey,
    pub(crate) list: String,
}

/// Runs `f` on the add-on of the list or page `key`.
fn with_addon<R>(key: &PageKey, f: impl FnOnce(&mut dyn Addon) -> R) -> Option<R> {
    ADDONS.with_borrow_mut(|all| {
        let found = all.iter_mut().find(|r| r.addon.name() == key.addon)?;
        Some(f(&mut *found.addon))
    })
}

/// Whether the page `page`, which is shown, uses `key` itself.
pub(crate) fn takes_key(page: &PageKey, key: egui::Key) -> bool {
    with_addon(page, |a| a.takes_key(&page.page, key)).unwrap_or(false)
}

pub(crate) fn list_rows(key: &ListKey) -> Option<Arc<[ListRow]>> {
    with_addon(&key.page, |a| a.list_rows(&key.page.page, &key.list)).flatten()
}

pub(crate) fn list_columns(key: &ListKey) -> Vec<String> {
    let mut titles =
        with_addon(&key.page, |a| a.list_columns(&key.page.page, &key.list)).unwrap_or_default();
    titles.truncate(OWN_COLUMNS);
    titles
}

pub(crate) fn list_bar(key: &ListKey, ui: &mut egui::Ui) {
    with_addon(&key.page, |a| a.list_bar(&key.page.page, &key.list, ui));
}

pub(crate) fn entry_menu(key: &PageKey, list: Option<&str>, ui: &mut egui::Ui) {
    with_addon(key, |a| a.entry_menu(&key.page, list, ui));
}

pub(crate) fn rows_menu(key: &ListKey, rows: &[usize]) -> Vec<(Icon, String)> {
    with_addon(&key.page, |a| a.rows_menu(&key.page.page, &key.list, rows)).unwrap_or_default()
}

pub(crate) fn rows_picked(key: &ListKey, rows: &[usize], entry: usize) {
    with_addon(&key.page, |a| {
        a.rows_picked(&key.page.page, &key.list, rows, entry);
    });
}

/// The page `key` as its add-on gives it now.
pub(crate) fn page(key: &PageKey) -> Option<Page> {
    pages().into_iter().find(|(k, _)| k == key).map(|(_, p)| p)
}

/// The list `key` as its add-on gives it now.
pub(crate) fn list_entry(key: &ListKey) -> Option<ListEntry> {
    let lists = page(&key.page)?.lists?;
    lists.into_iter().find(|l| l.id == key.list)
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

    struct Elsewhere;

    impl TrackCatalogue for Elsewhere {
        fn name(&self) -> String {
            "Elsewhere".into()
        }
        fn ready(&self) -> bool {
            false
        }
        fn per_run(&self) -> usize {
            1
        }
        fn session(&self, _: RunContext) -> Box<dyn CatalogueSession> {
            unreachable!("never ready")
        }
    }

    struct Brings;

    impl Addon for Brings {
        fn name(&self) -> String {
            "brings".into()
        }

        fn track_catalogue(&self) -> Option<Arc<dyn TrackCatalogue>> {
            Some(Arc::new(Elsewhere))
        }
    }

    #[test]
    fn the_app_alone_brings_no_catalogue_and_an_addon_may() {
        unregister_all();
        assert!(track_catalogue().is_none(), "the public build has none");
        register(vec![Box::new(Probe::default()), Box::new(Brings)]);
        let found = track_catalogue().map(|c| c.name());
        unregister_all();
        assert_eq!(found.as_deref(), Some("Elsewhere"));
    }

    struct Writes;

    impl Addon for Writes {
        fn name(&self) -> String {
            "writes".into()
        }

        fn quit_task(&self) -> Option<&'static str> {
            Some("Exporting to the USB key")
        }
    }

    #[test]
    fn quitting_asks_about_what_an_addon_is_doing() {
        unregister_all();
        register(vec![Box::new(Probe::default()), Box::new(Writes)]);
        let (app, _renderer) = crate::App::offline();
        let text = app.cut_off_by_closing(&fades_engine::EngineState::default());
        unregister_all();
        let text = text.expect("something runs");
        assert!(text.contains("• Exporting to the USB key"), "{text}");
    }

    /// The public app names no outside catalogue: the one it once carried lives in an
    /// add-on now. Only the readers of what earlier versions stored may spell its name.
    #[test]
    fn the_public_sources_name_no_outside_catalogue() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let word = ["spot", "ify"].concat();
        let readers = [
            "library/src/retag/store.rs",
            "library/src/retag/store_tests.rs",
            "library/src/retag/sources.rs",
            "library/src/retag/sources_tests.rs",
            "library/src/retag/catalogue.rs",
            "app/src/retag/settings.rs",
        ];
        let mut found = Vec::new();
        let mut folders = vec![crates.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let name = path
                    .strip_prefix(&crates)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if text.to_lowercase().contains(&word) && !readers.contains(&name.as_str()) {
                    found.push(name);
                }
            }
        }
        assert!(found.is_empty(), "{found:?}");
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

    /// The host lists the collections and answers their tracks by the Collection list's
    /// rule: folder scopes, the synced collections with them, never a guest drive.
    #[test]
    fn an_addon_reads_the_collections_and_their_tracks() {
        let dir =
            std::env::temp_dir().join(format!("fades-addon-collections-{}", std::process::id()));
        let (music, usb) = (dir.join("Music"), dir.join("USB"));
        for d in [&music, &usb] {
            std::fs::create_dir_all(d).unwrap();
        }
        let files: Vec<PathBuf> = [music.join("a.mp3"), usb.join("b.mp3"), dir.join("c.mp3")]
            .into_iter()
            .inspect(|f| std::fs::write(f, b"x").unwrap())
            .collect();
        let (mut app, _renderer) = crate::App::offline();
        let ids = app.browser.add_files(&files);
        assert_eq!(ids.len(), 3);
        let collections = crate::collections::Collections::from_folders(vec![music])
            .created("USB")
            .unwrap()
            .with_folder(1, usb)
            .unwrap()
            .toggled(0)
            .unwrap();
        app.browser.set_collections(collections);
        app.browser
            .set_synced_collections([("MP3".to_owned(), [ids[2]].into())].into());
        app.settings.guest_collections = vec!["KEY".into()];
        let host: &dyn Host = &app;
        let listed: Vec<(String, bool)> = host
            .collections()
            .into_iter()
            .map(|c| (c.name, c.active))
            .collect();
        assert_eq!(
            listed,
            [
                ("Collection".to_owned(), false),
                ("USB".to_owned(), true),
                ("MP3".to_owned(), true)
            ],
            "no guest drive"
        );
        let id = |name: &str| {
            host.collections()
                .into_iter()
                .find(|c| c.name == name)
                .unwrap()
                .id
        };
        assert_eq!(host.collection_members(&[id("USB")]), [ids[1]].into());
        assert_eq!(
            host.collection_members(&[id("Collection")]),
            [ids[0]].into()
        );
        assert_eq!(
            host.collection_members(&[id("USB"), id("MP3")]),
            [ids[1], ids[2]].into()
        );
        assert_eq!(host.collection_members(&["KEY".into()]), HashSet::new());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A page that keeps the search text it was given.
    #[derive(Default)]
    struct Searched {
        seen: std::rc::Rc<RefCell<String>>,
    }

    impl Addon for Searched {
        fn name(&self) -> String {
            "searched".into()
        }

        fn pages(&self) -> Vec<Page> {
            vec![Page {
                id: "one".into(),
                ..Page::default()
            }]
        }

        fn page_ui(&mut self, _id: &str, _ui: &mut egui::Ui, host: &mut dyn Host) {
            host.search().clone_into(&mut self.seen.borrow_mut());
        }
    }

    #[test]
    fn a_page_reads_the_left_panes_search_as_typed() {
        let page = Searched::default();
        let seen = page.seen.clone();
        register(vec![Box::new(page)]);
        let (mut app, _renderer) = crate::App::offline();
        app.browser.search_shown("Deep  House");
        let key = PageKey {
            addon: "searched".into(),
            page: "one".into(),
        };
        let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
            assert!(page_ui(&key, ui, &mut app));
        });
        output.textures_delta.clear();
        unregister_all();
        assert_eq!(*seen.borrow(), "Deep  House");
    }
}
