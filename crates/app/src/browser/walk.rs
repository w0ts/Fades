//! How the tree encoder walks the browser tree: every row in the order the
//! tree shows it, the headers of the groups included, and what its push
//! opens or closes.

use std::path::{Path, PathBuf};

use eframe::egui;
use fades_library::external::ExternalNode;
use fades_library::{Node, NodeKind};

use super::external::node_at;
use super::files::subfolders;
use super::{Browser, ListPage, Outside, Source, TreeNode};

/// A group of the tree that holds lists but is not a list itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Group {
    /// A folder of playlists.
    Playlists(i64),
    SampleSets,
    /// History: the current session, then the older ones.
    Archive,
    /// A year, month or week of the older sessions.
    ArchiveBranch(super::archive_groups::Key),
    /// The current session's row while nothing has been played yet.
    History,
    /// A section caption of the pane (PLAYLISTS, FOLDERS, GUESTS), by key.
    Caption(&'static str),
    /// An add-on's entry with lists (`addon_list::group`).
    Addon(egui::Id),
}

/// A page the pane opens in place of the track list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Page {
    Tagging,
    Duplicates,
    /// The recorded sets.
    Sets,
    /// Fades' own trash.
    Trash,
    Addon(crate::addon::PageKey),
    Editor,
}

/// Something of the tree that opens and closes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Fold {
    Group(Group),
    /// A folder of the computer.
    Dir(PathBuf),
    /// A folder of another library; at no path, the library's own row (a
    /// guest drive's, the only one that folds).
    Outside(Outside, Vec<usize>),
}

impl Fold {
    /// Folders of playlists and a library's own row start open, the rest
    /// closed.
    fn opens_by_default(&self) -> bool {
        match self {
            Self::Group(group) => matches!(
                group,
                Group::Playlists(_) | Group::Caption(_) | Group::Addon(_)
            ),
            Self::Outside(_, at) => at.is_empty(),
            Self::Dir(_) => false,
        }
    }
}

/// A row the tree encoder stops at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stop {
    /// The Next row above the collection: the suggestions beside the list.
    Next,
    Page(Page),
    Group(Group),
    Source(Source),
}

impl Browser {
    /// The folder of the computer the browser shows, if it shows one.
    #[cfg(test)]
    pub(crate) fn shown_folder(&self) -> Option<&Path> {
        match &self.source {
            Source::Folder(dir) => Some(dir),
            _ => None,
        }
    }

    /// Whether the tree shows `dir`'s subfolders.
    #[cfg(test)]
    pub(crate) fn folder_open(&self, dir: &Path) -> bool {
        self.is_open(&Fold::Dir(dir.to_owned()))
    }

    pub(super) fn is_open(&self, fold: &Fold) -> bool {
        self.folds
            .get(fold)
            .copied()
            .unwrap_or_else(|| self.default_open(fold))
    }

    /// How a fold starts: the archive's newest group (and the newest in it)
    /// open, the rest as [`Fold::opens_by_default`] says.
    pub(super) fn default_open(&self, fold: &Fold) -> bool {
        match fold {
            Fold::Group(Group::ArchiveBranch(key)) => {
                super::archive_groups::newest_path(&self.archive_branches()).contains(key)
            }
            _ => fold.opens_by_default(),
        }
    }

    /// The archive's groups: every session but the current one.
    pub(super) fn archive_branches(&self) -> Vec<super::archive_groups::Branch> {
        let archived: Vec<fades_library::HistorySession> = self
            .histories
            .iter()
            .filter(|h| Some(h.id) != self.current_history)
            .cloned()
            .collect();
        super::archive_groups::build(&archived, super::tree::archive_year())
    }

    /// The state a fold must take this frame, when a controller changed it.
    pub(super) fn forced_open(&mut self, fold: &Fold) -> Option<bool> {
        (self.toggled.as_ref() == Some(fold)).then(|| {
            self.toggled = None;
            self.is_open(fold)
        })
    }

