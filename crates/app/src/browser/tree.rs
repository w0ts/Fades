use std::path::Path;

use eframe::egui::{self, RichText, Ui};
use fades_library::{Node, NodeKind};

use crate::i18n::tr;
use crate::modal::Ask;
use crate::smartlist_editor::{self, SmartlistEditor};
use crate::toolkit::popup::{self, Answer as PopupAnswer, Popup};
use crate::{theme, widgets};

use super::dialogs::BrowserAsk;
use super::files::subfolders;
use super::walk::{Fold, Group};
use super::{Browser, BrowserAction, NodeDrag, SetDrag, Source, SourceDrag, TrackDrag};

const DECK_NAMES: [&str; 4] = ["A", "B", "C", "D"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TreeNode {
    Music,
    SampleSets,
    Recordings,
    Loops,
    History,
    Archive,
    DjSoftware,
    Folders,
    Tagging,
    TrackEditor,
}

impl TreeNode {
    pub const ALL: [Self; 10] = [
        Self::Music,
        Self::SampleSets,
        Self::Recordings,
        Self::Loops,
        Self::History,
        Self::Archive,
        Self::DjSoftware,
        Self::Folders,
        Self::Tagging,
        Self::TrackEditor,
    ];

    /// A saved list of nodes, read name by name: a name this version does
    /// not know (written by a later one) is skipped, the rest are kept.
    pub fn read_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Self>, D::Error> {
        use serde::Deserialize;
        let names = Vec::<serde_json::Value>::deserialize(d)?;
        Ok(names
            .into_iter()
            .filter_map(|n| serde_json::from_value(n).ok())
            .collect())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Music => "Music",
            Self::SampleSets => "All Sample Sets",
            Self::Recordings => "Audio Recordings",
            Self::Loops => "Loops",
            Self::History => "History",
            Self::Archive => "Archive",
            Self::DjSoftware => "DJ Software",
            Self::Folders => "Folders",
            Self::Tagging => "Tagging",
            Self::TrackEditor => "Track Editor",
        }
    }

    pub fn of(source: &Source) -> Option<Self> {
        Some(match source {
            Source::External(super::Outside::Music, _) => Self::Music,
            Source::External(super::Outside::Program(_), _) => Self::DjSoftware,
            Source::Set(_) => Self::SampleSets,
            Source::Recordings => Self::Recordings,
            Source::Loops => Self::Loops,
            Source::History(_) => Self::History,
            Source::Folder(_) => Self::Folders,
            _ => return None,
        })
    }
}

/// Outlines the group header the tree encoder is on.
fn mark_cursor(ui: &Ui, rect: egui::Rect) {
    let t = theme::get(ui.ctx());
    ui.painter().rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, t.accent),
        egui::StrokeKind::Inside,
    );
}

pub(super) fn set_label(set: &fades_formats::nml::SampleSet) -> String {
    format!("{} ({})", set.title, set.entry_count())
}

impl Browser {
    pub(super) fn shown(&self, node: TreeNode) -> bool {
        !self.hidden_nodes.contains(&node)
    }

    pub fn set_hidden_nodes(&mut self, hidden: &[TreeNode]) {
        if self.hidden_nodes == hidden {
            return;
        }
        self.hidden_nodes = hidden.to_vec();
        if !self.shown(TreeNode::Tagging) {
            self.retag.page = false;
        }
        if !self.shown(TreeNode::TrackEditor) {
            self.close_editor_page();
        }
        let archived =
            matches!(self.source, Source::History(id) if Some(id) != self.current_history);
        if TreeNode::of(&self.source).is_some_and(|n| !self.shown(n))
            || (archived && !self.shown(TreeNode::Archive))
        {
            self.show(Source::Collection);
        }
    }

    fn fixed_nodes(&mut self, ui: &mut Ui) {
        if self.shown(TreeNode::Music) {
            self.music_tree(ui);
        }
        if self.shown(TreeNode::SampleSets) {
            self.sets_node(ui);
        }
        if self.shown(TreeNode::Recordings) {
            self.recordings_node(ui);
        }
        if self.shown(TreeNode::Loops) {
            self.loops_node(ui);
        }
        if self.shown(TreeNode::History) {
            self.history_tree(ui);
        }
    }

