//! The collections in the browser: the tracks of the active ones, one
//! collection's menu (the COLLECTIONS section opens it), its name dialog
//! and clearing one collection. The rules live in `crate::collections`;
//! the settings keep the list, and the app applies the menu's choices
//! (`BrowserAction::Collection`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};
use fades_library::NodeKind;

use crate::collections::{CollectionAction, CollectionInfo, Collections, Picked, keep_members};
use crate::i18n::tr;
use crate::modal::Ask;

use super::collections_tree::RowAction;
use super::dialogs::BrowserAsk;
use super::tree::{NameAnswer, name_window};
use super::{Browser, BrowserAction};

/// A collection's name as the left pane shows it: marked when it is
/// shared with another device.
pub(super) fn shown_name(c: &crate::collections::Collection) -> String {
    if c.shared_with.is_empty() {
        c.name.clone()
    } else {
        format!("{} · {}", c.name, tr("shared"))
    }
}

/// A collection's name being typed: a new one (`renaming` is `None`), or
/// collection `renaming`'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Naming {
    pub(crate) renaming: Option<usize>,
    pub(crate) name: String,
    pub(crate) error: Option<&'static str>,
}

/// The browser's copy of the collections, and what it works out of them.
#[derive(Debug, Default)]
pub(super) struct CollectionState {
    /// The collections, as the settings have them.
    pub(super) list: Collections,
    /// The tracks of the active collections; `None` while they hold all.
    pub(super) members: Option<HashSet<i64>>,
    /// Counts the changes of `members`, so a new set of the same size is
    /// still seen as new.
    pub(super) members_version: u64,
    /// The name dialog of the COLLECTIONS section.
    pub(super) naming: Option<Naming>,
    /// Folders added with FOLDERS' +, waiting for their collection.
    pub(super) adding: Option<super::folder_menu::Adding>,
    /// The collections other devices sent with their synced smart lists:
    /// name and the rows of their members here.
    pub(super) synced: std::collections::BTreeMap<String, std::collections::BTreeSet<i64>>,
    /// The rows of the tracks another device added: never loose ones of
    /// this device's first collection.
    pub(super) arrived: std::collections::BTreeSet<i64>,
    /// Where the tracks' files sit on the other devices, for the rules on
    /// the file path.
    pub(super) places: HashMap<i64, Vec<String>>,
    /// The first collection holds a track.
    pub(super) first_holds: bool,
    /// The listed devices (their records folder names) whose collections
    /// count; `None` until the app says: all rows count.
    pub(super) devices: Option<std::collections::BTreeSet<String>>,
}

impl CollectionState {
    /// Reads the collections the listed devices sent (all, until the app
    /// names the devices).
    pub(super) fn reload_synced(&mut self, lib: &mut fades_library::Library) {
        self.take_synced(Synced::read(lib, self.devices.as_ref()));
    }

    /// Only the tracks still `here` count.
    pub(super) fn forget(&mut self, here: &HashSet<i64>) {
        self.arrived.retain(|id| here.contains(id));
        for tracks in self.synced.values_mut() {
            tracks.retain(|id| here.contains(id));
        }
        self.places.retain(|id, _| here.contains(id));
    }

    pub(super) fn take_synced(&mut self, read: Synced) {
        self.synced = read.collections;
        self.arrived = read.arrived;
        self.places = read.places;
    }
}

/// What the other devices' syncs brought, as the library has it.
#[derive(Debug, Default)]
pub(super) struct Synced {
    collections: std::collections::BTreeMap<String, std::collections::BTreeSet<i64>>,
    arrived: std::collections::BTreeSet<i64>,
    places: HashMap<i64, Vec<String>>,
}

impl Synced {
    /// Reads them: of the devices `listed`, or of all.
    pub(super) fn read(
        lib: &mut fades_library::Library,
        listed: Option<&std::collections::BTreeSet<String>>,
    ) -> Self {
        let conn = lib.sync_connection();
        let read = match listed {
            Some(listed) => fades_syncdata::scope_db::synced_collections_of(conn, listed),
            None => fades_syncdata::scope_db::synced_collections(conn),
        };
        Self {
            collections: read.unwrap_or_default(),
            arrived: fades_syncdata::arrived::arrived_tracks(conn).unwrap_or_default(),
            places: fades_syncdata::place_db::elsewhere(conn, listed).unwrap_or_default(),
        }
    }
}