    /// Keeps the state the tree drew a fold with, clicks included.
    pub(super) fn remember_fold(&mut self, ctx: &egui::Context, id: egui::Id, fold: Fold) {
        if let Some(state) = egui::collapsing_header::CollapsingState::load(ctx, id) {
            self.folds.insert(fold, state.is_open());
        }
    }

    pub(super) fn tree_cursor_on(&self, group: Group) -> bool {
        self.tree_cursor == Some(group)
    }

    /// The rows the tree encoder steps through, from top to bottom.
    pub(super) fn stops(&self) -> Vec<Stop> {
        let mut out = Vec::new();
        for &item in self.tree_items() {
            self.item_stops(item, &mut out);
        }
        out
    }

    /// The stops of one top-level item of the pane, as it draws them.
    fn item_stops(&self, item: TreeNode, out: &mut Vec<Stop>) {
        match item {
            TreeNode::Next => out.push(Stop::Next),
            TreeNode::Collections => {
                out.push(Stop::Source(Source::Collection));
                self.caption_stop("collections", out, |_, _| {});
            }
            TreeNode::Playlists => {
                self.caption_stop("playlists", out, |b, out| b.playlist_stops(None, out));
            }
            TreeNode::Guests => {
                if !self.scan.guests.list.is_empty() {
                    self.caption_stop("guests", out, |b, out| {
                        for guest in &b.scan.guests.list {
                            b.outside_stops(Outside::Guest(guest.id), out);
                        }
                    });
                }
            }
            TreeNode::LibraryXml => {
                if self.library_xml.is_some() {
                    self.caption_stop("library_xml", out, |b, out| {
                        b.outside_stops(Outside::Xml, out);
                    });
                }
            }
            TreeNode::AddonPages => self.addon_stops(out),
            // The encoder does not stop in what other devices share; the
            // archive is History's.
            TreeNode::Received | TreeNode::Computers | TreeNode::Archive => {}
            TreeNode::DjSoftware if self.touch_sources() => {}
            empty if !self.item_holds(empty) => {}
            hideable if !self.shown(hideable) => {}
            hideable => self.shown_item_stops(hideable, out),
        }
    }

    /// The add-ons' pages, and the lists of those that are open.
    fn addon_stops(&self, out: &mut Vec<Stop>) {
        for (key, page) in crate::addon::pages() {
            let Some(lists) = page.lists else {
                out.push(Stop::Page(Page::Addon(key)));
                continue;
            };
            let group = super::addon_list::group(&key);
            out.push(Stop::Group(group));
            if self.is_open(&Fold::Group(group)) {
                out.extend(lists.into_iter().map(|l| {
                    Stop::Source(Source::Addon(crate::addon::ListKey {
                        page: key.clone(),
                        list: l.id,
                    }))
                }));
            }
        }
    }

    /// The stops of an item the person may hide, shown.
    fn shown_item_stops(&self, item: TreeNode, out: &mut Vec<Stop>) {
        match item {
            TreeNode::Music => {
                if self.music.is_some() {
                    self.outside_stops(Outside::Music, out);
                }
            }
            TreeNode::SampleSets => {
                out.push(Stop::Group(Group::SampleSets));
                if self.is_open(&Fold::Group(Group::SampleSets)) {
                    out.extend(self.sets.iter().map(|s| Stop::Source(Source::Set(s.id))));
                }
            }
            TreeNode::Recordings => out.push(Stop::Source(Source::Recordings)),
            TreeNode::Sets => out.push(Stop::Page(Page::Sets)),
            TreeNode::Loops => out.push(Stop::Source(Source::Loops)),
            TreeNode::History => self.history_stops(out),
            TreeNode::Folders => self.caption_stop("folders", out, |b, out| {
                for root in &b.folders {
                    b.folder_stops(root, out);
                }
            }),
            TreeNode::DjSoftware => {
                if !self.programs.is_empty() {
                    self.caption_stop("dj_software", out, |b, out| {
                        for i in 0..b.programs.len() {
                            b.outside_stops(Outside::Program(i), out);
                        }
                    });
                }
            }
            TreeNode::Tagging => out.push(Stop::Page(Page::Tagging)),
            TreeNode::Duplicates => out.push(Stop::Page(Page::Duplicates)),
            TreeNode::TrackEditor => out.push(Stop::Page(Page::Editor)),
            TreeNode::Trash => out.push(Stop::Page(Page::Trash)),
            _ => {}
        }
    }

