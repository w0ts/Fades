use crate::toolkit::Space;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, ScrollArea, Ui};
use fades_library::{Library, Node, NodeKind, TrackRow};

use crate::analysis_queue::{AnalysisQueue, Parts};
use crate::columns::{BrowserColumn, ColumnLayout, MAX_SORT_CRITERIA, Sorting};
use crate::key_view::KeyView;
use crate::preview::Preview;
use crate::selection::Selection;
use crate::smartlist_editor::SmartlistEditor;
use crate::suggest_panel::{Master, SuggestPanel};
use crate::tag_writer::TagWriter;
use crate::theme;
use crate::track_edit::TrackEdit;

mod analysis;
mod analysis_scope;
mod archive_groups;
pub(crate) mod auto_button;
mod automatic_cues;
mod bar_one;
mod beat_grids;
mod beat_model_ask;
pub(crate) mod border_tabs;
mod card;
pub use analysis::AnalysedGrid;
mod collections_menu;
mod collections_tree;
mod column_fit;
#[cfg(test)]
pub(crate) use collections_menu::Naming;
mod deletion;
mod dialogs;
mod drives;
mod external;
mod favorite_targets;
#[cfg(not(target_os = "macos"))]
pub(crate) use external::LIBRARY_XML_HINT;
pub use external::{Outside, music_source};
mod dupes;
mod dupes_compare;
mod dupes_page;
mod editor_page;
mod file_hash;
mod files;
mod folder_menu;
mod follow;
pub(crate) use files::reveal;
mod guest_analysis;
mod guests;
mod harder_grids;
pub use guests::GuestLoad;
mod discard;
mod inline;
mod jobs;
mod lit;
mod matches;
mod next_guests;
mod overbridge;
mod own_edits;
mod playlist_notes;
mod rating_popup;
mod reading;
mod remote;
mod snapshots_page;
pub(crate) use remote::LoadOf;
mod add_to_list;
mod add_to_list_view;
mod addon_list;
mod recall;
mod rescan;
mod retag;
mod retag_fill;
mod retag_new;
mod retag_page;
mod retag_review;
mod score_wash;
mod section_cues;
mod sets_page;
pub(crate) mod shared;
mod stats_page;
mod stems;
mod table;
mod tags;
mod toolbar;
mod track_list_page;
mod track_menu;
mod track_menu_view;
mod trash_desk;
mod trash_page;
pub(crate) use trash_desk::Held as TrashHeld;
mod tree;
mod tree_held;
mod tree_items;
pub mod tree_order;
mod walk;
pub use tree::TreeNode;
pub(crate) use walk::Page;

pub(crate) use files::is_inside_other_app_data;
pub use files::library_path;
use table::drag_preview;
#[cfg(test)]
pub(crate) use table::dragged_item_text;

/// The deck a load without a deck of its own goes to: the first stopped one,
/// else the first playing with its fader down (not `in_use`), else A.
pub fn free_deck(deck_count: usize, playing: [bool; 4], in_use: [bool; 4]) -> usize {
    let decks = || 0..deck_count.min(4);
    decks()
        .find(|&d| !playing[d])
        .or_else(|| decks().find(|&d| !in_use[d]))
        .unwrap_or(0)
}

/// The left pane's first width, and the range its edge drags within.
pub(crate) const LEFT_PANE_WIDTH: f32 = 210.0;
const LEFT_PANE_RANGE: std::ops::RangeInclusive<f32> = 150.0..=500.0;

/// A saved left pane width as the pane takes it: inside the range, and
/// the first width for a value that is not a number.
pub(crate) fn left_pane_width(saved: f32) -> f32 {
    if saved.is_finite() {
        saved.clamp(*LEFT_PANE_RANGE.start(), *LEFT_PANE_RANGE.end())
    } else {
        LEFT_PANE_WIDTH
    }
}

const COVER_SIDE: f32 = 48.0;

const PAGE_ROWS: i32 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackDrag {
    pub id: i64,
    pub title: String,
    pub tracks: Vec<i64>,
    pub entries: Option<(i64, Vec<usize>)>,
}