impl Browser {
    /// The collections as the settings have them now.
    pub(crate) fn set_collections(&mut self, collections: Collections) {
        let folders = collections.folders();
        self.collections.list = collections;
        self.set_folders(folders);
        self.update_members();
        self.recompute();
    }

    /// The devices in the Fades Sync list (their IDs): only their collections
    /// are listed, so one that left the list leaves nothing behind.
    pub(crate) fn set_sync_devices<S: AsRef<str>>(&mut self, ids: &[S]) {
        let dirs: std::collections::BTreeSet<String> = ids
            .iter()
            .map(|id| fades_syncdata::shard::device_dir(id.as_ref()))
            .collect();
        if self.collections.devices.as_ref() == Some(&dirs) {
            return;
        }
        self.collections.devices = Some(dirs);
        self.reload_synced_collections();
        self.update_members();
        self.recompute();
    }

    /// Reads the collections the listed devices sent.
    pub(super) fn reload_synced_collections(&mut self) {
        let Ok(lib) = &mut self.lib else { return };
        self.collections.reload_synced(lib);
    }

    /// Which tracks the active collections hold, from their paths.
    pub(super) fn update_members(&mut self) {
        let picked = self
            .collections
            .list
            .active_picked(&self.synced_collection_names());
        // A ticked key brings the library tracks it holds: they count as
        // the collection's, so they show (once) even when no library
        // collection holds them.
        let members = self.members_of(&picked).map(|mut m| {
            m.extend(self.held_by_ticked_guests());
            m
        });
        let first = Picked {
            own: vec![0],
            ..Picked::default()
        };
        self.collections.first_holds = self
            .members_of(&first)
            .map_or(!self.rows.is_empty(), |m| !m.is_empty());
        if members != self.collections.members {
            self.collections.members = members;
            self.collections.members_version += 1;
        }
    }

    /// The library tracks the collections `picked` hold together; `None`
    /// when they hold every track.
    fn members_of(&self, picked: &Picked) -> Option<HashSet<i64>> {
        let tracks = self.rows.iter().map(|r| (r.id, r.path.as_str()));
        self.collections.list.members_of(
            picked,
            &self.collections.synced,
            &self.collections.arrived,
            tracks,
        )
    }

    /// The collections in order, then those only another device sent, for
    /// an add-on.
    pub(crate) fn collection_infos(&self) -> Vec<CollectionInfo> {
        self.collections.list.infos(&self.synced_collection_names())
    }

    /// The library tracks the collections `ids` (of
    /// [`Browser::collection_infos`]) hold together, for an add-on.
    pub(crate) fn members_of_ids(&self, ids: &[String]) -> HashSet<i64> {
        let picked = self
            .collections
            .list
            .picked(ids, &self.synced_collection_names());
        self.members_of(&picked)
            .unwrap_or_else(|| self.rows.iter().map(|r| r.id).collect())
    }

    /// The names of the collections other devices sent.
    pub(crate) fn synced_collection_names(&self) -> Vec<String> {
        self.collections.synced.keys().cloned().collect()
    }

    /// The active collections' tracks, in the library's order.
    pub(super) fn collection_tracks(&self) -> Vec<i64> {
        let members = self.collections.members.as_ref();
        self.rows
            .iter()
            .map(|r| r.id)
            .filter(|id| members.is_none_or(|m| m.contains(id)))
            .collect()
    }

    /// The Collection list: the active collections' tracks, then the rows
    /// of the guests ticked under Collection.
    pub(super) fn list_collection(&mut self) -> Vec<i64> {
        let before = std::mem::take(&mut self.external);
        let mut tracks = self.collection_tracks();
        let guests = self.collection_guest_rows(&tracks);
        tracks.extend(guests);
        self.forget_covers(&before);
        tracks
    }

    /// The collections by name, for smartlist rules on `COLLECTION`.
    pub(super) fn collection_scopes(&self) -> crate::collections::CollectionScopes {
        self.collections
            .list
            .scopes()
            .with_synced(&self.collections.synced)
            .with_arrived(&self.collections.arrived)
    }