    /// A section's caption, then its rows while it is open.
    fn caption_stop(
        &self,
        key: &'static str,
        out: &mut Vec<Stop>,
        rows: impl FnOnce(&Self, &mut Vec<Stop>),
    ) {
        let group = Group::Caption(key);
        out.push(Stop::Group(group));
        if self.is_open(&Fold::Group(group)) {
            rows(self, out);
        }
    }

    /// The page the pane shows now, if any.
    pub(super) fn open_page(&self) -> Option<Page> {
        if self.retag.page {
            Some(Page::Tagging)
        } else if self.dupes.page {
            Some(Page::Duplicates)
        } else if let Some(page) = self.list_page {
            match page {
                ListPage::Sets => Some(Page::Sets),
                ListPage::Trash => Some(Page::Trash),
                // Opened from the Overbridge section's own rows, which the
                // keyboard does not walk.
                ListPage::Snapshots => None,
            }
        } else if let Some(key) = &self.addon_page {
            Some(Page::Addon(key.clone()))
        } else {
            self.editor_page.open.then_some(Page::Editor)
        }
    }

    /// Shows `page` in place of the track list.
    pub(super) fn open_stop_page(&mut self, page: Page) {
        self.suggestions.open = false;
        self.tree_cursor = None;
        match page {
            Page::Tagging => self.open_tagging_page(),
            Page::Duplicates => self.open_dupes_page(),
            Page::Sets => self.open_sets_page(),
            Page::Trash => self.open_trash_page(),
            Page::Addon(key) => {
                self.retag.page = false;
                self.dupes.page = false;
                self.list_page = None;
                self.close_editor_page();
                self.addon_page = Some(key);
            }
            Page::Editor => {
                self.retag.page = false;
                self.dupes.page = false;
                self.list_page = None;
                self.addon_page = None;
                self.open_editor_page();
            }
        }
    }

    /// History's fold, then inside it the current session and the older
    /// ones.
    fn history_stops(&self, out: &mut Vec<Stop>) {
        out.push(Stop::Group(Group::Archive));
        if !self.is_open(&Fold::Group(Group::Archive)) {
            return;
        }
        let current = self.current_history;
        out.push(current.map_or(Stop::Group(Group::History), |c| {
            Stop::Source(Source::History(c))
        }));
        if self.shown(TreeNode::Archive) {
            self.archive_stops(&self.archive_branches(), out);
        }
    }

    fn archive_stops(&self, branches: &[super::archive_groups::Branch], out: &mut Vec<Stop>) {
        for branch in branches {
            let group = Group::ArchiveBranch(branch.key);
            out.push(Stop::Group(group));
            if self.is_open(&Fold::Group(group)) {
                self.archive_stops(&branch.groups, out);
                out.extend(
                    branch
                        .items
                        .iter()
                        .map(|&id| Stop::Source(Source::History(id))),
                );
            }
        }
    }

    fn playlist_stops(&self, parent: Option<i64>, out: &mut Vec<Stop>) {
        let mut children: Vec<&Node> = self.nodes.iter().filter(|n| n.parent == parent).collect();
        children.sort_by_key(|n| n.position);
        for node in children {
            if node.kind == NodeKind::Folder {
                let group = Group::Playlists(node.id);
                out.push(Stop::Group(group));
                if self.is_open(&Fold::Group(group)) {
                    self.playlist_stops(Some(node.id), out);
                }
            } else {
                out.push(Stop::Source(Source::Node(node.id)));
            }
        }
    }

    fn folder_stops(&self, dir: &Path, out: &mut Vec<Stop>) {
        out.push(Stop::Source(Source::Folder(dir.to_path_buf())));
        if self.is_open(&Fold::Dir(dir.to_path_buf())) {
            for child in self.subdirs.get(dir).into_iter().flatten() {
                self.folder_stops(child, out);
            }
        }
    }

