use crate::toolkit::button::TAB;
use crate::toolkit::text;
use crate::toolkit::{Icon, Space};
use crate::widgets::StyledMenu;
use std::path::Path;

use eframe::egui::{self, RichText, Ui};
use fades_library::{Node, NodeKind};

use crate::i18n::tr;

/// How long the sources pane the tree encoder opened stays after its last turn.
const SOURCES_PEEK: std::time::Duration = std::time::Duration::from_secs(3);
use crate::modal::Ask;
use crate::smartlist_editor::{self, SmartlistEditor};
use crate::toolkit::popup::{self, Answer as PopupAnswer, Popup};
use crate::{theme, widgets};

use super::addon_list::{page_mark, page_work};
use super::dialogs::BrowserAsk;
use super::files::subfolders;
use super::tree_order::{Place, placed};
use super::walk::{Fold, Group};
use super::{
    Browser, BrowserAction, ListPage, NextDrag, NodeDrag, SetDrag, Source, SourceDrag, TrackDrag,
};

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
    /// The recorded sets (`.fset`).
    Sets,
    Duplicates,
    /// The Next row: the suggestions beside the list.
    Next,
    /// The Collection row and the collections under it.
    Collections,
    /// PLAYLISTS.
    Playlists,
    /// GUESTS: the guest drives.
    Guests,
    /// RECEIVED: the music people sent.
    Received,
    /// COMPUTERS: the other devices' libraries.
    Computers,
    /// LIBRARY XML.
    LibraryXml,
    /// The add-ons' pages, as one block.
    AddonPages,
    /// Fades' own trash (iPhone, iPad).
    Trash,
    /// OVERBRIDGE: the boxes' snapshots.
    Overbridge,
}