    /// Whether the smartlist `query` names a collection (`is`): its list
    /// then holds that collection's tracks even when it is switched off.
    pub(super) fn picks_collection(query: &str) -> bool {
        fades_library::smart::query_names_collection(query)
    }

    /// `tracks` without those outside the active collections.
    pub(super) fn collection_only(&self, tracks: Vec<i64>) -> Vec<i64> {
        keep_members(tracks, self.collections.members.as_ref())
    }

    /// The tracks of list `list`: a smartlist's are its matches in the
    /// active collections (or in the collection it names); a playlist keeps
    /// all its own.
    pub(super) fn smartlist_tracks(&self, list: i64, tracks: Vec<i64>) -> Vec<i64> {
        let smart = self
            .nodes
            .iter()
            .any(|n| n.id == list && n.kind == NodeKind::Smartlist);
        let names_one = self
            .nodes
            .iter()
            .any(|n| n.id == list && n.query.as_deref().is_some_and(Self::picks_collection));
        if smart && !names_one {
            self.collection_only(tracks)
        } else {
            tracks
        }
    }

    /// The active collections' names, for an exported or printed list;
    /// "No collection" when all are off.
    pub(crate) fn collection_title(&self) -> String {
        let names = self.synced_collection_names();
        let list = &self.collections.list;
        let mut all = list.active_names();
        all.extend(list.synced_active(&names));
        if all.is_empty() {
            return tr("No collection").to_owned();
        }
        all.join(" + ")
    }

    /// The tracks Analyze, Export and Reset Played-State of list `node`'s
    /// menu work on (`None`: Collection) (tests).
    #[cfg(test)]
    pub(crate) fn menu_tracks(&self, node: Option<i64>) -> Vec<i64> {
        let node = node.and_then(|id| self.nodes.iter().find(|n| n.id == id));
        self.list_tracks(node)
    }

    /// The FOLDERS section's folders: the active collections' (tests).
    #[cfg(test)]
    pub(crate) fn shown_folders(&self) -> &[PathBuf] {
        &self.folders
    }

    /// The collections other devices sent, as given (tests).
    #[cfg(test)]
    pub(crate) fn set_synced_collections(
        &mut self,
        synced: std::collections::BTreeMap<String, std::collections::BTreeSet<i64>>,
    ) {
        self.collections.synced = synced;
        self.update_members();
        self.recompute();
    }

    /// The tracks the active collections hold (tests).
    #[cfg(test)]
    pub(crate) fn collection_members(&self) -> Option<&HashSet<i64>> {
        self.collections.members.as_ref()
    }

    /// The collections, each a tick that switches it on or off, then
    /// each local one's own menu (the "◉ Collection" row opens it).
    pub(super) fn collections_menu(&mut self, ui: &mut Ui) {
        let collections = self.collections.list.clone();
        crate::toolkit::text::caption(ui, tr("Collections"));
        for (index, c) in collections.list().iter().enumerate() {
            let action = RowAction::Collection(CollectionAction::Toggle(index));
            let name = shown_name(c);
            self.collection_tick(ui, &name, collections.is_active(index), action);
        }
        for (_, label, name, on) in self.collection_guests() {
            self.collection_tick(ui, &label, on, RowAction::Guest(name, !on));
        }
        ui.separator();
        if crate::widgets::menu_item(ui, tr("New collection…")).clicked() {
            self.name_collection(None);
            ui.close();
        }
        ui.separator();
        crate::toolkit::text::caption(ui, tr("Edit"));
        for (index, c) in collections.list().iter().enumerate() {
            crate::widgets::submenu(ui, c.name.clone(), |ui| {
                self.collection_menu(ui, &collections, index);
            });
        }
    }

    /// One tick of the menu: a click hands `action` to the app.
    fn collection_tick(&mut self, ui: &mut Ui, name: &str, on: bool, action: RowAction) {
        let tick = if on { "✓" } else { "   " };
        let toggle = ui.add(
            crate::toolkit::Button::new(&format!("{tick}  {name}"))
                .left()
                .text_size(11.5),
        );
        if toggle.clicked() {
            self.choose_row(action);
        }
    }

