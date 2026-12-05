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
use crate::track_edit::TrackEdit;
use crate::{theme, widgets};

mod analysis;
pub(crate) mod auto_button;
mod automatic_cues;
pub use analysis::AnalysedGrid;
mod dialogs;
mod drives;
mod external;
#[cfg(not(target_os = "macos"))]
pub(crate) use external::LIBRARY_XML_HINT;
pub use external::{Outside, music_source};
mod editor_page;
mod file_hash;
mod files;
mod follow;
pub(crate) use files::reveal;
mod guests;
pub use guests::GuestLoad;
mod inline;
mod matches;
mod rating_popup;
mod rescan;
mod retag;
mod retag_fill;
mod retag_page;
mod retag_review;
mod section_cues;
mod stats_page;
mod stems;
mod table;
mod tags;
mod toolbar;
pub(crate) mod tools;
mod track_menu;
mod track_menu_view;
mod tree;
mod walk;
pub use tree::TreeNode;

pub use files::library_path;
use table::drag_preview;

pub fn free_deck(deck_count: usize, playing: [bool; 4]) -> usize {
    (0..deck_count.min(4)).find(|&d| !playing[d]).unwrap_or(0)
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetDrag(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeDrag(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceDrag(pub Source);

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
    ImportSet,
    FoldersChanged(Vec<PathBuf>),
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
    /// The Track Editor opens with this track (its row's menu).
    EditInTrackEditor(i64),
    /// The Track Editor opens with the track of this deck (its cover
    /// dropped on the editor).
    EditDeckInTrackEditor(usize),
}

/// Which optional parts of the browser show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panes {
    pub favorites: bool,
    pub status_bar: bool,
    pub preview_player: bool,
}

impl Default for Panes {
    fn default() -> Self {
        Self {
            favorites: true,
            status_bar: true,
            preview_player: true,
        }
    }
}

/// Height of the line under the track list.
const STATUS_BAR: f32 = 22.0;

#[allow(clippy::struct_excessive_bools)]
pub struct Browser {
    lib: Result<Library, String>,
    rows: Vec<TrackRow>,
    index: HashMap<i64, usize>,
    nodes: Vec<Node>,
    recordings: Option<i64>,
    loops: Option<i64>,
    hidden_nodes: Vec<TreeNode>,
    source: Source,
    folders: Vec<PathBuf>,
    histories: Vec<fades_library::HistorySession>,
    current_history: Option<i64>,
    played: HashSet<i64>,
    history_positions: Vec<(i64, i64)>,
    external: Vec<TrackRow>,
    external_origin: Vec<Option<usize>>,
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
    tree_actions: Vec<BrowserAction>,
    search: String,
    search_error: Option<String>,
    search_history: Vec<String>,
    view: Vec<i64>,
    view_source: Vec<usize>,
    sort: Sorting,
    pub columns: ColumnLayout,
    pub favorites: Vec<String>,
    pub panes: Panes,
    /// The add-on page shown in place of the track list, if any.
    addon_page: Option<crate::addon::PageKey>,
    /// Where that page goes this frame, kept by `ui` for the app to draw in.
    addon_rect: Option<egui::Rect>,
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
    rescan: crate::rescan_queue::RescanQueue,
    deletion: Option<files::Deletion>,
    analysis_dialog: Option<(Vec<i64>, Parts)>,
    stem_jobs: crate::stem_jobs::StemJobs,
    /// Stem hashes of track files being worked out off the UI thread.
    file_hashes: file_hash::FileHashes,
    section_jobs: crate::section_cues::SectionJobs,
    /// Tracks whose automatic cues changed since the app last asked.
    automatic_changed: Vec<i64>,
    pub(crate) auto_button: auto_button::AutoButton,
    /// Measures for matching, taken in the background.
    measures: crate::measure_queue::MeasureQueue,
    /// How many tracks the collection had when measures were last asked.
    measures_rows: usize,
    pub(crate) tools: tools::BrowserTools,
    pub(crate) retag: retag::Retag,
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
    generated: std::cell::RefCell<HashMap<i64, Option<PathBuf>>>,
    stem_model_ask: Option<i64>,
    analysis_range: fades_analysis::BpmRange,
    analyze_imports: bool,
    /// Fill empty hotcue slots with section cues after each analysis.
    fill_hotcues: bool,
    tag_writer: TagWriter,
    ctx: Option<egui::Context>,
    keys: KeyView,
    editing: Option<TrackEdit>,
    found_in: Option<(i64, Vec<i64>)>,
    preview: Preview,
    preview_state: fades_engine::DeckState,
    loaded: Vec<i64>,
    sets: Vec<fades_library::SampleSetRow>,
    sample_decks: [bool; 4],
    deleting: Option<(Vec<i64>, bool)>,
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
        let lib = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(|e| e.to_string())
            .and_then(|()| Library::open(&path).map_err(|e| e.to_string()));
        if let Err(e) = &lib {
            crate::toast::error(format!(
                "Cannot open the library at {}: {e}",
                path.display()
            ));
        }
        let mut browser = Self::with_library(lib);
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

    fn with_library(lib: Result<Library, String>) -> Self {
        let mut browser = Self {
            lib,
            rows: Vec::new(),
            index: HashMap::new(),
            nodes: Vec::new(),
            recordings: None,
            loops: None,
            hidden_nodes: Vec::new(),
            source: Source::Collection,
            folders: Vec::new(),
            histories: Vec::new(),
            current_history: None,
            sets: Vec::new(),
            sample_decks: [false; 4],
            history_positions: Vec::new(),
            played: HashSet::new(),
            external: Vec::new(),
            external_origin: Vec::new(),
            library_xml: None,
            music: None,
            programs: Vec::new(),
            by_path: HashMap::new(),
            subdirs: HashMap::new(),
            folds: HashMap::new(),
            toggled: None,
            tree_cursor: None,
            tree_actions: Vec::new(),
            search: String::new(),
            search_error: None,
            search_history: Vec::new(),
            view: Vec::new(),
            view_source: Vec::new(),
            sort: Sorting::new(),
            columns: ColumnLayout::default(),
            favorites: crate::favorites::defaults(),
            panes: Panes::default(),
            addon_page: None,
            addon_rect: None,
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
            ask: None,
            loaded: Vec::new(),
            keys: KeyView::default(),
            editing: None,
            found_in: None,
            preview: Preview::default(),
            preview_state: fades_engine::DeckState::default(),
            analysis: AnalysisQueue::default(),
            activity: crate::activity::Activity::default(),
            rescan: crate::rescan_queue::RescanQueue::default(),
            deletion: None,
            analysis_dialog: None,
            stem_jobs: crate::stem_jobs::StemJobs::new(crate::prefs::stem_model_path()),
            file_hashes: file_hash::FileHashes::default(),
            section_jobs: crate::section_cues::SectionJobs::default(),
            automatic_changed: Vec::new(),
            auto_button: auto_button::AutoButton::default(),
            measures: crate::measure_queue::MeasureQueue::default(),
            measures_rows: 0,
            tools: tools::BrowserTools::default(),
            retag: retag::Retag::default(),
            sounds: HashMap::new(),
            master: None,
            follows_master: false,
            master_followed: None,
            features: crate::features::Features::default(),
            stem_dirs: crate::stems::StemDirs::own_only(),
            generated: std::cell::RefCell::default(),
            stem_model_ask: None,
            analysis_range: fades_analysis::BpmRange::AUTOMATIC,
            analyze_imports: false,
            fill_hotcues: true,
            tag_writer: TagWriter::default(),
            ctx: None,
            selection: Selection::default(),
            scroll_to_selected: false,
            scroll_to_top: false,
            message: None,
            dialog: crate::dialog::Then::new("browser"),
            undo_notes: Vec::new(),
        };
        browser.refresh();
        browser.show(Source::Collection);
        browser
    }

    pub fn library(&mut self) -> Option<&mut Library> {
        self.lib.as_mut().ok()
    }

    pub fn refresh(&mut self) {
        self.cue_marks.borrow_mut().clear();
        let Ok(lib) = &mut self.lib else { return };
        self.recordings = lib.recordings_list().ok();
        self.loops = lib.loops_list().ok();
        self.sounds = lib.sounds(fades_separate::embed::MODEL).unwrap_or_default();
        self.suggestions.matching.forget_measures();
        match (lib.tracks(), lib.nodes(), lib.history_sessions()) {
            (Ok(rows), Ok(nodes), Ok(histories)) => {
                self.index = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
                self.by_path = rows.iter().map(|r| (r.path.clone(), r.id)).collect();
                self.rows = rows;
                self.nodes = fades_library::playlists::visible(&nodes);
                self.histories = histories;
                let gone = match &self.source {
                    Source::Node(id) => !self.nodes.iter().any(|n| n.id == *id),
                    Source::History(id) => !self.histories.iter().any(|h| h.id == *id),
                    _ => false,
                };
                if gone {
                    self.source = Source::Collection;
                }
            }
            (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => crate::toast::error(e.to_string()),
        }
        self.scan.generation += 1;
        self.watch_drives();
        self.refresh_sets();
        self.recompute();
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
        self.refresh_track(track);
        self.refresh_played_lists();
    }

    fn reset_played(&mut self, tracks: &[i64]) {
        for t in tracks {
            self.played.remove(t);
        }
        self.refresh_played_lists();
    }

    fn refresh_played_lists(&mut self) {
        if matches!(self.source, Source::Node(_)) {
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
            self.lib.as_mut().ok()?.add_file(&path).ok()?
        };
        let (mut ids, mut cursor) = self.remember_selection();
        for i in ids.iter_mut().chain(cursor.iter_mut()) {
            if *i == id {
                *i = new_id;
            }
        }
        self.refresh();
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
        self.follows_master = false;
        let source: Vec<i64> = if self.matching() {
            self.suggestions.matching.list()
        } else {
            match self.source.clone() {
                Source::Folder(dir) => self.list_folder(&dir),
                Source::External(kind, at) => self.list_external(kind, &at),
                Source::Collection => self.rows.iter().map(|r| r.id).collect(),
                Source::Node(node) => {
                    let cx = fades_library::smart::Context {
                        played: Some(&self.played),
                        master: self.master,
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
                            .flat_map(|list| lib.node_tracks_in(list, &cx).unwrap_or_default())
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
                let cx = fades_library::smart::Context {
                    played: Some(&self.played),
                    master: self.master,
                    ..fades_library::smart::Context::default()
                };
                order.retain(|&i| {
                    self.row(source[i])
                        .is_some_and(|t| query.matches_in(t, &cx))
                });
            }
            Err(e) => {
                self.search_error = Some(e.message);
                order.clear();
            }
        }
        if !self.sort.is_empty() {
            let (rows, index, external) = (&self.rows, &self.index, &self.external);
            let get = |id: i64| {
                if id < 0 {
                    &external[(-id - 1) as usize]
                } else {
                    &rows[index[&id]]
                }
            };
            let shown = self.suggestions.matching.shown();
            order.sort_by(|&a, &b| {
                let (a, b) = (source[a], source[b]);
                crate::matching::compare(&self.sort, shown, (a, get(a)), (b, get(b)))
            });
        }
        self.view = order.iter().map(|&i| source[i]).collect();
        self.view_source = order;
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
        self.collect_tag_writes();
        self.continue_folder_import();
        if self.scan.import.is_some() {
            ui.ctx().request_repaint();
        }
        let loaded = self.preview.poll();
        if !loaded.is_empty() {
            actions.push(BrowserAction::Preview(loaded));
        }
        if let Some(title) = self.preview.take_failure() {
            crate::toast::error(format!(
                "This file cannot be played: {title}. It may be missing, damaged or in a format the app cannot read."
            ));
        }
        self.keyboard(ui, deck_count, playing, &mut actions);
        self.addon_rect = None;
        self.editor_page.rect = None;
        self.settle_stats_page();
        ui.horizontal_top(|ui| {
            self.left_pane(ui);
            widgets::divider(ui, ui.available_height());
            if self.addon_page.is_some() {
                // The add-on page takes the whole right pane; the app draws
                // it there once the browser is done.
                let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
                self.addon_rect = Some(rect);
                return;
            }
            if self.editor_page.open {
                // The Track Editor takes the right pane too; the app draws
                // it there.
                let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
                self.editor_page.rect = Some(rect);
                return;
            }
            if self.retag.page {
                let size = ui.available_size();
                ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                    self.tagging_page(ui);
                });
                return;
            }
            ui.vertical(|ui| {
                if self.panes.favorites {
                    self.favorites_bar(ui);
                }
                if self.panes.preview_player {
                    let state = self.preview_state;
                    let commands = self.preview.ui(ui, &state);
                    if !commands.is_empty() {
                        actions.push(BrowserAction::Preview(commands));
                    }
                }
                let status = if self.panes.status_bar {
                    STATUS_BAR
                } else {
                    0.0
                };
                let list = egui::vec2(ui.available_width(), ui.available_height() - status);
                ui.allocate_ui_with_layout(list, Layout::top_down(Align::Min), |ui| {
                    if self.matching() {
                        self.update_matches();
                        self.matches_bar(ui);
                    }
                    if self.stats_page_open() {
                        // Next's Stats in place of the list, under the bar.
                        self.suggestions.matching.stats_page(ui);
                    } else {
                        ScrollArea::horizontal().id_salt("columns").show(ui, |ui| {
                            self.table(ui, deck_count, &mut actions);
                        });
                    }
                });
                if self.panes.status_bar {
                    self.status_bar(ui);
                }
            });
        });
        drag_preview(ui.ctx(), self.dragged_list(ui.ctx()));
        self.columns_popup(ui.ctx());
        self.show_rating_popup(ui.ctx());
        self.rename_dialog(ui.ctx());
        self.folder_playlist_dialog(ui.ctx());
        self.smartlist_dialog(ui.ctx());
        self.consistency_dialog(ui.ctx());
        self.delete_dialog(ui.ctx());
        self.ask_dialog(ui.ctx());
        self.analysis_options_dialog(ui.ctx());
        self.stem_model_dialog(ui.ctx());
        self.edit_dialog(ui.ctx());
        self.found_in_dialog(ui.ctx());
        self.retag_windows(ui.ctx());
        actions.append(&mut self.tree_actions);
        self.mark_match_loads(&mut actions);
        actions
    }

    /// The search box over the library tree.
    fn left_pane(&mut self, ui: &mut Ui) {
        ui.allocate_ui_with_layout(
            egui::vec2(210.0, ui.available_height()),
            Layout::top_down(Align::Min),
            |ui| {
                self.search_box(ui);
                ui.add_space(4.0);
                widgets::caption(ui, "LIBRARY");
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
        if ui.ctx().text_edit_focused() || self.view.is_empty() {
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
            let deck = free_deck(deck_count, playing);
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
            None => "the track list".to_owned(),
        }
    }

    fn show(&mut self, source: Source) {
        self.addon_page = None;
        self.close_editor_page();
        self.retag.page = false;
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
            Source::Folder(_) | Source::History(_) | Source::Set(_) | Source::External(..) => None,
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
        self.refresh();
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

    pub fn step_favorite(&mut self, step: i32) {
        use crate::favorites::{SLOTS, step as next};
        self.favorites.resize(SLOTS, String::new());
        let targets: Vec<Option<Source>> = (0..SLOTS)
            .map(|slot| self.favorite_source(&self.favorites[slot]))
            .collect();
        let shown = targets
            .iter()
            .position(|t| t.as_ref() == Some(&self.source));
        let filled: Vec<bool> = targets.iter().map(Option::is_some).collect();
        if let Some(slot) = next(shown, step, &filled) {
            let slot = self.favorites[slot].clone();
            self.show_favorite(&slot);
        }
    }

    /// Shows the favourite in `slot`, when that slot holds one.
    pub fn show_favorite_slot(&mut self, slot: usize) {
        if let Some(favorite) = self.favorites.get(slot).filter(|f| !f.is_empty()).cloned() {
            self.show_favorite(&favorite);
        }
    }

    fn favorite(&self, slot: &str) -> Option<crate::favorites::Target> {
        use crate::favorites::{Target, resolve};
        let target = resolve(&self.nodes, slot)?;
        let exists = match &target {
            Target::Archive(id) => self.histories.iter().any(|h| h.id == *id),
            Target::Set(id) => self.sets.iter().any(|s| s.id == *id),
            Target::External { library, .. } => self.outside_by_key(library).is_some(),
            _ => true,
        };
        exists.then_some(target)
    }

    pub(super) fn favorite_source(&self, slot: &str) -> Option<Source> {
        use crate::favorites::Target;
        Some(match self.favorite(slot)? {
            Target::Collection | Target::Search(_) => Source::Collection,
            Target::History => Source::History(self.current_history?),
            Target::Recordings => Source::Recordings,
            Target::Loops => Source::Loops,
            Target::Node(id) => Source::Node(id),
            Target::Archive(id) => Source::History(id),
            Target::Set(id) => Source::Set(id),
            Target::Folder(dir) => Source::Folder(dir),
            Target::External { library, at, .. } => {
                Source::External(self.outside_by_key(&library)?, at)
            }
        })
    }

    pub(super) fn favorite_slot(&self, source: &Source) -> Option<String> {
        use crate::favorites::{Target, encode};
        let target = match source {
            Source::Collection => Target::Collection,
            Source::History(id) if Some(*id) == self.current_history => Target::History,
            Source::History(id) => Target::Archive(*id),
            Source::Recordings => Target::Recordings,
            Source::Loops => Target::Loops,
            Source::Node(id) => Target::Node(*id),
            Source::Set(id) => Target::Set(*id),
            Source::Folder(dir) => Target::Folder(dir.clone()),
            Source::External(kind, at) => Target::External {
                library: self.outside_key(*kind)?,
                at: at.clone(),
                name: self.outside_name(*kind, at)?,
            },
        };
        encode(&self.nodes, &target)
    }

    pub(super) fn favorite_label(&self, slot: &str) -> String {
        use crate::favorites::Target;
        let Some(target) = self.favorite(slot) else {
            return String::new();
        };
        match target {
            Target::Collection => "Collection".to_owned(),
            Target::History => "History".to_owned(),
            Target::Recordings => "Audio Recordings".to_owned(),
            Target::Loops => "Loops".to_owned(),
            Target::Node(id) => self
                .nodes
                .iter()
                .find(|n| n.id == id)
                .map_or_else(String::new, |n| n.name.clone()),
            Target::Archive(id) => self
                .histories
                .iter()
                .find(|h| h.id == id)
                .map_or_else(String::new, |h| h.name.clone()),
            Target::Set(id) => self
                .sets
                .iter()
                .find(|s| s.id == id)
                .map_or_else(String::new, |s| s.set.title.clone()),
            Target::Folder(dir) => dir.file_name().map_or_else(
                || dir.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            Target::Search(text) => format!("🔍 {text}"),
            Target::External { name, .. } => name,
        }
    }

    /// Whether the list shown is the favorite's: its list, and for a kept
    /// search also that search.
    pub(super) fn favorite_shown(&self, slot: &str) -> bool {
        use crate::favorites::Target;
        let search_ok = match self.favorite(slot) {
            Some(Target::Search(text)) => self.search.trim() == text,
            Some(Target::Collection) => self.search.trim().is_empty(),
            _ => true,
        };
        search_ok && self.favorite_source(slot).as_ref() == Some(&self.source)
    }

    pub(super) fn show_favorite(&mut self, slot: &str) {
        if let Some(crate::favorites::Target::Search(text)) = self.favorite(slot) {
            self.search = text;
            self.show(Source::Collection);
            return;
        }
        match self.favorite_source(slot) {
            Some(Source::External(kind, at)) => self.open_outside(kind, at),
            Some(source) => self.show(source),
            None => {}
        }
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

    fn resolve_selection(&mut self) -> Vec<i64> {
        let ids: Vec<i64> = self.selected_rows().into_iter().map(|(_, id)| id).collect();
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
mod list_ui_tests;
#[cfg(test)]
mod tests;