impl TreeNode {
    pub const ALL: [Self; 12] = [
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
        Self::Sets,
        Self::Duplicates,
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
            Self::Music => "Apple Music",
            Self::SampleSets => "All Sample Sets",
            Self::Recordings => "Recordings",
            Self::Loops => "Loops",
            Self::History => "History",
            Self::Archive => "Archive",
            Self::DjSoftware => "DJ Software",
            Self::Folders => "Folders",
            Self::Tagging => "Tagging",
            Self::TrackEditor => "Track Editor",
            Self::Sets => "Sets",
            Self::Duplicates => "Duplicates",
            Self::Next => "Next",
            Self::Collections => "Collections",
            Self::Playlists => "Playlists",
            Self::Guests => "Guests",
            Self::Received => "Received",
            Self::Computers => "Computers",
            Self::LibraryXml => "Library XML",
            Self::AddonPages => "Add-on Pages",
            Self::Trash => "Trash",
            Self::Overbridge => "Overbridge",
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
pub(super) fn mark_cursor(ui: &Ui, rect: egui::Rect) {
    if crate::widgets::tree_following(ui.ctx()) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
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
        if !self.shown(TreeNode::Duplicates) {
            self.dupes.page = false;
        }
        if !self.shown(TreeNode::Sets) && self.list_page == Some(ListPage::Sets) {
            self.list_page = None;
        }
        if !self.shown(TreeNode::Overbridge) && self.list_page == Some(ListPage::Snapshots) {
            self.list_page = None;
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

    /// The collection is the one item selected only while the suggestions
    /// list is closed.
    pub(super) fn collection_selected(&self) -> bool {
        self.lit_source() == Some(&Source::Collection)
    }

    /// The Tagging page's entry, at the head of the pages near the end of
    /// the pane: a click shows the page in place of the track list.
    pub(super) fn tagging_entry(&mut self, ui: &mut Ui) {
        let running = self.retag.job.is_some();
        let mark = Some(crate::widgets::Mark::Icon(crate::toolkit::Icon::Tag));
        let entry = crate::widgets::tree_item_mark(
            ui,
            self.lit() == super::lit::Lit::Tagging,
            mark,
            crate::widgets::Work {
                running,
                dot: running,
            },
            tr("Tagging"),
        )
        .on_hover_text(tr(
            "Look tracks up on Discogs, review the doubtful matches and fill the empty fields",
        ));
        super::tree_items::carries(&entry, TreeNode::Tagging);
        if entry.clicked() {
            self.open_tagging_page();
        }
    }

    /// The Duplicates page's entry, after Tagging: a click shows the page in
    /// place of the track list.
    pub(super) fn dupes_entry(&mut self, ui: &mut Ui) {
        let running = self.dupes_running();
        let mark = Some(crate::widgets::Mark::Icon(crate::toolkit::Icon::Copy));
        let entry = crate::widgets::tree_item_mark(
            ui,
            self.lit() == super::lit::Lit::Duplicates,
            mark,
            crate::widgets::Work {
                running,
                dot: running,
            },
            tr("Duplicates"),
        )
        .on_hover_text(tr(
            "Find the tracks that are one recording and merge them into the copy you keep",
        ));
        super::tree_items::carries(&entry, TreeNode::Duplicates);
        if entry.clicked() {
            self.open_dupes_page();
        }
    }

    /// The add-ons' pages, one entry each: a click shows the page in place
    /// of the track list, or opens the lists under it.
    pub(super) fn addon_entries(
        &mut self,
        ui: &mut Ui,
        pages: Vec<(crate::addon::PageKey, crate::addon::Page)>,
    ) {
        for (key, page) in pages {
            if let Some(lists) = &page.lists {
                self.addon_lists(ui, &key, &page, lists);
                continue;
            }
            let (mark, work) = (Some(page_mark(&page)), page_work(&page));
            // Its page, or a list of its own in the track list.
            let open = self.lit() == super::lit::Lit::Addon
                && self.addon_page.as_ref() == Some(&key)
                || matches!(self.lit_source(), Some(super::Source::Addon(l)) if l.page == key);
            let entry = crate::widgets::tree_item_mark(ui, open, mark, work, &page.title)
                .on_hover_text(&page.hint);
            let page = super::Page::Addon(key.clone());
            super::tree_items::carries_target(&entry, crate::favorites::Target::Page(page));
            if entry.clicked() {
                self.open_addon_page(key);
            }
        }
    }

    /// A section caption that folds its section, which the tree encoder may
    /// stand on and open or close.
    pub(super) fn caption_row(
        &mut self,
        ui: &mut Ui,
        key: &'static str,
        icon: Icon,
        text: &str,
    ) -> (bool, egui::Response) {
        let group = super::walk::Group::Caption(key);
        let fold = super::walk::Fold::Group(group);
        let forced = self.forced_open(&fold);
        let (open, response) = widgets::fold_caption_forced(ui, key, icon, text, forced);
        if let Some(item) = TreeNode::of_caption(key) {
            super::tree_items::carries(&response, item);
        }
        self.folds.insert(fold, open);
        if self.tree_cursor_on(group) {
            mark_cursor(ui, response.rect);
        }
        (open, response)
    }

    pub(super) fn tree(&mut self, ui: &mut Ui) {
        crate::widgets::tree_follow(ui.ctx(), std::mem::take(&mut self.tree_follow));
        // Marks the pane's span for the entries' bars.
        crate::widgets::tree_pane(
            ui,
            self.addon_page.is_none()
                && !self.retag.page
                && !self.dupes.page
                && self.list_page.is_none()
                && !self.editor_page_open(),
        );
        // Every level shows its nesting by its indent alone: no line beside
        // an open fold's rows, as none beside a section's.
        ui.visuals_mut().indent_has_left_vline = false;
        if self.touch_sources() {
            let row = crate::phone::metrics(ui.ctx()).row;
            widgets::touch_rows(ui, row, |ui| self.top_items(ui));
        } else {
            self.top_items(ui);
        }
    }

    /// PLAYLISTS: its caption with a + for a new list, then the lists.
    pub(super) fn playlists_section(&mut self, ui: &mut Ui) {
        let ((playlists, root), plus) =
            crate::widgets::plus_row(ui, Some("New playlist, folder or smartlist"), |ui| {
                self.caption_row(ui, "playlists", Icon::Playlist, tr("PLAYLISTS"))
            });
        if let Some(drag) = crate::widgets::released::<NodeDrag>(&root) {
            self.move_node(drag.0, None);
        }
        if let Some(plus) = plus {
            egui::Popup::menu(&plus).show(|ui| {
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
            });
        }
        if playlists {
            one_step_in(ui, |ui| self.subtree(ui, None));
        }
    }

    /// FOLDERS: the folders of the computer added to the pane, folding
    /// like PLAYLISTS.
    pub(super) fn folders_section(&mut self, ui: &mut Ui) {
        let hint = (!self.touch_sources()).then_some("Add a folder of your computer");
        let ((folders, _), add) = crate::widgets::plus_row(ui, hint, |ui| {
            self.caption_row(ui, "folders", Icon::Folder, tr("FOLDERS"))
        });
        if add.is_some_and(|add| add.clicked()) {
            self.pick_music_folders();
        }
        if !folders {
            return;
        }
        if self.touch_sources() {
            // Buttons and a progress list, not rows: at the usual spacing.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = ui.ctx().global_style().spacing.item_spacing;
                self.touch_import_buttons(ui);
            });
        }
        if self.folders.is_empty() {
            text::hint(ui, tr("Add a folder to browse its files."));
        }
        // The music folders are the first level under FOLDERS: one step in,
        // as the folders under a folder are one step in from it.
        one_step_in(ui, |ui| {
            for root in self.folders.clone() {
                let name = root.file_name().map_or_else(
                    || root.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                let response = self.folder_node(ui, &root, &name);
                response.styled_menu(|ui| self.music_folder_menu(ui, &root));
                if response.hovered() {
                    response.on_hover_text(self.folder_summary(&root, crate::music_folders::now()));
                }
            }
        });
    }

    /// On a phone, choosing a source folds the sources pane away: the list
    /// gets the room. An iPad has room for both, and its bar's button folds
    /// the pane when the person wants it.
    pub(super) fn fold_sources_when_chosen(&mut self) {
        if self.touch_sources() && self.touch.last_source.as_ref() != Some(&self.source) {
            let first = self.touch.last_source.is_none();
            self.touch.last_source = Some(self.source.clone());
            // (The encoder walking the tree changes the source; the pane
            // stays open for it.)
            // (The first source of a run keeps the pane as it was left.)
            if self.touch.peek_until.is_none() && !first && !self.touch.ipad.on {
                self.touch.sources_hidden = true;
            }
        }
    }

    /// The left pane and the handle that resizes it, unless folded away.
    /// Returns where across the border tabs stand: on the handle's line,
    /// or, folded, against the left edge, in room kept for them.
    pub(super) fn sources_side(&mut self, ui: &mut Ui) -> f32 {
        #[cfg(test)]
        {
            self.drawn.search = egui::Rect::NOTHING;
        }
        if let Some(until) = self.touch.peek_until {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                self.touch.peek_until = None;
                self.touch.sources_hidden = true;
            } else {
                ui.ctx().request_repaint_after(left);
            }
        }
        if self.touch.sources_hidden {
            let left = ui.cursor().min.x;
            if !self.touch_sources() {
                ui.add_space(TAB.x);
            }
            return left + TAB.x / 2.0;
        }
        self.left_pane(ui);
        let line = ui.cursor().min.x + widgets::DIVIDER_WIDTH / 2.0;
        self.left_width =
            widgets::resize_handle(ui, self.left_width, super::LEFT_PANE_RANGE, self.tabs_area);
        line
    }

    /// On a touch device a finger dragging sideways in the list scrolls its
    /// columns (the rows' own vertical scroll takes the drag otherwise).
    pub(super) fn touch_scroll_across(&mut self, ctx: &egui::Context) {
        if !self.touch_sources() {
            return;
        }
        let (origin, down, delta) = ctx.input(|i| {
            (
                i.pointer.press_origin(),
                i.pointer.primary_down(),
                i.pointer.delta(),
            )
        });
        let across = &mut self.touch.across;
        // (The header keeps its own drags: resizing and moving the columns.)
        let body = egui::Rect::from_min_max(
            egui::pos2(
                across.rect.left(),
                across.rect.top() + super::table::HEADER_HEIGHT,
            ),
            across.rect.max,
        );
        if down && origin.is_some_and(|o| body.contains(o)) && delta.x.abs() > delta.y.abs() {
            across.offset = (across.offset - delta.x).clamp(0.0, across.most);
            ctx.request_repaint();
        }
    }

    /// Whether the sources pane folds away: on a touch device.
    pub(super) fn touch_sources(&self) -> bool {
        cfg!(target_os = "ios") || self.touch.phone
    }

    /// A phone: the sources button is not in the library (see `sources_hidden`).
    pub fn set_phone(&mut self, on: bool) {
        self.touch.phone = on;
    }

    /// An iPad's favorites bar carries the sources fold and Cards.
    pub fn set_ipad_bar(&mut self, on: bool) {
        self.touch.ipad.on = on;
    }

    /// Whether the bar's Cards button was tapped since the last call.
    pub fn take_cards_click(&mut self) -> bool {
        std::mem::take(&mut self.touch.ipad.cards_clicked)
    }

    /// Whether the sources pane is folded away.
    pub fn sources_hidden(&self) -> bool {
        self.touch.sources_hidden
    }

    /// The tree encoder is walking the tree: a folded pane opens for it and
    /// folds again a few seconds after the last turn.
    pub fn peek_sources(&mut self) {
        if self.touch.sources_hidden || self.touch.peek_until.is_some() {
            self.touch.peek_until = Some(std::time::Instant::now() + SOURCES_PEEK);
        }
        self.touch.sources_hidden = false;
    }

    /// Whether the pane is folded as the user left it (an encoder's peek
    /// does not count): what the settings keep.
    pub fn kept_sources_hidden(&self) -> bool {
        self.touch.sources_hidden || self.touch.peek_until.is_some()
    }

    /// The pane as it was left last run.
    pub fn set_sources_hidden(&mut self, hidden: bool) {
        self.touch.sources_hidden = hidden;
    }

    /// Shows the sources pane, to stay.
    pub(super) fn open_sources(&mut self) {
        self.touch.peek_until = None;
        self.touch.sources_hidden = false;
    }

    /// Folds the sources pane away, or shows it.
    pub fn toggle_sources(&mut self) {
        self.touch.peek_until = None;
        self.touch.sources_hidden = !self.touch.sources_hidden;
    }

    /// On a touch device: a big button to import from a USB key or the Files
    /// app. While a copy runs, its progress and a Cancel button take its
    /// place. (Deleting imported files is no longer offered here.)
    fn touch_import_buttons(&mut self, ui: &mut Ui) {
        let wide = egui::vec2(ui.available_width(), 44.0);
        // Done, or given up before the Files app answered.
        if self
            .touch
            .running
            .as_ref()
            .is_some_and(|p| p.finished() || p.cancelled() && !p.started())
        {
            self.touch.running = None;
        }
        if let Some(progress) = self.touch.running.clone() {
            Self::import_progress(ui, &progress, wide);
            return;
        }
        let import = egui::Button::new(RichText::new(tr("Import from USB or Files…")).strong());
        if ui.add_sized(wide, import).clicked() {
            self.pick_music_folders();
        }
        ui.add_space(Space::L);
    }

    /// The copy of an import: files done of all and the list of them (see
    /// `transfer_view`), Cancel.
    fn import_progress(ui: &mut Ui, progress: &crate::storage::Progress, wide: egui::Vec2) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
        if !progress.started() {
            ui.label(tr("Waiting for the Files app…"));
            if ui
                .add_sized(wide, egui::Button::new(tr("Cancel")))
                .clicked()
            {
                progress.cancel();
            }
            return;
        }
        let files = progress.snapshot();
        if files.total() == 0 {
            text::hint(ui, tr("Counting the files…"));
        } else {
            crate::transfer_view::show(ui, "import", &files, tr("files copied"));
        }
        let label = if progress.cancelled() {
            tr("Cancelling…")
        } else {
            tr("Cancel")
        };
        if ui
            .add(crate::toolkit::Button::new(label).size(wide))
            .clicked()
        {
            progress.cancel();
        }
        ui.add_space(Space::L);
    }