    fn outside_stops(&self, kind: Outside, out: &mut Vec<Stop>) {
        fn walk(
            b: &Browser,
            kind: Outside,
            nodes: &[ExternalNode],
            at: &[usize],
            out: &mut Vec<Stop>,
        ) {
            for (i, node) in nodes.iter().enumerate() {
                let mut path = at.to_vec();
                path.push(i);
                out.push(Stop::Source(Source::External(kind, path.clone())));
                if let ExternalNode::Folder { children, .. } = node
                    && b.is_open(&Fold::Outside(kind, path.clone()))
                {
                    walk(b, kind, children, &path, out);
                }
            }
        }
        out.push(Stop::Source(Source::External(kind, Vec::new())));
        if !self.is_open(&Fold::Outside(kind, Vec::new())) {
            return;
        }
        if let Some(lib) = self.outside_library(kind) {
            walk(self, kind, &lib.playlists, &[], out);
        }
    }

    pub fn move_source(&mut self, delta: i32) {
        let stops = self.stops();
        self.tree_follow = true;
        let here = match self.tree_cursor {
            Some(group) => Stop::Group(group),
            None if self.suggestions.open => Stop::Next,
            None if self.open_page().is_some() => {
                Stop::Page(self.open_page().unwrap_or(Page::Tagging))
            }
            None => Stop::Source(self.source.clone()),
        };
        let at = stops.iter().position(|s| *s == here).unwrap_or(0) as i64;
        let next = (at + i64::from(delta)).clamp(0, stops.len() as i64 - 1) as usize;
        match stops[next].clone() {
            Stop::Next => {
                if !self.suggestions.open {
                    self.retag.page = false;
                    self.list_page = None;
                    self.close_editor_page();
                    self.toggle_matching();
                }
                self.tree_cursor = None;
            }
            Stop::Page(page) => self.open_stop_page(page),
            Stop::Group(group) => {
                if self.suggestions.open {
                    self.toggle_matching();
                }
                self.addon_page = None;
                self.retag.page = false;
                self.list_page = None;
                self.close_editor_page();
                self.tree_cursor = Some(group);
            }
            Stop::Source(Source::External(kind, path)) => {
                self.selection.clear();
                self.open_outside(kind, path);
            }
            Stop::Source(source) => {
                self.selection.clear();
                self.show(source);
            }
        }
    }

    /// Opens or closes the row the tree encoder is on, when it holds more.
    pub fn toggle_tree_open(&mut self) {
        let fold = match (self.tree_cursor, &self.source) {
            (Some(Group::History), _) => return,
            (Some(group), _) => Fold::Group(group),
            (None, Source::Folder(dir)) => {
                let dir = dir.clone();
                let children = self
                    .subdirs
                    .entry(dir.clone())
                    .or_insert_with(|| subfolders(&dir));
                if children.is_empty() {
                    return;
                }
                Fold::Dir(dir)
            }
            (None, Source::External(kind @ Outside::Guest(_), at)) if at.is_empty() => {
                Fold::Outside(*kind, Vec::new())
            }
            (None, Source::External(kind, at)) => {
                let folder = self
                    .outside_library(*kind)
                    .and_then(|lib| node_at(lib, at))
                    .is_some_and(|n| matches!(n, ExternalNode::Folder { .. }));
                if !folder {
                    return;
                }
                Fold::Outside(*kind, at.clone())
            }
            _ => return,
        };
        let open = !self.is_open(&fold);
        self.folds.insert(fold.clone(), open);
        self.toggled = Some(fold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_folders_and_library_rows_start_open_the_rest_closed() {
        assert!(Fold::Group(Group::Playlists(1)).opens_by_default());
        assert!(Fold::Outside(Outside::Guest(1), Vec::new()).opens_by_default());
        assert!(Fold::Outside(Outside::Program(0), Vec::new()).opens_by_default());
        assert!(!Fold::Outside(Outside::Guest(1), vec![0]).opens_by_default());
        assert!(!Fold::Group(Group::Archive).opens_by_default());
        assert!(!Fold::Dir(PathBuf::from("/x")).opens_by_default());
    }
}