    /// The collection is the one item selected only while the suggestions
    /// list is closed.
    fn collection_selected(&self) -> bool {
        self.source == Source::Collection && !self.suggestions.open
    }

    /// The Tagging page's entry, at the head of the pages near the end of
    /// the pane: a click shows the page in place of the track list.
    fn tagging_entry(&mut self, ui: &mut Ui) {
        let running = self.retag.job.is_some();
        let label = if running {
            format!("{} •", tr("Tagging"))
        } else {
            tr("Tagging").to_owned()
        };
        let mark = Some(crate::widgets::Mark::Icon(crate::toolkit::Icon::Tag));
        let entry = crate::widgets::tree_item_mark(ui, self.retag.page, mark, running, label)
            .on_hover_text(tr(
                "Look tracks up on Discogs and Spotify, review the doubtful matches and fill the empty fields",
            ));
        if entry.clicked() {
            self.open_tagging_page();
        }
    }

    /// The pages near the end of the pane: Tagging, one entry per add-on
    /// page, then the Track Editor. Each shows its page in place of the
    /// track list.
    fn page_entries(&mut self, ui: &mut Ui) {
        let tagging = self.shown(TreeNode::Tagging);
        let pages = crate::addon::pages();
        if tagging || !pages.is_empty() || self.shown(TreeNode::TrackEditor) {
            ui.add_space(8.0);
        }
        if tagging {
            self.tagging_entry(ui);
        }
        self.addon_entries(ui, pages);
        self.editor_entry(ui);
    }

    /// The add-ons' pages, one entry each: a click shows the page in place
    /// of the track list.
    fn addon_entries(
        &mut self,
        ui: &mut Ui,
        pages: Vec<(crate::addon::PageKey, crate::addon::Page)>,
    ) {
        for (key, page) in pages {
            let label = if page.busy {
                format!("{} •", page.title)
            } else {
                page.title.clone()
            };
            let open = self.addon_page.as_ref() == Some(&key);
            let mark = match &page.picture {
                Some(picture) => Some(crate::widgets::Mark::Picture(picture)),
                None => page.icon.map(crate::widgets::Mark::Icon),
            };
            let entry = crate::widgets::tree_item_mark(ui, open, mark, page.running, label)
                .on_hover_text(&page.hint);
            if entry.clicked() {
                self.suggestions.open = false;
                self.retag.page = false;
                self.close_editor_page();
                self.addon_page = Some(key);
            }
        }
    }

    /// The whole collection, right under Next.
    fn collection_entry(&mut self, ui: &mut Ui) {
        let collection =
            crate::widgets::tree_item(ui, self.collection_selected(), tr("◉  Collection"))
                .interact(egui::Sense::drag());
        collection.dnd_set_drag_payload(SourceDrag(Source::Collection));
        if collection.clicked() {
            self.show(Source::Collection);
        }
        collection.context_menu(|ui| self.node_menu(ui, None));
    }

    pub(super) fn tree(&mut self, ui: &mut Ui) {
        // Marks the pane's span for the entries' bars.
        crate::widgets::tree_pane(
            ui,
            self.addon_page.is_none() && !self.retag.page && !self.editor_page_open(),
        );
        self.suggest_node(ui);
        self.collection_entry(ui);
        self.fixed_nodes(ui);
        ui.add_space(8.0);
        let mut playlists = true;
        ui.horizontal(|ui| {
            let (open, root) = widgets::fold_caption(ui, "playlists", "PLAYLISTS");
            playlists = open;
            if let Some(drag) = root.dnd_release_payload::<NodeDrag>() {
                self.move_node(drag.0, None);
            }
            theme::accent_hover(ui, |ui| {
                let plus = egui::Button::new("+").frame(false);
                egui::containers::menu::MenuButton::from_button(plus)
                    .ui(ui, |ui| {
                        if ui.button(tr("New playlist")).clicked() {
                            self.new_playlist(None, NodeKind::Playlist, "New Playlist");
                            ui.close();
                        }
                        if ui.button(tr("New folder")).clicked() {
                            self.new_playlist(None, NodeKind::Folder, "New Folder");
                            ui.close();
                        }
                        if ui.button(tr("New smartlist")).clicked() {
                            self.new_smartlist(None);
                            ui.close();
                        }
                    })
                    .0
                    .on_hover_text(tr("New playlist, folder or smartlist"));
            });
        });
        if playlists {
            self.subtree(ui, None);
        }
        if self.shown(TreeNode::Folders) {
            ui.add_space(8.0);
            self.folders_section(ui);
        }
        self.guests_tree(ui);
        if self.shown(TreeNode::DjSoftware) {
            self.programs_tree(ui);
        }
        self.library_xml_tree(ui);
        self.page_entries(ui);
    }