impl TrackDrag {
    pub fn single(id: i64, title: String) -> Self {
        Self {
            id,
            title,
            tracks: vec![id],
            entries: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Source {
    #[default]
    Collection,
    Node(i64),
    Folder(PathBuf),
    History(i64),
    Recordings,
    Loops,
    Set(i64),
    External(Outside, Vec<usize>),
    /// A computer's library pulled over Wi-Fi sync (its device id), whole or
    /// one of its playlists (by key): read only.
    Remote(String, Option<String>),
    /// A list an add-on keeps under its entry.
    Addon(crate::addon::ListKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetDrag(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeDrag(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceDrag(pub Source);

/// The Next entry of the sidebar dragged onto a favorite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextDrag;

/// A row of the left pane that opens something other than a list (an
/// add-on's page, a collection), dragged onto a favorite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetDrag(pub crate::favorites::Target);

/// A top-level item of the left pane dragged by its header, to move it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeItemDrag(pub TreeNode);

/// What only a touch screen's library has: the track card, the import of
/// music (the copy that is running) and the sources pane, which gives the
/// list the whole width once a source is chosen.
#[derive(Default)]
struct TouchState {
    /// The sources pane is folded away.
    sources_hidden: bool,
    /// The pane was opened by the tree encoder and folds again at this time.
    peek_until: Option<std::time::Instant>,
    /// The source the list showed last frame: a new one folds the pane.
    last_source: Option<Source>,
    running: Option<std::sync::Arc<crate::storage::Progress>>,
    /// The track card a tap opens.
    card: card::CardState,
    /// A phone: the sources button is in the hub's column, not in a row of
    /// the library.
    phone: bool,
    /// The Next area's bar (the deck and AUTO buttons, Stats and the cards)
    /// is hidden, so the list has its room: the phone's Cards button.
    bar_hidden: bool,
    /// An iPad: the favorites bar always shows, with the sources fold in
    /// front of the first favorite and Cards in place of the last.
    ipad: IpadBar,
    /// The list's sideways scroll, which a finger drags.
    across: Across,
}

/// The track list's sideways scroll: where it is, how far it goes and where
/// the list was drawn (a finger dragging inside it moves it).
struct Across {
    offset: f32,
    most: f32,
    rect: egui::Rect,
}

impl Default for Across {
    fn default() -> Self {
        Self {
            offset: 0.0,
            most: 0.0,
            rect: egui::Rect::NOTHING,
        }
    }
}

/// An iPad's favorites bar and what it asks of the app.
#[derive(Default)]
struct IpadBar {
    on: bool,
    /// The Cards button of the bar was tapped.
    cards_clicked: bool,
}

pub enum BrowserAction {
    Load {
        deck: usize,
        track: i64,
    },
    LoadAs {
        deck: usize,
        track: i64,
        mode: fades_control::LoadMode,
    },
    LoadSet {
        deck: usize,
        set: i64,
    },
    ExportSet(i64),
    /// Load an Overbridge box's snapshot onto a deck's box (asked first).
    LoadSnapshot {
        deck: usize,
        path: std::path::PathBuf,
    },
    ImportSet,
    FoldersChanged(Vec<PathBuf>),
    /// The Collection menu's choice, for the settings.
    Collection(crate::collections::CollectionAction),
    /// These music folders were scanned just now.
    FoldersScanned(Vec<PathBuf>),
    LibraryXmlChanged(Option<PathBuf>),
    Preview(Vec<fades_engine::DeckCommand>),
    SaveLoop(crate::sample_view::LoopDrag),
    /// A load from the matches: the AUTO mode and Key-T's key shift
    /// apply to it, as to no other load.
    LoadMatch {
        deck: usize,
        track: i64,
        mode: Option<fades_control::LoadMode>,
    },
    /// The drive `name` opens as a guest (`guest`) or never again.
    GuestDrive {
        name: String,
        guest: bool,
    },
    /// The guest drive `name`'s tracks join the Collection list (`on`) or
    /// leave it.
    GuestCollection {
        name: String,
        on: bool,
    },
    /// The Track Editor opens with this track (its row's menu).
    EditInTrackEditor(i64),
    /// The Track Editor opens with the track of this deck (its cover
    /// dropped on the editor).
    EditDeckInTrackEditor(usize),
    /// The border tab that shows or hides the Next area's cards.
    ToggleCards,
    /// The border tab that shows or hides the favorites.
    ToggleFavorites,
    /// The track of this deck (its title area dropped on a playlist) is
    /// added to the playlist.
    AddDeckToPlaylist {
        deck: usize,
        playlist: i64,
    },
    /// A recorded set (`.fset`) opens for playback.
    OpenPerformanceSet(PathBuf),
    /// A recorded set is to be deleted (the app asks first).
    DeletePerformanceSet(PathBuf),
}

/// A page with a table of its own, in place of the track list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListPage {
    /// The recorded sets.
    Sets,
    /// Fades' own trash.
    Trash,
    /// The Overbridge boxes' snapshots (all, or one device type's).
    Snapshots,
}

/// A recorded set as the tree lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct SetListing {
    pub path: PathBuf,
    pub title: String,
    pub length_s: f64,
    pub tracks: usize,
    /// Tracks not found in the library.
    pub missing: usize,
}

/// Which optional parts of the browser show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panes {
    pub favorites: bool,
    pub preview_player: bool,
}

impl Default for Panes {
    fn default() -> Self {
        Self {
            favorites: true,
            preview_player: true,
        }
    }
}

/// The border tabs, the search field and the list's column, as last drawn.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct BorderDrawn {
    pub tabs: Option<[egui::Rect; 3]>,
    pub search: egui::Rect,
    pub list: egui::Rect,
    /// The favorites' row (nothing while it is hidden).
    pub favorites: egui::Rect,
}

#[allow(clippy::struct_excessive_bools)]
pub struct Browser {
    lib: Result<Library, String>,
    /// The library's file when it did not open: a restore can replace it.
    damaged: Option<PathBuf>,
    rows: Vec<TrackRow>,
    index: HashMap<i64, usize>,
    nodes: Vec<Node>,
    recordings: Option<i64>,
    loops: Option<i64>,
    /// Whether Recordings and Loops hold tracks (`note_lists_held`).
    lists_held: (bool, bool),
    hidden_nodes: Vec<TreeNode>,
    /// The order of the pane's top-level items.
    tree_order: tree_items::TreeOrder,
    source: Source,
    /// The active collections' music folders.
    folders: Vec<PathBuf>,
    /// The collections, the tracks of those on, the menu's name dialog.
    collections: collections_menu::CollectionState,
    histories: Vec<fades_library::HistorySession>,
    current_history: Option<i64>,
    played: HashSet<i64>,
    /// The last plays the list dims tracks by.
    pub(crate) lately: crate::played_lately::PlayedLately,
    history_positions: Vec<(i64, i64)>,
    external: Vec<TrackRow>,
    /// Where each row of `external` came from, when it came from a library.
    external_origin: Vec<Option<external::Origin>>,
    /// The libraries pulled from paired computers, and the rows of the one shown.
    remote: remote::RemoteState,
    library_xml: Option<external::OutsideLibrary>,
    music: Option<external::OutsideLibrary>,
    programs: Vec<external::OutsideLibrary>,
    by_path: HashMap<String, i64>,
    subdirs: HashMap<PathBuf, Vec<PathBuf>>,
    /// Whether each fold of the tree is open, as the tree last drew it.
    folds: HashMap<walk::Fold, bool>,
    /// A fold opened or closed from a controller, for the tree to follow.
    toggled: Option<walk::Fold>,
    /// The group header the tree encoder is on, when it is on one.
    tree_cursor: Option<walk::Group>,
    /// The tree scrolls to the row the encoder is on (this frame only).
    tree_follow: bool,
    tree_actions: Vec<BrowserAction>,
    /// The Overbridge section: the boxes' snapshots.
    overbridge: overbridge::Section,
    /// Playlist notes and the comments of the entries shown.
    playlist_notes: playlist_notes::NotesState,
    /// The playlists other people share with this person.
    shared: shared::Shared,
    search: String,
    search_error: Option<String>,
    /// The search field takes the keyboard in the next frame (`find`).
    find: bool,
    search_history: Vec<String>,
    view: Vec<i64>,
    view_source: Vec<usize>,
    sort: Sorting,
    pub columns: ColumnLayout,
    /// Counts the width changes made outside the table (a fit, a reset):
    /// each lays the columns out again from the kept widths.
    widths_epoch: u32,
    /// The rows the list drew last: a fitted column measures their texts.
    drawn_rows: std::ops::Range<usize>,
    pub favorites: Vec<String>,
    pub panes: Panes,
    /// The add-on page shown in place of the track list, if any.
    addon_page: Option<crate::addon::PageKey>,
    /// Where that page goes this frame, kept by `ui` for the app to draw in.
    addon_rect: Option<egui::Rect>,
    /// The rows of the add-on's list shown, as the add-on last gave them.
    addon_list: Option<addon_list::AddonList>,
    /// The formats files were made from, by path, as an add-on told
    /// (`addon::Host::came_from`).
    origins: HashMap<String, String>,
    /// Where the last frame put the border tabs and what stands by them.
    #[cfg(test)]
    pub(crate) drawn: BorderDrawn,
    /// Where the last frame put the border tabs: the pane's edge neither
    /// lights up nor drags under them.
    tabs_area: Option<egui::Rect>,
    /// The width of the left pane, dragged on its edge.
    left_width: f32,
    /// That width once the drag is over: what the settings keep.
    left_width_settled: f32,
    /// The Track Editor's page.
    editor_page: editor_page::EditorPage,
    pub row_height: f32,
    pub inplace_edit: bool,
    inline: Option<inline::InlineEdit>,
    /// The music folders' scan and the drives they live on.
    scan: drives::FolderScan,
    columns_menu_at: Option<(egui::Pos2, u64)>,
    /// The header the columns menu was opened on.
    columns_menu_for: Option<BrowserColumn>,
    rating_popup: Option<rating_popup::RatingPopup>,
    columns_query: String,
    analysis: AnalysisQueue,
    pub activity: crate::activity::Activity,
    /// The popup with the running tasks is open (a touch screen's column).
    pub(crate) jobs_open: bool,
    rescan: crate::rescan_queue::RescanQueue,
    deletion: Option<deletion::Deletion>,
    analysis_dialog: Option<(Vec<i64>, Parts, analysis_scope::Scope)>,
    stem_jobs: crate::stem_jobs::StemJobs,
    /// Stem hashes of track files being worked out off the UI thread.
    file_hashes: file_hash::FileHashes,
    section_jobs: crate::section_cues::SectionJobs,
    /// Tracks whose automatic cues changed since the app last asked.
    automatic_changed: Vec<i64>,
    /// Tracks whose stored key or loudness may have changed (an analysis,
    /// a rescan, tags written) since the app last asked: the decks holding
    /// them show the new values.
    facts_changed: Vec<i64>,
    /// The tracks whose section map was looked for this session.
    maps_asked: std::collections::HashSet<i64>,
    pub(crate) auto_button: auto_button::AutoButton,
    /// Measures for matching, taken in the background.
    measures: crate::measure_queue::MeasureQueue,
    /// How many tracks the collection had when measures were last asked.
    measures_rows: usize,
    /// The beat grid analysis the user asks for, and the beat model's
    /// download, asked for on first use.
    beat_grids: crate::beat_grid_queue::BeatGridQueue,
    beat_model_ask: beat_model_ask::BeatModelAsk,
    /// Tracks "Analyse harder" separates first: they go on to the beat
    /// model once their stems are there.
    harder_waiting: HashSet<i64>,
    pub(crate) retag: retag::Retag,
    /// The Duplicates page and its search.
    pub(crate) dupes: dupes::Dupes,
    /// The page with a table of its own shown in place of the track list.
    list_page: Option<ListPage>,
    /// This device's trash, and what Fades' own holds.
    trash: trash_desk::Desk,
    /// Added files that are tracks deleted before.
    recall: recall::Recall,
    /// What the trash did to drum kits, for the app to take in.
    kit_changes: Vec<crate::kits::Change>,
    /// The track list of one of them, or of a recording, in its place.
    track_list: Option<track_list_page::TrackListPage>,
    /// The library being read again on a thread of its own.
    reading: Option<reading::Reading>,
    /// The tracks' sound vectors, for "sounds like" suggestions.
    sounds: HashMap<i64, Vec<f32>>,
    /// The tempo-master deck the smartlists that follow it compare with.
    master: Option<fades_library::smart::Master>,
    /// Whether the list shown follows the master deck.
    follows_master: bool,
    /// When the list shown last followed a change of the master deck.
    master_followed: Option<std::time::Instant>,
    /// The features switched on, for the menus.
    pub features: crate::features::Features,
    stem_dirs: crate::stems::StemDirs,
    /// The music folder, where the stems and the imports go.
    music_place: crate::storage::folders::Chosen,
    generated: std::cell::RefCell<HashMap<i64, Option<PathBuf>>>,
    stem_model_ask: stems::ModelAsk,
    /// What the system allowed when a separation was last refused for
    /// memory; the background separations wait until it allows more.
    stem_memory_refused: Option<u64>,
    analysis_range: fades_analysis::BpmRange,
    analyze_imports: bool,
    /// What waited when the app closed was queued again.
    analysis_resumed: bool,
    /// The lookups that waited when the app closed were asked for again.
    lookups_resumed: bool,
    /// Fill empty hotcue slots with section cues after each analysis.
    fill_hotcues: bool,
    tag_writer: TagWriter,
    ctx: Option<egui::Context>,
    keys: KeyView,
    editing: Option<TrackEdit>,
    found_in: Option<(i64, Vec<i64>)>,
    /// A track to relocate and the files found for it, to choose from.
    relocating: Option<(i64, Vec<PathBuf>)>,
    /// "Add to playlist…" open: the picker of the playlist.
    add_picker: Option<add_to_list_view::Picker>,
    preview: Preview,
    preview_state: fades_engine::DeckState,
    loaded: Vec<i64>,
    sets: Vec<fades_library::SampleSetRow>,
    /// The recorded sets, listed under Sets.
    performance_sets: Vec<SetListing>,
    sample_decks: [bool; 4],
    /// The decks that play with their fader up: a load there replaces what
    /// is heard.
    decks_in_use: [bool; 4],
    deleting: Option<(Vec<i64>, bool)>,
    /// The clean-up of imported tracks asked for: how many months old.
    /// The touch import: its cleanup dialog and its running copy.
    touch: TouchState,
    ask: Option<crate::modal::Ask<dialogs::BrowserAsk>>,
    consistency: Option<fades_library::maintenance::ConsistencyReport>,
    smart_editor: Option<SmartlistEditor>,
    renaming: Option<(i64, String, Option<String>)>,
    folder_playlist: Option<(PathBuf, String, Option<String>)>,
    cue_marks: std::cell::RefCell<HashMap<i64, std::rc::Rc<[crate::columns::CueMark]>>>,
    covers: std::cell::RefCell<Option<crate::covers::CoverCache>>,
    pub suggestions: SuggestPanel,
    selection: Selection,
    scroll_to_selected: bool,
    /// The list goes back to its top on the next frame (Next's matches
    /// changed).
    scroll_to_top: bool,
    message: Option<String>,
    dialog: crate::dialog::Then<Browser>,
    /// Edits (and removed tracks) for the app's undo history.
    pub(crate) undo_notes: Vec<crate::undo::Note>,
}

const PREPARATION: &str = "Preparation";

impl Browser {
    pub fn open(folders: Vec<PathBuf>) -> Self {
        let path = library_path();
        let mut lib = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(|e| e.to_string())
            .and_then(|()| Library::open(&path).map_err(|e| e.to_string()));
        if cfg!(target_os = "ios")
            && let Ok(lib) = &mut lib
        {
            match lib.rebase_container_paths(
                &crate::dirs::home().to_string_lossy(),
                std::path::Path::exists,
            ) {
                Ok(0) => {}
                Ok(n) => log::warn!("library: {n} track paths moved to this app's folder"),
                Err(e) => log::warn!("library: paths not moved: {e}"),
            }
        }
        if let Err(e) = &lib {
            crate::toast::error(format!(
                "Cannot open the library at {}: {e}",
                path.display()
            ));
        }
        let failed = lib.is_err();
        let mut browser = Self::with_library(lib);
        browser.damaged = failed.then_some(path);
        browser.folders = folders;
        browser.scan.drives = crate::drive_watch::DriveWatch::system();
        browser.watch_drives();
        // Only the library on disk uses the similarity model kept beside it.
        if let Ok(mut m) = browser.analysis.sound.lock() {
            m.set_path(Some(crate::sound_model::path()));
        }
        // The background measures fill in the vectors of tracks analysed
        // before the model was there, with the same model.
        browser.measures.sound = std::sync::Arc::clone(&browser.analysis.sound);
        browser
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        let mut browser = Self::with_library(Library::open_in_memory().map_err(|e| e.to_string()));
        // Never the real separation model: it is the user's, and heavy.
        browser.stem_jobs = crate::stem_jobs::StemJobs::new(PathBuf::from("in-memory/no-model"));
        browser
    }

    /// A browser on a library file of its own, so other connections to the
    /// same file (the sync workers') see what it holds.
    #[cfg(test)]
    pub fn in_file(path: &std::path::Path) -> Self {
        let mut browser = Self::with_library(Library::open(path).map_err(|e| e.to_string()));
        browser.stem_jobs = crate::stem_jobs::StemJobs::new(PathBuf::from("in-memory/no-model"));
        browser
    }

    // One field per line of a plain constructor: it is as long as the browser is wide.
    #[allow(clippy::too_many_lines)]
    fn with_library(lib: Result<Library, String>) -> Self {
        Self {
            lib,
            damaged: None,
            rows: Vec::new(),
            index: HashMap::new(),
            nodes: Vec::new(),
            recordings: None,
            loops: None,
            lists_held: (false, false),
            hidden_nodes: Vec::new(),
            tree_order: tree_items::TreeOrder::default(),
            playlist_notes: playlist_notes::NotesState::default(),
            shared: shared::Shared::default(),
            source: Source::Collection,
            folders: Vec::new(),
            collections: collections_menu::CollectionState::default(),
            histories: Vec::new(),
            current_history: None,
            sets: Vec::new(),
            performance_sets: Vec::new(),
            sample_decks: [false; 4],
            decks_in_use: [false; 4],
            history_positions: Vec::new(),
            played: HashSet::new(),
            lately: crate::played_lately::PlayedLately::new(crate::played_lately::Stamp::now()),
            external: Vec::new(),
            external_origin: Vec::new(),
            remote: remote::RemoteState::default(),
            library_xml: None,
            music: None,
            programs: Vec::new(),
            by_path: HashMap::new(),
            subdirs: HashMap::new(),
            folds: HashMap::new(),
            toggled: None,
            tree_cursor: None,
            tree_follow: false,
            tree_actions: Vec::new(),
            overbridge: overbridge::Section::default(),
            search: String::new(),
            search_error: None,
            find: false,
            search_history: Vec::new(),
            view: Vec::new(),
            view_source: Vec::new(),
            sort: Sorting::new(),
            columns: ColumnLayout::default(),
            widths_epoch: 0,
            drawn_rows: 0..0,
            favorites: crate::favorites::defaults(),
            panes: Panes::default(),
            addon_page: None,
            addon_rect: None,
            addon_list: None,
            origins: HashMap::new(),
            #[cfg(test)]
            drawn: BorderDrawn {
                tabs: None,
                search: egui::Rect::NOTHING,
                list: egui::Rect::NOTHING,
                favorites: egui::Rect::NOTHING,
            },
            tabs_area: None,
            left_width: LEFT_PANE_WIDTH,
            left_width_settled: LEFT_PANE_WIDTH,
            editor_page: editor_page::EditorPage::default(),
            row_height: 24.0,
            inplace_edit: true,
            inline: None,
            scan: drives::FolderScan::default(),
            columns_menu_at: None,
            columns_menu_for: None,
            rating_popup: None,
            columns_query: String::new(),
            suggestions: SuggestPanel::default(),
            covers: std::cell::RefCell::default(),
            cue_marks: std::cell::RefCell::default(),
            renaming: None,
            folder_playlist: None,
            smart_editor: None,
            consistency: None,
            deleting: None,
            touch: TouchState::default(),
            ask: None,
            loaded: Vec::new(),
            keys: KeyView::default(),
            editing: None,
            found_in: None,
            relocating: None,
            add_picker: None,
            preview: Preview::default(),
            preview_state: fades_engine::DeckState::default(),
            analysis: AnalysisQueue::default(),
            activity: crate::activity::Activity::default(),
            jobs_open: false,
            rescan: crate::rescan_queue::RescanQueue::default(),
            deletion: None,
            analysis_dialog: None,
            stem_jobs: crate::stem_jobs::StemJobs::new(crate::prefs::stem_model_path()),
            file_hashes: file_hash::FileHashes::default(),
            section_jobs: crate::section_cues::SectionJobs::default(),
            automatic_changed: Vec::new(),
            facts_changed: Vec::new(),
            maps_asked: std::collections::HashSet::new(),
            auto_button: auto_button::AutoButton::default(),
            measures: crate::measure_queue::MeasureQueue::default(),
            measures_rows: 0,
            beat_grids: crate::beat_grid_queue::BeatGridQueue::default(),
            beat_model_ask: beat_model_ask::BeatModelAsk::default(),
            harder_waiting: HashSet::new(),
            retag: retag::Retag::default(),
            dupes: dupes::Dupes::default(),
            list_page: None,
            trash: trash_desk::Desk::default(),
            recall: recall::Recall::default(),
            kit_changes: Vec::new(),
            track_list: None,
            reading: None,
            sounds: HashMap::new(),
            master: None,
            follows_master: false,
            master_followed: None,
            features: crate::features::Features::default(),
            stem_dirs: crate::stems::StemDirs::own_only(),
            music_place: crate::storage::folders::Chosen::default(),
            generated: std::cell::RefCell::default(),
            stem_model_ask: stems::ModelAsk::default(),
            stem_memory_refused: None,
            analysis_range: fades_analysis::BpmRange::AUTOMATIC,
            analyze_imports: false,
            analysis_resumed: false,
            lookups_resumed: false,
            fill_hotcues: true,
            tag_writer: TagWriter::default(),
            ctx: None,
            selection: Selection::default(),
            scroll_to_selected: false,
            scroll_to_top: false,
            message: None,
            dialog: crate::dialog::Then::new("browser"),
            undo_notes: Vec::new(),
        }
        .opened()
    }

    /// Reads the library and shows the collection.
    fn opened(mut self) -> Self {
        let pace = self.rescan.pace();
        self.analysis.pace = pace.clone();
        self.measures.pace = pace.clone();
        self.section_jobs.pace = pace.clone();
        self.beat_grids.pace = pace;
        self.refresh();
        self.show(Source::Collection);
        self
    }

    pub fn library(&mut self) -> Option<&mut Library> {
        self.lib.as_mut().ok()
    }

    /// The library file, when it is there but did not open.
    pub fn damaged_library(&self) -> Option<&std::path::Path> {
        self.damaged.as_deref().filter(|_| self.lib.is_err())
    }

    /// Takes `lib` (restored in place of a damaged one) as the library.
    pub fn adopt_library(&mut self, lib: Library) {
        self.lib = Ok(lib);
        self.damaged = None;
        self.refresh();
        self.show(Source::Collection);
    }

    /// A browser whose library file at `path` did not open.
    #[cfg(test)]
    pub fn damaged_at(path: &std::path::Path) -> Self {
        let mut browser = Self::with_library(Err("file is not a database".to_owned()));
        browser.damaged = Some(path.to_owned());
        browser
    }

    /// Reads the whole library at once, while the screen waits: for when it
    /// opens or is another one from here on. What changed it elsewhere is
    /// read on a thread ([`refresh_soon`](Self::refresh_soon)), what the
    /// person edited row by row ([`refresh_changed`](Self::refresh_changed)).
    pub fn refresh(&mut self) {
        // What a thread still reads is older than this.
        self.reading = None;
        let Ok(lib) = &mut self.lib else { return };
        let read = reading::Read::of(lib, self.collections.devices.as_ref());
        self.refresh_with(read);
    }

    /// The library as `read` just now has it, with what is quick to read.
    fn refresh_with(&mut self, read: reading::Read) {
        self.cue_marks.borrow_mut().clear();
        self.sounds = read.sounds;
        self.measures
            .vectors_here(|id| self.sounds.contains_key(&id));
        // The guests' vectors went with the old ones: Next takes them again.
        self.scan.guests.in_next.signature = None;
        self.collections.take_synced(read.synced);
        match read.rows {
            Ok(rows) => {
                self.by_path = rows.iter().map(|r| (r.path.clone(), r.id)).collect();
                self.rows = rows;
                self.index_rows();
            }
            Err(e) => crate::toast::error(e.to_string()),
        }
        self.rows_changed();
        self.suggestions.matching.forget_measures();
        self.refresh_lists();
    }

    fn select_track(&mut self, track: i64) {
        if let Some(row) = self.view.iter().position(|&v| v == track) {
            self.selection.select(row);
            self.scroll_to_selected = true;
        }
    }

    pub fn jump_to_track(&mut self, track: i64) {
        if !self.view.contains(&track) {
            self.search.clear();
            self.show(Source::Collection);
        }
        self.select_track(track);
    }

    pub fn set_preview_state(&mut self, state: &fades_engine::DeckState) {
        self.preview_state = *state;
    }

    pub fn set_key_view(&mut self, keys: KeyView) {
        self.keys = keys;
    }

    pub fn set_loaded(&mut self, tracks: Vec<i64>) {
        self.loaded = tracks;
    }

    pub(crate) fn open_set(&mut self, id: i64) {
        self.show(Source::Set(id));
    }

    pub(crate) fn shown_set(&self) -> Option<i64> {
        match self.source {
            Source::Set(id) => Some(id),
            _ => None,
        }
    }

    pub fn set_decks_in_use(&mut self, decks: [bool; 4]) {
        self.decks_in_use = decks;
    }

    pub fn set_sample_decks(&mut self, decks: [bool; 4]) {
        self.sample_decks = decks;
    }

    fn refresh_sets(&mut self) {
        self.sets = self
            .lib
            .as_ref()
            .ok()
            .and_then(|l| l.sample_sets().ok())
            .unwrap_or_default();
        if matches!(self.source, Source::Set(id) if !self.sets.iter().any(|s| s.id == id)) {
            self.source = Source::Collection;
        }
    }

    pub fn mark_played(&mut self, track: i64) {
        self.played.insert(track);
        self.lately
            .played(track, crate::played_lately::Stamp::now());
        self.refresh_track(track);
        self.refresh_played_lists();
    }

    fn reset_played(&mut self, tracks: &[i64]) {
        for t in tracks {
            self.played.remove(t);
            self.lately.forget(*t, crate::played_lately::Stamp::now());
        }
        self.refresh_played_lists();
    }

    fn refresh_played_lists(&mut self) {
        if matches!(self.source, Source::Node(_)) || self.matching() {
            self.recompute();
        }
    }

    pub fn history_changed(&mut self, current: i64) {
        self.current_history = Some(current);
        if let Some(Ok(histories)) = self.lib.as_ref().ok().map(Library::history_sessions) {
            self.histories = histories;
        }
        if matches!(self.source, Source::History(_)) {
            self.recompute();
        }
    }

    pub fn set_context(&mut self, ctx: &egui::Context) {
        self.ctx = Some(ctx.clone());
    }

    /// The files have other paths now: the list is read again, and what
    /// waits to be worked on is found anew.
    pub(crate) fn files_moved(&mut self) {
        self.measures.cancel();
        self.beat_grids.cancel();
        self.section_jobs.cancel();
        self.measures_rows = usize::MAX;
        self.generated.borrow_mut().clear();
        // At once: no track may be loaded from where its file was.
        self.refresh();
    }

    /// While the app sleeps (`idle_sleep`) the background work takes no new
    /// track: the analysis, the similarity measures, the library rescan and
    /// the stem separation. What runs finishes; all of it goes on when
    /// `asleep` is false again.
    pub(crate) fn hold_background(&self, asleep: bool) {
        self.analysis.hold.set(asleep);
        self.measures.hold.set(asleep);
        self.beat_grids.hold.set(asleep);
        self.section_jobs.hold.set(asleep);
        self.rescan.hold(asleep);
        self.stem_jobs.hold.set(asleep);
    }

    /// While sound plays (and for `background_pace::GRACE` after) the
    /// analysis, the measures and the rescan take one track at a time
    /// between them.
    pub(crate) fn pace_background(&self, paced: bool) {
        self.rescan.pace().set(paced);
    }

    /// The pace every background worker follows (shared with Fades Share).
    pub(crate) fn background_pace(&self) -> crate::background_pace::Pace {
        self.rescan.pace()
    }

    /// Whether the background is paced (sound playing).
    #[cfg(test)]
    pub(crate) fn background_paced(&self) -> bool {
        self.rescan.pace().is_paced()
    }

    /// Whether the background work is held (the sleeping app).
    #[cfg(test)]
    pub(crate) fn background_held(&self) -> bool {
        self.analysis.hold.held()
    }

    /// The left pane's width as the settings keep it (once a drag is over).
    pub fn kept_left_width(&self) -> f32 {
        self.left_width_settled
    }

    /// The left pane at a saved width (see [`left_pane_width`]).
    pub fn set_left_width(&mut self, saved: f32) {
        self.left_width = left_pane_width(saved);
        self.left_width_settled = self.left_width;
    }

    pub fn refresh_track(&mut self, id: i64) {
        self.cue_marks.borrow_mut().remove(&id);
        let Ok(lib) = &self.lib else { return };
        if let (Ok(Some(row)), Some(&i)) = (lib.track(id), self.index.get(&id)) {
            self.rows[i] = row;
        }
    }

    pub(crate) fn cue_marks(&self, id: i64) -> std::rc::Rc<[crate::columns::CueMark]> {
        if let Some(marks) = self.cue_marks.borrow().get(&id) {
            return std::rc::Rc::clone(marks);
        }
        let marks: std::rc::Rc<[_]> = match (&self.lib, self.row(id)) {
            (Ok(lib), Some(track)) if id >= 0 => {
                crate::columns::cue_marks(&lib.cues(id).unwrap_or_default(), track.duration_s)
                    .into()
            }
            _ if id < 0 => self.remote_marks(id),
            _ => std::rc::Rc::from([]),
        };
        self.cue_marks
            .borrow_mut()
            .insert(id, std::rc::Rc::clone(&marks));
        marks
    }

    pub(crate) fn library_track(&self, id: i64) -> Option<TrackRow> {
        self.lib.as_ref().ok()?.track(id).ok()?
    }

    /// The recorded sets the tree lists under Sets.
    pub(crate) fn set_performance_sets(&mut self, sets: Vec<SetListing>) {
        self.performance_sets = sets;
    }

    #[cfg(test)]
    pub(crate) fn performance_sets(&self) -> &[SetListing] {
        &self.performance_sets
    }

    pub(crate) fn library_sets(&self) -> Vec<fades_library::SampleSetRow> {
        self.sets.clone()
    }

    pub(crate) fn library_set(&self, id: i64) -> Option<fades_library::SampleSetRow> {
        self.lib.as_ref().ok()?.sample_set(id).ok()?
    }

    pub(crate) fn library_set_by_title(&self, title: &str) -> Option<i64> {
        self.lib.as_ref().ok()?.sample_set_by_title(title).ok()?
    }

    pub(crate) fn save_library_set(
        &mut self,
        target: Option<i64>,
        set: &fades_formats::nml::SampleSet,
        tracks: &[Option<i64>],
    ) -> Option<i64> {
        let result = self.with_lib_value(|lib| lib.save_sample_set(target, set, tracks));
        self.refresh_sets();
        self.recompute();
        match result {
            Ok(id) => Some(id),
            Err(e) => {
                crate::toast::error(e.to_string());
                None
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn library_cues(&self, id: i64) -> Vec<fades_library::CuePoint> {
        self.lib
            .as_ref()
            .ok()
            .and_then(|lib| lib.cues(id).ok())
            .unwrap_or_default()
    }

    fn row(&self, id: i64) -> Option<&TrackRow> {
        if let Some(k) = crate::guests::next_pool::next_index(id) {
            return self.scan.guests.in_next.pool.rows.get(k);
        }
        if id < 0 {
            return self.external.get(usize::try_from(-id - 1).ok()?);
        }
        self.index.get(&id).map(|&i| &self.rows[i])
    }

    fn row_or_library(&self, id: i64) -> Option<Cow<'_, TrackRow>> {
        self.row(id)
            .map(Cow::Borrowed)
            .or_else(|| self.library_track(id).map(Cow::Owned))
    }

    pub fn resolve(&mut self, id: i64) -> Option<i64> {
        if id >= 0 {
            return Some(id);
        }
        if self.read_only(id) {
            return None;
        }
        let new_id = if let Some(track) = self.external_track_to_import(id) {
            self.lib.as_mut().ok()?.import_external_track(&track).ok()?
        } else {
            let path = PathBuf::from(&self.row(id)?.path);
            let id = self.lib.as_mut().ok()?.add_file(&path).ok()?;
            self.recall(vec![(id, path)], &[]);
            id
        };
        let (mut ids, mut cursor) = self.remember_selection();
        for i in ids.iter_mut().chain(cursor.iter_mut()) {
            if *i == id {
                *i = new_id;
            }
        }
        self.refresh_changed(&[new_id]);
        self.restore_selection(&ids, cursor);
        Some(new_id)
    }

    pub fn set_folders(&mut self, folders: Vec<PathBuf>) {
        if let Source::Folder(f) = &self.source
            && !folders.iter().any(|root| f.starts_with(root))
        {
            self.source = Source::Collection;
            self.recompute();
        }
        self.folders = folders;
        self.watch_drives();
    }

    /// Adds `folder` to the music folders; the new list, or `None` when it
    /// is no folder or in the list already.
    pub fn add_music_folder(&mut self, folder: PathBuf) -> Option<Vec<PathBuf>> {
        if !folder.is_dir() || self.folders.contains(&folder) {
            return None;
        }
        self.folders.push(folder);
        self.watch_drives();
        Some(self.folders.clone())
    }

    /// Adds `folder` to the music folders, scans it and shows it.
    pub fn add_folder(&mut self, folder: PathBuf) -> Option<BrowserAction> {
        let folders = self.add_music_folder(folder.clone())?;
        self.import_folders(vec![folder.clone()]);
        self.show(Source::Folder(folder));
        Some(BrowserAction::FoldersChanged(folders))
    }

    fn remember_selection(&self) -> (Vec<i64>, Option<i64>) {
        let ids = self
            .selection
            .rows()
            .filter_map(|r| self.view.get(r).copied())
            .collect();
        (ids, self.selected())
    }

    fn restore_selection(&mut self, ids: &[i64], cursor: Option<i64>) {
        self.selection.clear();
        let mut wanted: HashMap<i64, usize> = HashMap::new();
        for &id in ids {
            *wanted.entry(id).or_default() += 1;
        }
        for (row, id) in self.view.iter().enumerate() {
            if let Some(left) = wanted.get_mut(id).filter(|n| **n > 0) {
                *left -= 1;
                self.selection.toggle(row);
            }
        }
        if let Some(row) = cursor.and_then(|c| self.view.iter().position(|&v| v == c)) {
            self.selection.set_cursor(row);
        }
    }

    fn recompute(&mut self) {
        let (ids, cursor) = self.remember_selection();
        self.rebuild_view();
        self.restore_selection(&ids, cursor);
    }

    fn rebuild_view(&mut self) {
        if self.lib.is_err() {
            return;
        }
        self.history_positions.clear();
        self.note_lists_held();
        self.follows_master = false;
        self.load_entry_comments();
        let source: Vec<i64> = if self.matching() {
            // "Next" leaves out what was played since Fades started.
            let mut list = self.next_only(self.suggestions.matching.list());
            list.retain(|id| !self.played.contains(id));
            list
        } else {
            match self.source.clone() {
                Source::Folder(dir) => self.list_folder(&dir),
                Source::External(kind, at) => self.list_external(kind, &at),
                Source::Remote(device, node) => self.list_remote(&device, node.as_deref()),
                Source::Addon(key) => self.list_addon(&key),
                Source::Collection => self.list_collection(),
                Source::Node(node) => {
                    let scopes = self.collection_scopes();
                    let cx = fades_library::smart::Context {
                        played: Some(&self.played),
                        master: self.master,
                        collections: Some(&scopes),
                        places: Some(&self.collections.places),
                        ..fades_library::smart::Context::default()
                    };
                    let folder = self
                        .nodes
                        .iter()
                        .any(|n| n.id == node && n.kind == NodeKind::Folder);
                    let lists = if folder {
                        self.folder_lists(node)
                    } else {
                        vec![node]
                    };
                    self.follows_master = self.lists_follow_master(&lists);
                    let mut seen = HashSet::new();
                    self.lib.as_ref().map_or_default(|lib| {
                        lists
                            .into_iter()
                            .flat_map(|list| {
                                let tracks = lib.node_tracks_in(list, &cx).unwrap_or_default();
                                self.smartlist_tracks(list, tracks)
                            })
                            .filter(|id| !folder || seen.insert(*id))
                            .collect()
                    })
                }
                Source::Recordings => self.recorded_tracks(),
                Source::Loops => self.loop_tracks(),
                Source::Set(id) => self
                    .sets
                    .iter()
                    .find(|s| s.id == id)
                    .map_or_default(fades_library::SampleSetRow::distinct_tracks),
                Source::History(session) => self.list_history(session),
            }
        };
        let mut order: Vec<usize> = (0..source.len()).collect();
        match fades_library::Query::parse_search(&self.search) {
            Ok(None) => self.search_error = None,
            Ok(Some(query)) => {
                self.search_error = None;
                self.follows_master |= query.follows_master();
                let scopes = self.collection_scopes();
                let cx = fades_library::smart::Context {
                    played: Some(&self.played),
                    master: self.master,
                    collections: Some(&scopes),
                    places: Some(&self.collections.places),
                    ..fades_library::smart::Context::default()
                };
                order.retain(|&i| {
                    self.row(source[i]).is_some_and(|t| {
                        let more = self.addon_text(i);
                        let more = more.as_deref().unwrap_or_else(|| self.comment_at(i));
                        playlist_notes::search_hit(&query, t, &cx, more)
                    })
                });
            }
            Err(e) => {
                self.search_error = Some(e.message);
                order.clear();
            }
        }
        self.sort_entries(&source, &mut order);
        self.view = order.iter().map(|&i| source[i]).collect();
        self.view_source = order;
    }

    /// Puts `order`, places in `source`, in the order the list is sorted by.
    fn sort_entries(&self, source: &[i64], order: &mut [usize]) {
        let sorting = self.sorting();
        if sorting.is_empty() {
            return;
        }
        let (rows, index, external) = (&self.rows, &self.index, &self.external);
        let get = |id: i64| {
            if id < 0 {
                &external[(-id - 1) as usize]
            } else {
                &rows[index[&id]]
            }
        };
        let list = self.shown_addon_list();
        order.sort_by(|&a, &b| {
            crate::columns::compare_with(sorting, |c| {
                list.and_then(|l| addon_list::compare(l, c, l.row(a)?, l.row(b)?))
                    .unwrap_or_else(|| c.compare(get(source[a]), get(source[b])))
            })
        });
    }

    /// Acts on the answer of a file dialog the browser opened.
    pub fn finish_dialog(&mut self) {
        crate::dialog::Then::finish(self, |b| &mut b.dialog);
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        (deck_count, playing): (usize, [bool; 4]),
        master: Option<Master>,
    ) -> Vec<BrowserAction> {
        let mut actions = Vec::new();
        let t = theme::get(ui.ctx());
        if let Err(e) = &self.lib {
            ui.colored_label(t.danger, format!("Library unavailable: {e}"));
            return actions;
        }
        ui.style_mut().interaction.selectable_labels = false;
        self.ctx = Some(ui.ctx().clone());
        self.follow_master(master);
        self.poll_dupes();
        self.poll_guest_analysis();
        let loaded = self.preview.poll();
        if !loaded.is_empty() {
            actions.push(BrowserAction::Preview(loaded));
        }
        if let Some(title) = self.preview.take_failure() {
            crate::toast::error(format!(
                "This file cannot be played: {title}. It may be missing, damaged or in a format the app cannot read."
            ));
        }
        self.follow_addon_list();
        self.keyboard(ui, deck_count, playing, &mut actions);
        self.addon_rect = None;
        self.editor_page.rect = None;
        self.settle_stats_page();
        self.fold_sources_when_chosen();
        let corner = ui.cursor().min;
        let mut border = corner.x;
        ui.horizontal_top(|ui| {
            border = self.sources_side(ui);
            if !ui.input(|i| i.pointer.any_down()) {
                self.left_width_settled = self.left_width;
            }
            self.follow_addon_list();
            self.right_pane(ui, deck_count, &mut actions);
        });
        if !self.touch_sources() {
            self.border_tabs(ui, egui::pos2(border, corner.y));
        }
        drag_preview(ui.ctx(), self.dragged_list(ui.ctx()));
        self.dialogs(ui.ctx());
        // A deck playing with its fader down takes a load like a free one.
        self.card_ui(ui.ctx(), (deck_count, self.decks_in_use), &mut actions);
        actions.append(&mut self.tree_actions);
        self.mark_match_loads(&mut actions);
        actions
    }

    /// Right of the left pane: the favorites over whatever it shows, an
    /// add-on's page, the Track Editor, Tagging, Duplicates, Sets, the Trash
    /// or the list.
    fn right_pane(&mut self, ui: &mut Ui, deck_count: usize, actions: &mut Vec<BrowserAction>) {
        ui.vertical(|ui| {
            self.top_row(ui);
            self.under_favorites(ui, deck_count, actions);
            #[cfg(test)]
            {
                self.drawn.list = ui.min_rect();
            }
        });
    }

    /// What the right pane shows under the favorites.
    fn under_favorites(
        &mut self,
        ui: &mut Ui,
        deck_count: usize,
        actions: &mut Vec<BrowserAction>,
    ) {
        let size = ui.available_size();
        if self.addon_page.is_some() {
            // The add-on page takes the rest of the right pane; the app
            // draws it there once the browser is done.
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            self.addon_rect = Some(rect);
        } else if self.editor_page.open {
            // The Track Editor too; the app draws it there.
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            self.editor_page.rect = Some(rect);
        } else if self.retag.page {
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                self.tagging_page(ui);
            });
        } else if self.dupes.page {
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                self.dupes_page(ui);
            });
        } else if let Some(page) = self.list_page {
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| match page {
                ListPage::Sets => self.sets_page(ui),
                ListPage::Trash => self.trash_page(ui),
                ListPage::Snapshots => self.snapshots_page(ui),
            });
        } else {
            self.list_column(ui, deck_count, actions);
        }
    }