    /// Asks for folders of the computer and adds them to the collection
    /// the picker asks for (the only one, when there is one), scanned at
    /// once.
    pub(super) fn pick_music_folders(&mut self) {
        let progress = std::sync::Arc::new(crate::storage::Progress::default());
        let shown = progress.clone();
        let place = self.music_place.clone();
        let opened = self.dialog.open(
            move || crate::storage::pick_music_folders(&progress, &place),
            |b: &mut Self, dirs| {
                b.add_music_folders(dirs);
            },
        );
        // Another file window still open: nothing waits for this one.
        self.touch.running = opened.then_some(shown);
        if !opened {
            crate::toast::info(tr("Another file window is open: close it first."));
        }
    }

    /// Takes `root` off the active collections' folders; with `tracks`
    /// its tracks leave the library too (never a file, nor a track loaded
    /// on a deck).
    pub(crate) fn remove_music_folder(&mut self, root: &Path, tracks: bool) {
        if tracks {
            let under = self.tracks_under(root);
            self.remove_unloaded(under);
        }
        self.folders.retain(|f| f != root);
        if matches!(&self.source, Source::Folder(f) if f.starts_with(root)) {
            self.show(Source::Collection);
        }
        self.tree_actions
            .push(BrowserAction::FoldersChanged(self.folders.clone()));
    }