    /// FOLDERS: the folders of the computer added to the pane, folding
    /// like PLAYLISTS.
    fn folders_section(&mut self, ui: &mut Ui) {
        let mut folders = true;
        ui.horizontal(|ui| {
            let (open, _) = widgets::fold_caption(ui, "folders", "FOLDERS");
            folders = open;
            let add = theme::accent_hover(ui, |ui| {
                ui.add(egui::Button::new("+").frame(false))
                    .on_hover_text(tr("Add a folder of your computer"))
            });
            if add.clicked() {
                self.dialog.open(
                    || rfd::FileDialog::new().pick_folders(),
                    |b: &mut Self, dirs| {
                        for dir in dirs {
                            if let Some(action) = b.add_folder(dir) {
                                b.tree_actions.push(action);
                            }
                        }
                    },
                );
            }
        });
        if !folders {
            return;
        }
        if self.folders.is_empty() {
            ui.label(
                RichText::new(tr("Add a folder to browse its files."))
                    .weak()
                    .size(11.0),
            );
        }
        let mut remove = None;
        for root in self.folders.clone() {
            let name = root.file_name().map_or_else(
                || root.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let response = self.folder_node(ui, &root, &name);
            response.context_menu(|ui| {
                self.folder_menu(ui, &root);
                ui.menu_button(tr("Scan"), |ui| {
                    for (label, quick) in [("Full Rescan", false), ("Quick Scan", true)] {
                        if ui.button(tr(label)).clicked() {
                            self.subdirs.clear();
                            self.recompute();
                            let tracks = self.folder_tracks(&root);
                            self.ask_rescan(tracks, quick);
                            ui.close();
                        }
                    }
                });
                if ui.button(tr("Remove from list")).clicked() {
                    remove = Some(root.clone());
                    ui.close();
                }
            });
            response.on_hover_text(root.display().to_string());
        }
        if let Some(root) = remove {
            self.folders.retain(|f| *f != root);
            if matches!(&self.source, Source::Folder(f) if f.starts_with(&root)) {
                self.show(Source::Collection);
            }
            self.tree_actions
                .push(BrowserAction::FoldersChanged(self.folders.clone()));
        }
    }

    fn sets_node(&mut self, ui: &mut Ui) {
        let rows: Vec<(i64, String)> = self
            .sets
            .iter()
            .map(|s| (s.id, set_label(&s.set)))
            .collect();
        let title = tr("All Sample Sets");
        let header = self.group(ui, title, "sample-sets", Group::SampleSets, |b, ui| {
            if rows.is_empty() {
                ui.label(RichText::new(tr("No Sample Sets in the collection")).weak());
            }
            for (id, label) in rows {
                let response = crate::widgets::tree_item(ui, b.source == Source::Set(id), &label)
                    .interact(egui::Sense::drag());
                response.dnd_set_drag_payload(SetDrag(id));
                if response.clicked() {
                    b.open_set(id);
                }
                response.context_menu(|ui| b.set_menu(ui, id));
            }
        });
        header.context_menu(|ui| {
            if ui.button(tr("Import Sample Set…")).clicked() {
                self.tree_actions.push(BrowserAction::ImportSet);
                ui.close();
            }
        });
    }

    fn set_menu(&mut self, ui: &mut Ui, id: i64) {
        for deck in 0..self.sample_decks.len() {
            if ui
                .add_enabled(
                    self.sample_decks[deck],
                    egui::Button::new(format!("{} {}", tr("Load into Deck"), DECK_NAMES[deck])),
                )
                .clicked()
            {
                self.tree_actions
                    .push(BrowserAction::LoadSet { deck, set: id });
                ui.close();
            }
        }
        if ui.button(tr("Export Sample Set…")).clicked() {
            self.tree_actions.push(BrowserAction::ExportSet(id));
            ui.close();
        }
        if ui.button(tr("Delete")).clicked() {
            ui.close();
            self.ask = Some(Ask::destructive(
                "Delete",
                "Delete the selected sample sets?",
                "Delete",
                BrowserAsk::DeleteSets(vec![id]),
            ));
        }
    }

    fn recordings_node(&mut self, ui: &mut Ui) {
        let response = crate::widgets::tree_item(
            ui,
            self.source == Source::Recordings,
            tr("⏺ Audio Recordings"),
        )
        .interact(egui::Sense::drag());
        response.dnd_set_drag_payload(SourceDrag(Source::Recordings));
        if response.clicked() {
            self.show(Source::Recordings);
        }
        response.context_menu(|ui| {
            if ui.button(tr("Analyze")).clicked() {
                let tracks = self.recorded_tracks();
                self.ask_analyse(tracks);
                ui.close();
            }
        });
    }

    /// Opens or closes the suggestions beside the list.
    fn suggest_node(&mut self, ui: &mut Ui) {
        let suggest = crate::widgets::tree_item(ui, self.suggestions.open, tr("✨  Next"))
            .on_hover_text(tr("Tracks that mix well after the one on the master deck"));
        if suggest.clicked() {
            self.retag.page = false;
            self.close_editor_page();
            self.toggle_matching();
        }
    }

    fn loops_node(&mut self, ui: &mut Ui) {
        let response = crate::widgets::tree_item(ui, self.source == Source::Loops, tr("🔁 Loops"))
            .interact(egui::Sense::drag());
        response.dnd_set_drag_payload(SourceDrag(Source::Loops));
        if response.clicked() {
            self.show(Source::Loops);
        }
        if let Some(from) = response.dnd_release_payload::<crate::sample_view::LoopDrag>() {
            self.tree_actions.push(BrowserAction::SaveLoop(*from));
        }
        if response
            .dnd_hover_payload::<crate::sample_view::LoopDrag>()
            .is_some()
        {
            let accent = theme::get(ui.ctx()).accent;
            ui.painter().rect_stroke(
                response.rect,
                2.0,
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Inside,
            );
        }
        response.context_menu(|ui| {
            if ui.button(tr("Analyze")).clicked() {
                let tracks = self.loop_tracks();
                self.ask_analyse(tracks);
                ui.close();
            }
        });
    }

    pub(crate) fn loop_tracks(&self) -> Vec<i64> {
        self.loops
            .and_then(|list| self.lib.as_ref().ok()?.node_tracks(list).ok())
            .unwrap_or_default()
    }

    pub(crate) fn recorded_tracks(&self) -> Vec<i64> {
        self.recordings
            .and_then(|list| self.lib.as_ref().ok()?.node_tracks(list).ok())
            .unwrap_or_default()
    }

    pub(super) fn history_tree(&mut self, ui: &mut Ui) {
        let current = self.current_history;
        let label = crate::widgets::tree_item(
            ui,
            current.is_some_and(|c| self.source == Source::History(c)),
            "🕘 History",
        )
        .interact(egui::Sense::drag());
        if self.tree_cursor_on(Group::History) {
            mark_cursor(ui, label.rect);
        }
        if let Some(c) = current {
            label.dnd_set_drag_payload(SourceDrag(Source::History(c)));
        }
        if label.clicked() {
            match current {
                Some(c) => self.show(Source::History(c)),
                None => self.message = Some("Nothing played yet in this session.".to_owned()),
            }
        }
        label.context_menu(|ui| {
            if let Some(c) = current
                && ui.button(tr("Export history…")).clicked()
            {
                ui.close();
                let name = self
                    .histories
                    .iter()
                    .find(|h| h.id == c)
                    .map_or_else(|| "history".to_owned(), |h| h.name.clone());
                self.export_history(c, &name);
            }
            if ui
                .button(tr("Import history files…"))
                .on_hover_text(tr(
                    "Fades history files, or NML ones of another DJ application (only read)",
                ))
                .clicked()
            {
                ui.close();
                self.import_histories();
            }
        });
        let archived: Vec<fades_library::HistorySession> = self
            .histories
            .iter()
            .rev()
            .filter(|h| Some(h.id) != current)
            .cloned()
            .collect();
        if archived.is_empty() || !self.shown(TreeNode::Archive) {
            return;
        }
        let title = tr("Archive");
        self.group(ui, title, "history-archive", Group::Archive, |b, ui| {
            for h in archived {
                let response = crate::widgets::tree_item(
                    ui,
                    b.source == Source::History(h.id),
                    format!("🕘 {}", h.name),
                )
                .interact(egui::Sense::drag());
                response.dnd_set_drag_payload(SourceDrag(Source::History(h.id)));
                if response.clicked() {
                    b.show(Source::History(h.id));
                }
                response.context_menu(|ui| {
                    if ui.button(tr("Export history…")).clicked() {
                        ui.close();
                        b.export_history(h.id, &h.name);
                    }
                    if ui.button(tr("Delete archive")).clicked() {
                        let result = b
                            .library()
                            .map_or(Ok(()), |lib| lib.delete_history_session(h.id));
                        Self::report(result);
                        b.refresh();
                        ui.close();
                    }
                });
            }
        });
    }

    /// A group header of the tree. It follows the tree encoder's push,
    /// keeps its state for the encoder and is outlined while the encoder is
    /// on it.
    fn group(
        &mut self,
        ui: &mut Ui,
        title: &str,
        salt: impl egui::AsIdSalt + Copy,
        group: Group,
        body: impl FnOnce(&mut Self, &mut Ui),
    ) -> egui::Response {
        let fold = Fold::Group(group);
        let header = egui::CollapsingHeader::new(title)
            .id_salt(salt)
            .default_open(matches!(group, Group::Playlists(_)))
            .open(self.forced_open(&fold));
        let id = ui.make_persistent_id(salt);
        let response = crate::theme::collapsing(ui, header, |ui| body(self, ui)).header_response;
        self.remember_fold(ui.ctx(), id, fold);
        if self.tree_cursor_on(group) {
            mark_cursor(ui, response.rect);
        }
        response
    }

    pub(super) fn folder_node(&mut self, ui: &mut Ui, dir: &Path, name: &str) -> egui::Response {
        let children = self
            .subdirs
            .entry(dir.to_path_buf())
            .or_insert_with(|| subfolders(dir))
            .clone();
        let selected = matches!(&self.source, Source::Folder(f) if f == dir);
        let label = RichText::new(format!("📁  {name}"));
        let response = if children.is_empty() {
            crate::widgets::tree_item(ui, selected, label)
        } else {
            let id = ui.make_persistent_id(("folder", dir));
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                false,
            );
            let fold = Fold::Dir(dir.to_path_buf());
            if let Some(open) = self.forced_open(&fold) {
                state.set_open(open);
            }
            let mut response = None;
            state
                .show_header(ui, |ui| {
                    response = Some(crate::widgets::tree_item(ui, selected, label));
                })
                .body(|ui| {
                    for child in &children {
                        let name = child
                            .file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                        self.folder_node(ui, child, &name);
                    }
                });
            self.remember_fold(ui.ctx(), id, fold);
            response.expect("header shown")
        };
        let response = response.interact(egui::Sense::drag());
        response.dnd_set_drag_payload(SourceDrag(Source::Folder(dir.to_path_buf())));
        if response.clicked() {
            self.show(Source::Folder(dir.to_path_buf()));
        }
        if !self.folders.iter().any(|f| f == dir) {
            response.context_menu(|ui| self.folder_menu(ui, dir));
        }
        response
    }