    /// One collection's menu: rename, folders, clear, delete.
    pub(super) fn collection_menu(&mut self, ui: &mut Ui, collections: &Collections, index: usize) {
        if crate::widgets::menu_item(ui, tr("Rename…")).clicked() {
            self.name_collection(Some(index));
            ui.close();
        }
        if ui
            .button(tr("Add folder…"))
            .on_hover_text(tr("A folder of your computer, to this collection"))
            .clicked()
        {
            self.pick_collection_folder(index);
            ui.close();
        }
        let collection = &collections.list()[index];
        let folders = &collection.folders;
        if !folders.is_empty() {
            self.receive_menu(ui, collection, index);
        }
        if !folders.is_empty() {
            crate::widgets::submenu(ui, tr("Remove folder"), |ui| {
                for folder in folders {
                    if ui.button(folder.display().to_string()).clicked() {
                        let action = CollectionAction::RemoveFolder(index, folder.clone());
                        self.choose_collection(action);
                        ui.close();
                    }
                }
            });
        }
        ui.separator();
        if crate::widgets::menu_item(ui, tr("Clear collection…")).clicked() {
            self.ask_clear_collection(index);
            ui.close();
        }
        if collections.can_delete(&self.synced_collection_names())
            && crate::widgets::menu_item(ui, tr("Delete collection…")).clicked()
        {
            self.ask_delete_collection(index);
            ui.close();
        }
    }

    /// Which folder music received into the collection goes to: its own
    /// folders first (the one it goes to now marked), then the places of
    /// the one folder list, then a folder picked with the system's picker.
    fn receive_menu(
        &mut self,
        ui: &mut Ui,
        collection: &crate::collections::Collection,
        index: usize,
    ) {
        use crate::folder_choices::{self, Kind};
        crate::widgets::submenu(ui, tr("Received music goes to…"), |ui| {
            let root = self.music_place.root().map(Path::to_path_buf);
            let now = match root {
                Some(_) => crate::received::destination::marked(collection),
                None => crate::received::destination::destination(collection),
            };
            let mut mark = now.clone();
            if let Some(root) = &root {
                let own = crate::storage::layout::Layout::new(root.clone()).collection(collection);
                let label = format!("{} {}", own.display(), tr("(default)"));
                crate::widgets::radio(ui, &mut mark, None, label);
                for folder in collection.folders.iter().filter(|f| **f != own) {
                    let label = folder.display().to_string();
                    crate::widgets::radio(ui, &mut mark, Some(folder.clone()), label);
                }
            } else {
                let mut shown: Vec<PathBuf> = collection.folders.clone();
                let places = folder_choices::places_here(&self.collections.list);
                let choices = folder_choices::choices(&collection.name, &places);
                for c in choices.iter().filter(|c| c.kind != Kind::Elsewhere) {
                    if !shown.contains(&c.path) {
                        shown.push(c.path.clone());
                    }
                }
                for folder in shown {
                    let label = folder.display().to_string();
                    crate::widgets::radio(ui, &mut mark, Some(folder), label);
                }
            }
            if mark != now {
                self.choose_collection(CollectionAction::Receive(index, mark));
                ui.close();
            }
            if crate::widgets::menu_item(ui, tr(folder_choices::elsewhere_label())).clicked() {
                let name = collection.name.clone();
                let chosen = root.is_some();
                self.dialog.open(
                    || crate::native_dialog::FileDialog::new().pick_folder(),
                    move |b: &mut Self, dir: PathBuf| {
                        // With a music folder, the folder picked is meant.
                        let folder = if chosen {
                            dir
                        } else {
                            folder_choices::named_in(&dir, &name)
                        };
                        b.choose_collection(CollectionAction::Receive(index, Some(folder)));
                    },
                );
                ui.close();
            }
        });
    }

    /// Hands a choice of the Collection menu to the app.
    pub(crate) fn choose_collection(&mut self, action: CollectionAction) {
        self.tree_actions.push(BrowserAction::Collection(action));
    }