    pub(super) fn sets_node(&mut self, ui: &mut Ui) {
        let rows: Vec<(i64, String)> = self
            .sets
            .iter()
            .map(|s| (s.id, set_label(&s.set)))
            .collect();
        let title = tr("All Sample Sets");
        let head = (Icon::Pads, title);
        let header = self.group(ui, head, "sample-sets", Group::SampleSets, |b, ui| {
            if rows.is_empty() {
                text::note(ui, tr("No Sample Sets in the collection"));
            }
            for (id, label) in rows {
                let lit = b.lit_source() == Some(&Source::Set(id));
                let response = crate::widgets::tree_item_with(ui, lit, Icon::Pads, &label)
                    .interact(egui::Sense::drag());
                response.dnd_set_drag_payload(SetDrag(id));
                if response.clicked() {
                    b.open_set(id);
                }
                response.styled_menu(|ui| b.set_menu(ui, id));
            }
        });
        super::tree_items::carries(&header, TreeNode::SampleSets);
        header.styled_menu(|ui| {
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
        if crate::widgets::menu_item(ui, tr("Export Sample Set…")).clicked() {
            self.tree_actions.push(BrowserAction::ExportSet(id));
            ui.close();
        }
        if crate::widgets::menu_item(ui, tr("Delete")).clicked() {
            ui.close();
            self.ask = Some(Ask::destructive(
                "Delete",
                "Delete the selected sample sets?",
                "Delete",
                BrowserAsk::DeleteSets(vec![id]),
            ));
        }
    }

    /// Sets: one row that shows the recorded sets on a page in place of
    /// the track list.
    pub(super) fn sets_entry(&mut self, ui: &mut Ui) {
        let lit = self.lit() == super::lit::Lit::Sets;
        let entry = crate::widgets::tree_item_icon(ui, lit, Some(Icon::Moves), tr("Sets"))
            .on_hover_text(tr("The sets recorded, to play back"));
        super::tree_items::carries(&entry, TreeNode::Sets);
        if entry.clicked() {
            self.open_sets_page();
        }
    }

    /// Trash: one row that shows the deleted files on a page in place of
    /// the track list.
    pub(super) fn trash_entry(&mut self, ui: &mut Ui) {
        let lit = self.lit() == super::lit::Lit::Trash;
        let entry = crate::widgets::tree_item_icon(ui, lit, Some(Icon::Trash), tr("Trash"))
            .on_hover_text(tr("The files deleted, to put back"));
        super::tree_items::carries(&entry, TreeNode::Trash);
        if entry.clicked() {
            self.open_trash_page();
        }
    }

    pub(super) fn recordings_node(&mut self, ui: &mut Ui) {
        let response = crate::widgets::tree_item_with(
            ui,
            self.lit_source() == Some(&Source::Recordings),
            Icon::Mic,
            tr("Recordings"),
        )
        .interact(egui::Sense::drag());
        response.dnd_set_drag_payload(SourceDrag(Source::Recordings));
        if response.clicked() {
            self.show(Source::Recordings);
        }
        response.styled_menu(|ui| {
            if crate::widgets::menu_item(ui, tr("Analyze")).clicked() {
                let tracks = self.recorded_tracks();
                self.ask_analyse(&tracks);
                ui.close();
            }
        });
    }

    /// Opens or closes the suggestions beside the list.
    pub(super) fn suggest_node(&mut self, ui: &mut Ui) {
        // Dragging needs its own sense: the entry alone only senses clicks.
        let lit = self.lit() == super::lit::Lit::Next;
        let suggest = crate::widgets::tree_item_with(ui, lit, Icon::Sparkle, tr("Next"))
            .interact(egui::Sense::drag())
            .on_hover_text(tr("Tracks that mix well after the one on the master deck"));
        suggest.dnd_set_drag_payload(NextDrag);
        if suggest.clicked() {
            self.retag.page = false;
            self.dupes.page = false;
            self.list_page = None;
            self.close_editor_page();
            if self.matching() {
                // A click on the Next it shows: a new draw (the User, 2026-12-23).
                self.suggestions.matching.reseed();
                self.recompute();
            } else {
                self.toggle_matching();
            }
        }
    }

    pub(super) fn loops_node(&mut self, ui: &mut Ui) {
        let response = crate::widgets::tree_item_with(
            ui,
            self.lit_source() == Some(&Source::Loops),
            Icon::Loop,
            tr("Loops"),
        )
        .interact(egui::Sense::drag());
        response.dnd_set_drag_payload(SourceDrag(Source::Loops));
        if response.clicked() {
            self.show(Source::Loops);
        }
        if let Some(from) = crate::widgets::released::<crate::sample_view::LoopDrag>(&response) {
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
        response.styled_menu(|ui| {
            if crate::widgets::menu_item(ui, tr("Analyze")).clicked() {
                let tracks = self.loop_tracks();
                self.ask_analyse(&tracks);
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

    /// History: one fold, the current session first, then the older ones
    /// by year, month and week.
    pub(super) fn history_tree(&mut self, ui: &mut Ui) {
        let current = self.current_history;
        let archived: Vec<fades_library::HistorySession> = self
            .histories
            .iter()
            .rev()
            .filter(|h| Some(h.id) != current)
            .cloned()
            .collect();
        let older = !archived.is_empty() && self.shown(TreeNode::Archive);
        let names: std::collections::HashMap<i64, String> =
            archived.iter().map(|h| (h.id, h.name.clone())).collect();
        let branches = super::archive_groups::build(&archived, archive_year());
        let title = (Icon::Clock, tr("History"));
        let header = self.group(ui, title, "history-archive", Group::Archive, |b, ui| {
            b.current_session(ui);
            if older {
                for branch in branches {
                    b.archive_branch(ui, branch, &names);
                }
            }
        });
        super::tree_items::carries(&header, TreeNode::History);
        header.styled_menu(|ui| self.history_menu(ui));
    }

    /// The current session's row, first in History.
    fn current_session(&mut self, ui: &mut Ui) {
        let current = self.current_history;
        let label = crate::widgets::tree_item_with(
            ui,
            current.is_some_and(|c| self.lit_source() == Some(&Source::History(c))),
            Icon::Play,
            tr("Current session"),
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
        label.styled_menu(|ui| self.history_menu(ui));
    }

    /// History's menu: export the current session, import history files.
    fn history_menu(&mut self, ui: &mut Ui) {
        let current = self.current_history;
        if let Some(c) = current
            && crate::widgets::menu_item(ui, tr("Export history…")).clicked()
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
    }

    /// One group of the archive (or, at its end, its sessions): a fold like a
    /// playlist folder's, newest first.
    fn archive_branch(
        &mut self,
        ui: &mut Ui,
        branch: super::archive_groups::Branch,
        names: &std::collections::HashMap<i64, String>,
    ) {
        let group = Group::ArchiveBranch(branch.key);
        let sessions = branch.sessions();
        let title = branch.title.clone();
        let header = self.group(
            ui,
            (Icon::Calendar, &branch.title),
            ("history-archive", branch.key),
            group,
            |b, ui| {
                for sub in branch.groups {
                    b.archive_branch(ui, sub, names);
                }
                for id in branch.items {
                    let name = names.get(&id).map_or("", String::as_str);
                    b.archive_item(ui, id, name);
                }
            },
        );
        header.styled_menu(|ui| {
            if crate::widgets::menu_item(ui, tr("Delete…")).clicked() {
                ui.close();
                let text = format!(
                    "{} {title}? {}",
                    tr("Delete the history sessions of"),
                    tr("The tracks stay in the library.")
                );
                self.ask = Some(Ask::destructive(
                    "Delete",
                    text,
                    "Delete",
                    BrowserAsk::DeleteHistories(sessions),
                ));
            }
        });
    }

    /// A session of the archive: named by its date when it has an automatic
    /// name, with its stored name and full date on hover.
    fn archive_item(&mut self, ui: &mut Ui, id: i64, name: &str) {
        let shown = super::archive_groups::display_name(name, archive_year());
        let response = crate::widgets::tree_item_with(
            ui,
            self.lit_source() == Some(&Source::History(id)),
            Icon::Clock,
            shown,
        )
        .interact(egui::Sense::drag())
        .on_hover_text(super::archive_groups::tooltip(name));
        response.dnd_set_drag_payload(SourceDrag(Source::History(id)));
        if response.clicked() {
            self.show(Source::History(id));
        }
        response.styled_menu(|ui| {
            if crate::widgets::menu_item(ui, tr("Export history…")).clicked() {
                ui.close();
                self.export_history(id, name);
            }
            if crate::widgets::menu_item(ui, tr("Delete archive")).clicked() {
                let result = self
                    .library()
                    .map_or(Ok(()), |lib| lib.delete_history_session(id));
                Self::report(result);
                self.refresh_changed(&[]);
                ui.close();
            }
        });
    }

    /// A group header of the tree: an arrow, then its title (`head`: its
    /// icon and text) as an entry like the others (a click on either opens
    /// or closes it). It follows the tree encoder's push, keeps its state
    /// for the encoder and is outlined while the encoder is on it. Returns
    /// the whole row.
    fn group(
        &mut self,
        ui: &mut Ui,
        (icon, title): (Icon, &str),
        salt: impl egui::AsIdSalt + Copy,
        group: Group,
        body: impl FnOnce(&mut Self, &mut Ui),
    ) -> egui::Response {
        let fold = Fold::Group(group);
        let id = ui.make_persistent_id(salt);
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            id,
            matches!(group, Group::Playlists(_))
                || matches!(group, Group::ArchiveBranch(_)) && self.default_open(&fold),
        );
        if let Some(open) = self.forced_open(&fold) {
            state.set_open(open);
        }
        let mut label = None;
        let mut shown = state.show_header(ui, |ui| {
            label = Some(crate::widgets::tree_head_item_with(ui, false, icon, title));
        });
        let label = label.expect("header shown");
        if label.clicked() {
            let open = shown.is_open();
            shown.set_open(!open);
        }
        let (_, header, _) = shown.body(|ui| {
            crate::widgets::inner_rows(ui);
            body(self, ui);
        });
        let row = header.response;
        self.remember_fold(ui.ctx(), id, fold);
        let response = row.union(label);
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
        let selected = matches!(self.lit_source(), Some(Source::Folder(f)) if f == dir);
        let label = RichText::new(name);
        // A music folder that cannot be reached now shows dimmed.
        let away = self.folders.iter().any(|f| f == dir)
            && self.folder_state(dir) != crate::music_folders::FolderState::Present;
        let label = if away { label.weak() } else { label };
        let response = if children.is_empty() {
            crate::widgets::tree_item_with(ui, selected, Icon::Folder, label)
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
            let open = state.is_open();
            state
                .show_header(ui, |ui| {
                    let row =
                        crate::widgets::tree_head_item_with(ui, selected, Icon::Folder, label);
                    crate::widgets::arrow_over_selected_bar(ui, &row, open, selected);
                    response = Some(row);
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
            response.styled_menu(|ui| self.folder_menu(ui, dir));
        }
        response
    }

    pub(super) fn folder_menu(&mut self, ui: &mut Ui, dir: &Path) {
        if crate::widgets::menu_item(ui, tr("Import Folder as Playlist")).clicked() {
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
                    let title = (Icon::Folder, node.name.as_str());
                    let header = self.group(ui, title, ("node", node.id), group, |b, ui| {
                        b.subtree(ui, Some(node.id));
                    });
                    // The row is dragged to move the folder; the header's own
                    // clicks (the right click of the menu among them) stay.
                    let response = header.interact(egui::Sense::drag()).union(header);
                    response.dnd_set_drag_payload(NodeDrag(node.id));
                    if let Some(drag) = crate::widgets::released::<NodeDrag>(&response) {
                        self.move_node(drag.0, Some(node.id));
                    }
                    let response = match self.shared.hint(node.id) {
                        Some(hint) => response.on_hover_text(hint),
                        None => response,
                    };
                    response.styled_menu(|ui| self.node_menu(ui, Some(&node)));
                }
                NodeKind::Playlist | NodeKind::Smartlist => {
                    let icon = if node.kind == NodeKind::Playlist {
                        Icon::Playlist
                    } else {
                        Icon::Smartlist
                    };
                    let note = self.note_preview(node.id);
                    let mark = if note.is_some() {
                        super::playlist_notes::NOTE_MARK
                    } else {
                        ""
                    };
                    // Tracks can be dropped on it: a playlist that is
                    // not shared read only.
                    let takes =
                        node.kind == NodeKind::Playlist && !self.shared.entries_locked(node.id);
                    let response = crate::widgets::tree_item_with(
                        ui,
                        self.lit_source() == Some(&Source::Node(node.id)),
                        icon,
                        format!("{}{mark}", node.name),
                    );
                    if self.shared.lock_sign(node.id) {
                        crate::widgets::tree_trailing_icon(ui, &response, Icon::Lock);
                    }
                    let response = response.interact(egui::Sense::drag());
                    let response = match self.shared.hint(node.id).or(note) {
                        Some(preview) => response.on_hover_text(preview),
                        None => response,
                    };
                    response.dnd_set_drag_payload(NodeDrag(node.id));
                    self.drop_beside(ui, &response, node.id);
                    if response.clicked() {
                        self.show(Source::Node(node.id));
                    }
                    if takes
                        && (response.dnd_hover_payload::<TrackDrag>().is_some()
                            || response
                                .dnd_hover_payload::<crate::sample_view::DeckDrag>()
                                .is_some())
                    {
                        let t = theme::get(ui.ctx());
                        ui.painter().rect_stroke(
                            response.rect,
                            0.0,
                            egui::Stroke::new(1.0, t.invert),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if takes && let Some(drag) = crate::widgets::released::<TrackDrag>(&response) {
                        self.add_tracks_to_playlist(node.id, &drag.tracks);
                    }
                    if takes
                        && let Some(deck) =
                            crate::widgets::released::<crate::sample_view::DeckDrag>(&response)
                    {
                        self.tree_actions.push(BrowserAction::AddDeckToPlaylist {
                            deck: deck.0,
                            playlist: node.id,
                        });
                    }
                    response.styled_menu(|ui| self.node_menu(ui, Some(&node)));
                }
            }
        }
    }

    pub(super) fn move_node(&mut self, id: i64, parent: Option<i64>) {
        self.place_node(id, parent, None);
    }

    /// Moves a list or folder into `parent`: to `place` there, or where a move puts it.
    pub(super) fn place_node(&mut self, id: i64, parent: Option<i64>, place: Option<Place<i64>>) {
        if id == parent.unwrap_or(-1) {
            return;
        }
        if let Some(locked) = [Some(id), parent]
            .into_iter()
            .flatten()
            .find(|&n| self.shared.locked(n))
        {
            self.say_locked(locked);
            return;
        }
        let old = crate::favorites::node_path(&self.nodes, id);
        let result = self.with_lib(|lib| {
            lib.move_node(id, parent)?;
            let Some(place) = place else {
                return Ok(());
            };
            let nodes = lib.nodes()?.into_iter().filter(|n| n.parent == parent);
            let held: Vec<i64> = nodes.map(|n| n.id).collect();
            lib.order_nodes(parent, &placed(&held, id, place))?;
            Ok(())
        });
        Self::report(result);
        self.refresh_changed(&[]);
        if let (Some(old), Some(new)) = (old, crate::favorites::node_path(&self.nodes, id)) {
            crate::favorites::retarget(&mut self.favorites, &old, &new);
        }
    }

    /// The tracks a list's menu works on: the active collections' for
    /// Collection and for a smartlist, a playlist's own.
    pub(super) fn list_tracks(&self, node: Option<&Node>) -> Vec<i64> {
        match node {
            None => self.collection_tracks(),
            Some(n) => {
                let scopes = self.collection_scopes();
                let cx = fades_library::smart::Context {
                    collections: Some(&scopes),
                    places: Some(&self.collections.places),
                    ..fades_library::smart::Context::default()
                };
                let tracks = self
                    .lib
                    .as_ref()
                    .map_or_default(|lib| lib.node_tracks_in(n.id, &cx).unwrap_or_default());
                self.smartlist_tracks(n.id, tracks)
            }
        }
    }

    pub(super) fn list_menu(&mut self, ui: &mut Ui, node: Option<&Node>) {
        let folder = node.is_some_and(|n| n.kind == NodeKind::Folder);
        let parent = node.map(|n| n.id);
        if crate::widgets::menu_item(ui, tr("Analyze")).clicked() {
            let tracks = self.list_tracks(node);
            self.ask_analyse(&tracks);
            ui.close();
        }
        if folder
            && !node.is_some_and(|n| self.shared.locked(n.id))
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
        if node.is_none() && crate::widgets::menu_item(ui, tr("Check consistency…")).clicked() {
            self.check_consistency();
            ui.close();
        }
        if crate::widgets::menu_item(ui, tr("Reset Played-State")).clicked() {
            let tracks = self.list_tracks(node);
            self.reset_played(&tracks);
            ui.close();
        }
    }

    pub(super) fn node_menu(&mut self, ui: &mut Ui, node: Option<&Node>) {
        let folder = node.is_some_and(|n| n.kind == NodeKind::Folder);
        let parent = node.map(|n| n.id);
        let mut result: Option<fades_library::Result<i64>> = None;
        // A list someone else shared (or their folder): it can be used, not
        // changed.
        let locked = node.and_then(|n| self.shared.hint(n.id));
        if folder && locked.is_none() {
            for (label, kind, base) in [
                ("New playlist", NodeKind::Playlist, "New Playlist"),
                ("New folder", NodeKind::Folder, "New Folder"),
            ] {
                if crate::widgets::menu_item(ui, tr(label)).clicked() {
                    self.new_playlist(parent, kind, base);
                    ui.close();
                }
            }
            if crate::widgets::menu_item(ui, tr("New smartlist")).clicked() {
                self.new_smartlist(parent);
                ui.close();
            }
            ui.separator();
        }
        self.list_menu(ui, node);
        if let Some(hint) = &locked {
            ui.separator();
            crate::toolkit::text::caption(ui, hint.as_str());
        }
        if let Some(node) = node.filter(|n| !self.shared.words_locked(n)) {
            ui.separator();
            if crate::widgets::menu_item(ui, tr("Rename…")).clicked() {
                self.renaming = Some((node.id, self.shared.own_name(node).to_owned(), None));
                ui.close();
            }
            if node.kind == NodeKind::Playlist
                && crate::widgets::menu_item(ui, tr("Notes…")).clicked()
            {
                self.open_notes(node.id);
                ui.close();
            }
        }
        if let Some(node) = node.filter(|_| locked.is_none()) {
            if node.kind == NodeKind::Playlist
                && crate::widgets::menu_item(ui, tr("Duplicate playlist")).clicked()
            {
                result = Some(self.with_lib_value(|lib| lib.duplicate_list(node.id)));
                ui.close();
            }
            if node.kind == NodeKind::Playlist
                && crate::widgets::menu_item(ui, tr("Remove Duplicates from Playlist")).clicked()
            {
                result =
                    Some(self.with_lib_value(|lib| {
                        lib.remove_duplicate_entries(node.id).map(|_| node.id)
                    }));
                ui.close();
            }
            if node.kind == NodeKind::Playlist
                && !fades_library::playlists::is_hidden(&node.name)
                && crate::widgets::menu_item(ui, tr("Share…")).clicked()
            {
                crate::wifi_sync::request::send_playlist(node.id);
                ui.close();
            }
            if node.kind == NodeKind::Smartlist {
                if crate::widgets::menu_item(ui, tr("Edit smartlist…")).clicked() {
                    self.smart_editor = Some(SmartlistEditor::edit(
                        node.id,
                        node.name.clone(),
                        node.query.as_deref().unwrap_or_default(),
                    ));
                    ui.close();
                }
                if crate::widgets::menu_item(ui, tr("Duplicate smartlist")).clicked() {
                    result = Some(self.with_lib_value(|lib| lib.duplicate_list(node.id)));
                    ui.close();
                }
                if crate::widgets::menu_item(ui, tr("Save as playlist")).clicked() {
                    result = Some(self.with_lib_value(|lib| lib.smartlist_to_playlist(node.id)));
                    ui.close();
                }
            }
            if crate::widgets::menu_item(ui, tr("Delete")).clicked() {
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
            self.refresh_changed(&[]);
        }
    }

    /// "Share…" on the selected tracks.
    pub(super) fn send_selection(&mut self) {
        let tracks = self.resolve_selection();
        self.send_tracks(&tracks);
    }

    /// "Share…" on tracks: they travel as a playlist of their own, made
    /// now, which the other person receives like any playlist.
    pub(super) fn send_tracks(&mut self, tracks: &[i64]) {
        if tracks.is_empty() {
            return;
        }
        let made = self.with_lib_value(|lib| {
            let node = lib.create_playlist_named(None, "Sent tracks")?;
            lib.add_to_playlist(node, tracks)?;
            Ok(node)
        });
        match made {
            Ok(node) => {
                self.refresh_changed(&[]);
                crate::wifi_sync::request::send_tracks(node);
            }
            Err(e) => Self::report(Err(e)),
        }
    }

    pub(super) fn new_playlist(&mut self, parent: Option<i64>, kind: NodeKind, base: &str) {
        let result = self.with_lib_value(|lib| {
            let name = lib.unique_node_name(parent, base)?;
            lib.create_node(parent, kind, &name, None)
        });
        Self::report(result.map(drop));
        self.refresh_changed(&[]);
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
                Ok(()) => self.refresh_changed(&[]),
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
        let added: Vec<(i64, std::path::PathBuf)> = files
            .into_iter()
            .filter_map(|f| Some((lib.add_file(&f).ok()?, f)))
            .collect();
        let tracks: Vec<i64> = added.iter().map(|(id, _)| *id).collect();
        lib.add_to_playlist(list, &tracks)?;
        let new = self.not_listed(&added);
        self.refresh_changed(&[]);
        self.show(Source::Node(list));
        self.recall(new, &tracks);
        Ok(())
    }

    pub(super) fn smartlist_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.smart_editor.take() else {
            return;
        };
        let mut open = true;
        let scopes = self.collection_scopes();
        let cx = fades_library::smart::Context {
            played: Some(&self.played),
            master: self.master,
            collections: Some(&scopes),
            places: Some(&self.collections.places),
            ..fades_library::smart::Context::default()
        };
        let (rows, members) = (&self.rows, self.collections.members.as_ref());
        let names = scopes.names();
        let outcome = editor.ui(ctx, &mut open, &names, |query| {
            fades_library::Query::parse(query).map_or(0, |q| {
                // As the list shows: a rule naming a collection sets its own scope.
                let members = members.filter(|_| !q.picks_collection());
                rows.iter()
                    .filter(|t| members.is_none_or(|m| m.contains(&t.id)))
                    .filter(|t| q.matches_in(t, &cx))
                    .count()
            })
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
                        self.refresh_changed(&[]);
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

pub(super) enum NameAnswer {
    Open,
    Ok,
    Cancel,
}

/// Asks for a name: `primary` names what the popup does with it.
pub(super) fn name_window(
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

/// The year the archive counts as this one: the local clock's.
pub(super) fn archive_year() -> i32 {
    fades_library::clock::LocalTime::now().year
}

/// The rows of a section sit one step in from its caption, as the rows of a
/// folder sit one step in from the folder.
pub(super) fn one_step_in(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    let step = crate::widgets::tree_arrow_width(ui);
    ui.horizontal_top(|ui| {
        ui.add_space(step);
        ui.vertical(|ui| {
            crate::widgets::inner_rows(ui);
            rows(ui);
        });
    });
}

#[cfg(test)]
mod import_pane_tests {
    use std::path::PathBuf;

    use eframe::egui;

    use super::super::list_ui_tests::{browser, context};

    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            _ => {}
        }
    }

    /// The touch library's import pane offers the import only: the cleanup
    /// of imported tracks ("Delete all imports") is gone.
    #[test]
    fn the_import_pane_has_no_cleanup_of_imported_tracks() {
        let mut b = browser();
        b.folders = vec![PathBuf::from("/m")];
        let ctx = context();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            b.touch_import_buttons(ui);
        });
        output.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut texts);
        }
        assert!(
            texts.iter().any(|t| t.starts_with("Import from USB")),
            "{texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|t| t.contains("Clean up") || t.contains("Delete")),
            "{texts:?}"
        );
    }
}