    fn folder_menu(&mut self, ui: &mut Ui, dir: &Path) {
        if ui.button(tr("Import Folder as Playlist")).clicked() {
            let name = dir
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            self.folder_playlist = Some((dir.to_path_buf(), name, None));
            ui.close();
        }
    }

    pub(super) fn subtree(&mut self, ui: &mut Ui, parent: Option<i64>) {
        let children: Vec<Node> = self
            .nodes
            .iter()
            .filter(|n| n.parent == parent)
            .cloned()
            .collect();
        for node in children {
            match node.kind {
                NodeKind::Folder => {
                    let group = Group::Playlists(node.id);
                    let header = self.group(ui, &node.name, ("node", node.id), group, |b, ui| {
                        b.subtree(ui, Some(node.id));
                    });
                    let response = header.interact(egui::Sense::drag());
                    response.dnd_set_drag_payload(NodeDrag(node.id));
                    if let Some(drag) = response.dnd_release_payload::<NodeDrag>() {
                        self.move_node(drag.0, Some(node.id));
                    }
                    response.context_menu(|ui| self.node_menu(ui, Some(&node)));
                }
                NodeKind::Playlist | NodeKind::Smartlist => {
                    let icon = if node.kind == NodeKind::Playlist {
                        "♫"
                    } else {
                        "⚙"
                    };
                    let response = crate::widgets::tree_item(
                        ui,
                        self.source == Source::Node(node.id),
                        format!("{icon} {}", node.name),
                    );
                    let response = response.interact(egui::Sense::drag());
                    response.dnd_set_drag_payload(NodeDrag(node.id));
                    if response.clicked() {
                        self.show(Source::Node(node.id));
                    }
                    if node.kind == NodeKind::Playlist
                        && response.dnd_hover_payload::<TrackDrag>().is_some()
                    {
                        let t = theme::get(ui.ctx());
                        ui.painter().rect_stroke(
                            response.rect,
                            0.0,
                            egui::Stroke::new(1.0, t.invert),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if node.kind == NodeKind::Playlist
                        && let Some(drag) = response.dnd_release_payload::<TrackDrag>()
                    {
                        let tracks: Vec<i64> = drag
                            .tracks
                            .iter()
                            .filter_map(|&id| self.resolve(id))
                            .collect();
                        let result = self.with_lib(|lib| lib.add_to_playlist(node.id, &tracks));
                        Self::report(result);
                        if self.source == Source::Node(node.id) {
                            self.recompute();
                        }
                    }
                    response.context_menu(|ui| self.node_menu(ui, Some(&node)));
                }
            }
        }
    }

    pub(super) fn move_node(&mut self, id: i64, parent: Option<i64>) {
        if id == parent.unwrap_or(-1) {
            return;
        }
        let old = crate::favorites::node_path(&self.nodes, id);
        let result = self.with_lib(|lib| lib.move_node(id, parent));
        Self::report(result);
        self.refresh();
        if let (Some(old), Some(new)) = (old, crate::favorites::node_path(&self.nodes, id)) {
            crate::favorites::retarget(&mut self.favorites, &old, &new);
        }
    }

    pub(super) fn list_tracks(&self, node: Option<&Node>) -> Vec<i64> {
        match node {
            None => self.rows.iter().map(|r| r.id).collect(),
            Some(n) => self
                .lib
                .as_ref()
                .map_or_default(|lib| lib.node_tracks(n.id).unwrap_or_default()),
        }
    }

    pub(super) fn list_menu(&mut self, ui: &mut Ui, node: Option<&Node>) {
        let folder = node.is_none_or(|n| n.kind == NodeKind::Folder);
        let parent = node.map(|n| n.id);
        if ui.button(tr("Analyze")).clicked() {
            let tracks = self.list_tracks(node);
            self.ask_analyse(tracks);
            ui.close();
        }
        if folder
            && ui
                .button(tr("Import playlist…"))
                .on_hover_text(tr("Fades, NML or M3U"))
                .clicked()
        {
            self.import_list(parent);
            ui.close();
        }
        if (!folder || node.is_none())
            && ui
                .button(tr("Export playlist…"))
                .on_hover_text(tr("Fades or M3U"))
                .clicked()
        {
            self.export_list(node);
            ui.close();
        }
        if ui
            .button(tr("Print list…"))
            .on_hover_text(tr("The list shown, as a web page"))
            .clicked()
        {
            self.print_list();
            ui.close();
        }
        if node.is_none() && ui.button(tr("Clear collection…")).clicked() {
            ui.close();
            if self.loaded.is_empty() {
                self.ask = Some(Ask::destructive(
                    "Clear collection",
                    "Do you really want to clear your entire collection? The files stay on disk.",
                    "Clear",
                    BrowserAsk::ClearCollection,
                ));
            } else {
                crate::toast::warning("Unload the decks before clearing the collection.");
            }
        }
        if node.is_none() && ui.button(tr("Check consistency…")).clicked() {
            self.check_consistency();
            ui.close();
        }
        if node.is_none() && ui.button(tr("Library Tools…")).clicked() {
            self.tools.open_requested = true;
            ui.close();
        }
        if ui.button(tr("Reset Played-State")).clicked() {
            let tracks = self.list_tracks(node);
            self.reset_played(&tracks);
            ui.close();
        }
    }

    pub(super) fn node_menu(&mut self, ui: &mut Ui, node: Option<&Node>) {
        let folder = node.is_none_or(|n| n.kind == NodeKind::Folder);
        let parent = node.map(|n| n.id);
        let mut result: Option<fades_library::Result<i64>> = None;
        if folder {
            for (label, kind, base) in [
                ("New playlist", NodeKind::Playlist, "New Playlist"),
                ("New folder", NodeKind::Folder, "New Folder"),
            ] {
                if ui.button(tr(label)).clicked() {
                    self.new_playlist(parent, kind, base);
                    ui.close();
                }
            }
            if ui.button(tr("New smartlist")).clicked() {
                self.new_smartlist(parent);
                ui.close();
            }
            ui.separator();
        }
        self.list_menu(ui, node);
        if let Some(node) = node {
            ui.separator();
            if ui.button(tr("Rename…")).clicked() {
                self.renaming = Some((node.id, node.name.clone(), None));
                ui.close();
            }
            if node.kind == NodeKind::Playlist && ui.button(tr("Duplicate playlist")).clicked() {
                result = Some(self.with_lib_value(|lib| lib.duplicate_list(node.id)));
                ui.close();
            }
            if node.kind == NodeKind::Playlist
                && ui.button(tr("Remove Duplicates from Playlist")).clicked()
            {
                result =
                    Some(self.with_lib_value(|lib| {
                        lib.remove_duplicate_entries(node.id).map(|_| node.id)
                    }));
                ui.close();
            }
            if node.kind == NodeKind::Smartlist {
                if ui.button(tr("Edit smartlist…")).clicked() {
                    self.smart_editor = Some(SmartlistEditor::edit(
                        node.id,
                        node.name.clone(),
                        node.query.as_deref().unwrap_or_default(),
                    ));
                    ui.close();
                }
                if ui.button(tr("Duplicate smartlist")).clicked() {
                    result = Some(self.with_lib_value(|lib| lib.duplicate_list(node.id)));
                    ui.close();
                }
                if ui.button(tr("Save as playlist")).clicked() {
                    result = Some(self.with_lib_value(|lib| lib.smartlist_to_playlist(node.id)));
                    ui.close();
                }
            }
            if ui.button(tr("Delete")).clicked() {
                ui.close();
                let what = match node.kind {
                    NodeKind::Folder => "folder and everything in it",
                    NodeKind::Playlist => "playlist",
                    NodeKind::Smartlist => "smartlist",
                };
                self.ask = Some(Ask::destructive(
                    "Delete",
                    format!("Do you really want to delete the selected {what}?"),
                    "Delete",
                    BrowserAsk::DeleteNode(node.id),
                ));
            }
        }
        if let Some(result) = result {
            Self::report(result.map(drop));
            self.refresh();
        }
    }

    fn new_playlist(&mut self, parent: Option<i64>, kind: NodeKind, base: &str) {
        let result = self.with_lib_value(|lib| {
            let name = lib.unique_node_name(parent, base)?;
            lib.create_node(parent, kind, &name, None)
        });
        Self::report(result.map(drop));
        self.refresh();
    }

    /// Opens the editor of a new smartlist at the top (tests).
    #[cfg(test)]
    pub(crate) fn open_new_smartlist(&mut self) {
        self.new_smartlist(None);
    }

    fn new_smartlist(&mut self, parent: Option<i64>) {
        let name = self
            .lib
            .as_ref()
            .ok()
            .and_then(|lib| lib.unique_node_name(parent, "New Smartlist").ok())
            .unwrap_or_default();
        self.smart_editor = Some(SmartlistEditor::create(parent, name));
    }

    pub(super) fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((id, mut name, error)) = self.renaming.take() else {
            return;
        };
        match name_window(
            ctx,
            ("Rename", "Rename"),
            "Please enter the new name.",
            &mut name,
            error.as_deref(),
        ) {
            NameAnswer::Open => self.renaming = Some((id, name, error)),
            NameAnswer::Cancel => {}
            NameAnswer::Ok => match self.with_lib(|lib| lib.rename_node_checked(id, &name)) {
                Ok(()) => self.refresh(),
                Err(e) => self.renaming = Some((id, name, Some(e.to_string()))),
            },
        }
    }

    pub(super) fn folder_playlist_dialog(&mut self, ctx: &egui::Context) {
        let Some((dir, mut name, error)) = self.folder_playlist.take() else {
            return;
        };
        match name_window(
            ctx,
            ("Import Folder as Playlist", "Create Playlist"),
            "Name of the new playlist:",
            &mut name,
            error.as_deref(),
        ) {
            NameAnswer::Open => self.folder_playlist = Some((dir, name, error)),
            NameAnswer::Cancel => {}
            NameAnswer::Ok => {
                if let Err(e) = self.import_folder_as_playlist(&dir, &name) {
                    self.folder_playlist = Some((dir, name, Some(e.to_string())));
                }
            }
        }
    }

    pub(super) fn import_folder_as_playlist(
        &mut self,
        dir: &Path,
        name: &str,
    ) -> fades_library::Result<()> {
        let files = super::files::audio_files(dir);
        let lib = self
            .lib
            .as_mut()
            .map_err(|e| fades_library::Error::Invalid(e.clone()))?;
        let list = lib.create_playlist_named(None, name)?;
        let tracks: Vec<i64> = files.iter().filter_map(|f| lib.add_file(f).ok()).collect();
        lib.add_to_playlist(list, &tracks)?;
        self.refresh();
        self.show(Source::Node(list));
        self.analyse_imported(&tracks);
        Ok(())
    }

    pub(super) fn smartlist_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.smart_editor.take() else {
            return;
        };
        let mut open = true;
        let cx = fades_library::smart::Context {
            played: Some(&self.played),
            master: self.master,
            ..fades_library::smart::Context::default()
        };
        let rows = &self.rows;
        let outcome = editor.ui(ctx, &mut open, |query| {
            fades_library::Query::parse(query)
                .map_or(0, |q| rows.iter().filter(|t| q.matches_in(t, &cx)).count())
        });
        match outcome {
            Some(smartlist_editor::Outcome::Save {
                node,
                parent,
                name,
                query,
            }) => {
                let result = self.with_lib_value(|lib| {
                    let Some(id) = node else {
                        let name = lib.unique_node_name(parent, &name)?;
                        return lib.create_node(parent, NodeKind::Smartlist, &name, Some(&query));
                    };
                    lib.set_node_query(id, &query)?;
                    if lib.nodes()?.iter().any(|n| n.id == id && n.name != name) {
                        lib.rename_node_checked(id, &name)?;
                    }
                    Ok(id)
                });
                match result {
                    Ok(id) => {
                        self.refresh();
                        self.show(Source::Node(id));
                    }
                    Err(e) => {
                        crate::toast::error(e.to_string());
                        self.smart_editor = Some(editor);
                    }
                }
            }
            None if open => self.smart_editor = Some(editor),
            None => {}
        }
    }
}

enum NameAnswer {
    Open,
    Ok,
    Cancel,
}

/// Asks for a name: `primary` names what the popup does with it.
fn name_window(
    ctx: &egui::Context,
    (title, primary): (&str, &str),
    prompt: &str,
    name: &mut String,
    error: Option<&str>,
) -> NameAnswer {
    let answer = Popup::new(("name", title), title)
        .cancel("Cancel")
        .primary(primary)
        .error(error.map_or_else(String::new, |e| tr(e).to_owned()))
        .show(ctx, |ui| {
            popup::lead(ui, prompt);
            ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY))
                .request_focus();
        })
        .answer;
    match answer {
        Some(PopupAnswer::Primary) => NameAnswer::Ok,
        Some(PopupAnswer::Cancel) => NameAnswer::Cancel,
        Some(PopupAnswer::Extra(_)) | None => NameAnswer::Open,
    }
}