    /// The preview player and the list under Next's bar.
    fn list_column(&mut self, ui: &mut Ui, deck_count: usize, actions: &mut Vec<BrowserAction>) {
        ui.vertical(|ui| {
            if self.panes.preview_player {
                let state = self.preview_state;
                let commands = self.preview.ui(ui, &state);
                if !commands.is_empty() {
                    actions.push(BrowserAction::Preview(commands));
                }
            }
            let list = ui.available_size();
            ui.allocate_ui_with_layout(list, Layout::top_down(Align::Min), |ui| {
                if self.matching() {
                    self.update_matches();
                    if !self.touch.bar_hidden {
                        self.matches_bar(ui);
                    }
                    self.matches_note(ui);
                }
                if self.recording_tracks_shown() {
                    self.track_list_page(ui);
                    return;
                }
                self.recordings_bar(ui);
                self.addon_bar(ui);
                if self.stats_page_open() {
                    // Next's Stats in place of the list, under the bar.
                    self.suggestions.matching.stats_page(ui);
                } else {
                    self.touch_scroll_across(ui.ctx());
                    let area = ScrollArea::horizontal()
                        .id_salt("columns")
                        .horizontal_scroll_offset(self.touch.across.offset)
                        .show(ui, |ui| {
                            // A margin on the left: the first column is
                            // not against the pane's separator.
                            let mut room = ui.available_rect_before_wrap();
                            room.min.x += Space::M;
                            ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                                self.table(ui, deck_count, actions);
                            });
                        });
                    self.touch.across.offset = area.state.clamped_offset().x;
                    self.touch.across.most =
                        (area.content_size.x - area.inner_rect.width()).max(0.0);
                    self.touch.across.rect = area.inner_rect;
                }
            });
        });
    }

    /// The popups and dialogs the browser opens over the app.
    fn dialogs(&mut self, ctx: &egui::Context) {
        self.columns_popup(ctx);
        self.show_rating_popup(ctx);
        self.rename_dialog(ctx);
        self.notes_dialog(ctx);
        self.comment_dialog(ctx);
        self.collection_name_dialog(ctx);
        self.add_folder_dialog(ctx);
        self.folder_playlist_dialog(ctx);
        self.smartlist_dialog(ctx);
        self.consistency_dialog(ctx);
        self.delete_dialog(ctx);
        self.ask_dialog(ctx);
        self.analysis_options_dialog(ctx);
        self.stem_model_dialog(ctx);
        self.beat_model_dialog(ctx);
        self.edit_dialog(ctx);
        self.found_in_dialog(ctx);
        self.relocate_choice_dialog(ctx);
        self.playlist_picker(ctx);
        self.retag_windows(ctx);
    }

    /// The row over the list: the favorites, fewer of them on a touch device
    /// (6 on a phone, 8 on a tablet) so their names fit.
    fn top_row(&mut self, ui: &mut Ui) {
        #[cfg(test)]
        {
            self.drawn.favorites = egui::Rect::NOTHING;
        }
        if !self.panes.favorites && !self.touch.ipad.on {
            return;
        }
        #[cfg(test)]
        let top = ui.cursor().min;
        let shown = if self.touch.phone {
            6
        } else if cfg!(target_os = "ios") || self.touch.ipad.on {
            8
        } else {
            crate::favorites::SLOTS
        };
        self.favorites_bar(ui, shown);
        #[cfg(test)]
        {
            let bottom = egui::pos2(ui.min_rect().right(), ui.cursor().min.y);
            self.drawn.favorites = egui::Rect::from_min_max(top, bottom);
        }
    }

    /// The search box over the library tree.
    fn left_pane(&mut self, ui: &mut Ui) {
        ui.allocate_ui_with_layout(
            egui::vec2(self.left_width, ui.available_height()),
            Layout::top_down(Align::Min),
            |ui| {
                self.search_box(ui);
                ui.add_space(Space::S);
                crate::toolkit::text::caption(ui, "LIBRARY");
                ScrollArea::vertical()
                    .id_salt("tree")
                    .show(ui, |ui| self.tree(ui));
            },
        );
    }

    fn keyboard(
        &mut self,
        ui: &Ui,
        deck_count: usize,
        playing: [bool; 4],
        actions: &mut Vec<BrowserAction>,
    ) {
        // The browser's open question keeps Enter (its primary) and the
        // arrows: they do not reach the list under it.
        // Nor while the Digitone II's editor under the pointer has them.
        if ui.ctx().text_edit_focused()
            || self.view.is_empty()
            || self.ask.is_some()
            || crate::dn2::editor_rules::has_keys(ui.ctx())
        {
            return;
        }
        let none = egui::Modifiers::NONE;
        let (up, down, page_up, page_down, home, end, enter, f2) = ui.input_mut(|i| {
            (
                i.count_and_consume_key(none, egui::Key::ArrowUp),
                i.count_and_consume_key(none, egui::Key::ArrowDown),
                i.count_and_consume_key(none, egui::Key::PageUp),
                i.count_and_consume_key(none, egui::Key::PageDown),
                i.consume_key(none, egui::Key::Home),
                i.consume_key(none, egui::Key::End),
                i.consume_key(none, egui::Key::Enter),
                i.consume_key(none, egui::Key::F2),
            )
        });
        let delta = (down as i32 - up as i32) + PAGE_ROWS * (page_down as i32 - page_up as i32);
        if delta != 0 {
            self.move_selection(delta);
        }
        if home {
            self.move_selection(i32::MIN);
        }
        if end {
            self.move_selection(i32::MAX);
        }
        if (enter || f2) && self.inplace_edit && self.edit_selected() {
            return;
        }
        if enter && let Some(track) = self.selected() {
            let deck = free_deck(deck_count, playing, self.decks_in_use);
            actions.push(BrowserAction::Load { deck, track });
        }
    }

    pub fn move_selection(&mut self, delta: i32) {
        if self.view.is_empty() {
            return;
        }
        let next = match self.selection.cursor() {
            Some(i) => (i as i64 + i64::from(delta)).clamp(0, self.view.len() as i64 - 1) as usize,
            None if delta == i32::MAX => self.view.len() - 1,
            None => 0,
        };
        self.selection.select(next);
        self.scroll_to_selected = true;
    }

    pub fn step_selection(&mut self, step: i32) -> Option<i64> {
        let row = match self.selection.cursor() {
            Some(c) => c.checked_add_signed(step as isize)?,
            None if step > 0 => 0,
            None => return None,
        };
        let id = *self.view.get(row)?;
        self.selection.select(row);
        self.scroll_to_selected = true;
        Some(id)
    }

    fn cover(&self, ctx: &egui::Context, id: i64) -> Option<egui::TextureId> {
        let row = self.row(id)?;
        let mut covers = self.covers.borrow_mut();
        let covers = covers.get_or_insert_with(|| crate::covers::CoverCache::new(ctx, COVER_SIDE));
        covers.get(ctx, row).map(egui::TextureHandle::id)
    }

    /// The add-on page to draw and where, this frame.
    pub fn addon_place(&self) -> Option<(crate::addon::PageKey, egui::Rect)> {
        Some((self.addon_page.clone()?, self.addon_rect?))
    }

    /// The add-on page shown, or the track list, as a click on its entry does.
    #[cfg(test)]
    pub(crate) fn show_addon_page(&mut self, page: Option<crate::addon::PageKey>) {
        self.addon_page = page;
    }

    /// Shows the add-on page `key` in place of the track list.
    pub(crate) fn open_addon_page(&mut self, key: crate::addon::PageKey) {
        self.suggestions.open = false;
        self.retag.page = false;
        self.dupes.page = false;
        self.list_page = None;
        self.close_editor_page();
        self.addon_page = Some(key);
    }

    /// Back to the track list from an add-on page.
    pub fn close_addon_page(&mut self) {
        self.addon_page = None;
    }

    /// The text in the search box over the left pane, as typed.
    pub fn search_text(&self) -> &str {
        &self.search
    }

    /// What the library pane shows, for the log.
    pub fn page_label(&self) -> String {
        match &self.addon_page {
            Some(key) => format!("the add-on page {}/{}", key.addon, key.page),
            None if self.retag.page => "the Tagging page".to_owned(),
            None if self.dupes.page => "the Duplicates page".to_owned(),
            None if self.list_page == Some(ListPage::Sets) => "the Sets page".to_owned(),
            None if self.list_page == Some(ListPage::Trash) => "the Trash page".to_owned(),
            None if self.list_page == Some(ListPage::Snapshots) => {
                "the Overbridge snapshots".to_owned()
            }
            None => "the track list".to_owned(),
        }
    }

    fn show(&mut self, source: Source) {
        self.addon_page = None;
        self.close_editor_page();
        self.retag.page = false;
        self.dupes.page = false;
        self.list_page = None;
        self.track_list = None;
        self.source = source;
        self.suggestions.open = false;
        self.tree_cursor = None;
        self.sort = self
            .sorting_path()
            .and_then(|path| self.lib.as_ref().ok()?.sorting(&path).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(attribute, descending)| {
                Some((BrowserColumn::from_attribute(attribute)?, !descending))
            })
            .take(MAX_SORT_CRITERIA)
            .collect();
        self.recompute();
    }

    fn sorting_path(&self) -> Option<String> {
        match self.source {
            Source::Collection => Some("$COLLECTION".to_owned()),
            Source::Node(id) => self.lib.as_ref().ok()?.sorting_path(id).ok(),
            Source::Recordings => self.lib.as_ref().ok()?.sorting_path(self.recordings?).ok(),
            Source::Loops => self.lib.as_ref().ok()?.sorting_path(self.loops?).ok(),
            Source::Folder(_)
            | Source::History(_)
            | Source::Set(_)
            | Source::External(..)
            | Source::Remote(..)
            | Source::Addon(_) => None,
        }
    }

    fn remember_sorting(&mut self) {
        let Some(path) = self.sorting_path() else {
            return;
        };
        let sorting: Vec<(u32, bool)> = self
            .sort
            .iter()
            .map_while(|&(c, ascending)| Some((c.attribute()?, !ascending)))
            .collect();
        let result = self.with_lib(|lib| lib.set_sorting(&path, &sorting));
        Self::report(result);
    }

    fn preparation(&mut self) -> Option<i64> {
        let existing = self
            .nodes
            .iter()
            .find(|n| n.parent.is_none() && n.kind == NodeKind::Playlist && n.name == PREPARATION)
            .map(|n| n.id);
        if existing.is_some() {
            return existing;
        }
        let id = self
            .library()?
            .create_node(None, NodeKind::Playlist, PREPARATION, None)
            .ok()?;
        self.refresh_changed(&[]);
        Some(id)
    }

    pub fn toggle_preparation(&mut self) {
        let Some(track) = self.selected().and_then(|id| self.resolve(id)) else {
            return;
        };
        let Some(prep) = self.preparation() else {
            return;
        };
        let Some(lib) = self.library() else { return };
        let result = match lib.node_tracks(prep) {
            Ok(tracks) => match tracks.iter().position(|&t| t == track) {
                Some(index) => lib.remove_from_playlist(prep, index),
                None => lib.add_to_playlist(prep, &[track]),
            },
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            crate::toast::error(e.to_string());
        }
        if self.source == Source::Node(prep) {
            self.recompute();
        }
    }

    pub fn show_preparation(&mut self) {
        if let Some(prep) = self.preparation() {
            self.show(Source::Node(prep));
        }
    }

    pub fn preview_selected(&mut self) -> Option<BrowserAction> {
        let id = self.selected()?;
        self.preview(id, Some(0.0))
    }

    /// A preview is loaded: its panel shows.
    pub fn previewing(&self) -> bool {
        self.preview.track().is_some()
    }

    pub fn unload_preview(&mut self) -> BrowserAction {
        BrowserAction::Preview(self.preview.unload())
    }

    pub fn seek_preview(&self, steps: f32) -> Option<BrowserAction> {
        let s = &self.preview_state;
        (s.loaded && s.duration_s > 0.0).then(|| {
            let at = (s.position_s / s.duration_s + f64::from(steps) * 0.01).clamp(0.0, 1.0);
            BrowserAction::Preview(vec![fades_engine::DeckCommand::Seek {
                seconds: at * s.duration_s,
            }])
        })
    }

    fn folder_lists(&self, folder: i64) -> Vec<i64> {
        let mut children: Vec<&Node> = self
            .nodes
            .iter()
            .filter(|n| n.parent == Some(folder))
            .collect();
        children.sort_by_key(|n| n.position);
        children
            .into_iter()
            .flat_map(|n| match n.kind {
                NodeKind::Folder => self.folder_lists(n.id),
                NodeKind::Playlist | NodeKind::Smartlist => vec![n.id],
            })
            .collect()
    }

    pub fn selected(&self) -> Option<i64> {
        self.selection
            .cursor()
            .and_then(|r| self.view.get(r).copied())
    }

    fn selected_rows(&self) -> Vec<(usize, i64)> {
        self.selection
            .rows()
            .filter_map(|r| Some((r, *self.view.get(r)?)))
            .collect()
    }

    pub(crate) fn with_lib_value<T>(
        &mut self,
        f: impl FnOnce(&mut Library) -> fades_library::Result<T>,
    ) -> fades_library::Result<T> {
        match &mut self.lib {
            Ok(lib) => f(lib),
            Err(e) => Err(fades_library::Error::Invalid(e.clone())),
        }
    }

    /// The selected tracks as the right-click panel acts on them: a shared
    /// row stands for this library's copy of its track when there is one.
    fn acting_selection(&self) -> Vec<i64> {
        self.selected_rows()
            .into_iter()
            .map(|(_, id)| self.menu_track(id))
            .collect()
    }

    fn resolve_selection(&mut self) -> Vec<i64> {
        let ids = self.acting_selection();
        ids.into_iter().filter_map(|id| self.resolve(id)).collect()
    }

    fn selected_entries(&self) -> Vec<usize> {
        self.selection
            .rows()
            .filter_map(|r| self.view_source.get(r).copied())
            .collect()
    }

    fn with_lib(
        &mut self,
        f: impl FnOnce(&mut Library) -> fades_library::Result<()>,
    ) -> fades_library::Result<()> {
        self.lib.as_mut().map_or(Ok(()), f)
    }

    fn report(result: fades_library::Result<()>) {
        if let Err(e) = result {
            crate::toast::error(e.to_string());
        }
    }

    pub fn take_message(&mut self) -> Option<String> {
        self.message.take()
    }
}

#[cfg(test)]
mod column_width_tests;
#[cfg(test)]
mod dupes_tests;
#[cfg(test)]
mod guest_collection_tests;
#[cfg(test)]
mod list_ui_tests;
#[cfg(test)]
mod recall_tests;
#[cfg(test)]
mod refresh_cost;
#[cfg(test)]
mod sets_page_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod track_list_tests;
#[cfg(test)]
mod trash_tests;