    /// Asks for folders of the computer to add to collection `index`.
    fn pick_collection_folder(&mut self, index: usize) {
        self.dialog.open(
            || crate::native_dialog::FileDialog::new().pick_folders(),
            move |b: &mut Self, dirs: Vec<PathBuf>| {
                for dir in dirs.into_iter().filter(|d| d.is_dir()) {
                    b.choose_collection(CollectionAction::AddFolder(index, dir));
                }
            },
        );
    }

    /// Opens the name dialog: for a new collection, or collection
    /// `renaming`'s.
    pub(crate) fn name_collection(&mut self, renaming: Option<usize>) {
        let name = renaming
            .and_then(|i| self.collections.list.list().get(i))
            .map_or_else(String::new, |c| c.name.clone());
        self.collections.naming = Some(Naming {
            renaming,
            name,
            error: None,
        });
    }

    fn collection_name_of(&self, index: usize) -> String {
        self.collections
            .list
            .list()
            .get(index)
            .map_or_else(String::new, |c| c.name.clone())
    }

    /// Asks before deleting collection `index`.
    pub(crate) fn ask_delete_collection(&mut self, index: usize) {
        let text = format!(
            "{} \"{}\"? {}",
            tr("Do you really want to delete the collection"),
            self.collection_name_of(index),
            tr("Its folders leave the list; no file and no track is deleted."),
        );
        self.ask = Some(Ask::destructive(
            "Delete collection",
            text,
            "Delete",
            BrowserAsk::DeleteCollection(index),
        ));
    }

    /// Asks before clearing collection `index`: alone, it is the whole
    /// library, as before collections.
    pub(crate) fn ask_clear_collection(&mut self, index: usize) {
        if self.collections.list.list().len() == 1 {
            if self.loaded.is_empty() {
                self.ask = Some(Ask::destructive(
                    "Clear collection",
                    tr(
                        "Do you really want to clear your entire collection? The files stay on disk.",
                    ),
                    "Clear",
                    BrowserAsk::ClearCollection,
                ));
            } else {
                crate::toast::warning(tr("Unload the decks before clearing the collection."));
            }
            return;
        }
        let text = format!(
            "{} \"{}\"? {}",
            tr("Do you really want to remove the tracks of the collection"),
            self.collection_name_of(index),
            tr(
                "from the library? Tracks another collection holds stay, and the files stay on disk."
            ),
        );
        self.ask = Some(Ask::destructive(
            "Clear collection",
            text,
            "Clear",
            BrowserAsk::ClearCollectionOf(index),
        ));
    }

    /// Removes the tracks only collection `index` holds from the library
    /// (never a file, nor a track loaded on a deck).
    pub(crate) fn clear_collection_of(&mut self, index: usize) {
        let tracks = self
            .collections
            .list
            .only_in(index, self.rows.iter().map(|r| (r.id, r.path.as_str())));
        self.remove_unloaded(tracks);
    }

    /// The name dialog of the Collection menu.
    pub(super) fn collection_name_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut naming) = self.collections.naming.take() else {
            return;
        };
        let title = if naming.renaming.is_some() {
            ("Rename collection", "Rename")
        } else {
            ("New collection", "Create")
        };
        match name_window(
            ctx,
            title,
            "Name of the collection:",
            &mut naming.name,
            naming.error,
        ) {
            NameAnswer::Open => self.collections.naming = Some(naming),
            NameAnswer::Cancel => {}
            NameAnswer::Ok => self.finish_naming(naming),
        }
    }

    /// Takes the typed name, or keeps the dialog open saying why not.
    pub(crate) fn finish_naming(&mut self, naming: Naming) {
        match (
            self.collections
                .list
                .check_name(&naming.name, naming.renaming),
            naming.renaming,
        ) {
            (Ok(name), None) => self.choose_collection(CollectionAction::Create(name)),
            (Ok(name), Some(index)) => {
                self.choose_collection(CollectionAction::Rename(index, name));
            }
            (Err(e), _) => {
                self.collections.naming = Some(Naming {
                    error: Some(e.text()),
                    ..naming
                });
            }
        }
    }

    /// The name dialog, while open (tests).
    #[cfg(test)]
    pub(crate) fn collection_naming(&self) -> Option<&Naming> {
        self.collections.naming.as_ref()
    }
}
