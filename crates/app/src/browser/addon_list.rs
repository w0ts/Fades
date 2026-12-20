//! A list an add-on keeps under its entry of the left pane, shown in the
//! track list as a playlist is: the library's tracks as everywhere, and a
//! row of its own, greyed, for each track the library has not. Two columns
//! are filled by the add-on (`BrowserColumn::OF_ADDONS`) and always shown
//! here, or, when the add-on names columns of its own, those
//! (`BrowserColumn::OWN`) in their place.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::{self, RichText, Ui, text::LayoutJob};
use fades_library::TrackRow;

use super::walk::{Fold, Group};
use super::{Browser, Source, SourceDrag, TreeNode, track_menu_view};
use crate::addon::{self, ListEntry, ListKey, ListRow, Page, PageKey, RowMark};
use crate::columns::BrowserColumn;
use crate::i18n::tr;
use crate::toolkit::{Icon, Space};
use crate::widgets::{self, StyledMenu};

/// The rows an add-on gave for its list `key`.
pub(super) struct AddonList {
    key: ListKey,
    rows: Arc<[ListRow]>,
    /// The titles of its own columns; empty for Sync and Quality.
    columns: Vec<String>,
}

impl AddonList {
    /// The columns the add-on fills in this list.
    fn filled(&self) -> &'static [BrowserColumn] {
        if self.columns.is_empty() {
            &BrowserColumn::OF_ADDONS
        } else {
            &BrowserColumn::OWN[..self.columns.len()]
        }
    }

    /// What `column` says of `row`, when the add-on fills it in this list.
    fn mark<'a>(&self, column: BrowserColumn, row: &'a ListRow) -> Option<&'a RowMark> {
        if self.columns.is_empty() {
            return match column {
                BrowserColumn::Sync => Some(&row.sync),
                BrowserColumn::Quality => Some(&row.quality),
                _ => None,
            };
        }
        let at = BrowserColumn::OWN.iter().position(|&c| c == column)?;
        let empty: &'a RowMark = empty_mark();
        (at < self.columns.len()).then(|| row.marks.get(at).unwrap_or(empty))
    }

    /// Its row at the place `n`.
    pub(super) fn row(&self, n: usize) -> Option<&ListRow> {
        self.rows.get(n)
    }
}

/// The mark of a column a row leaves empty.
fn empty_mark() -> &'static RowMark {
    static EMPTY: std::sync::OnceLock<RowMark> = std::sync::OnceLock::new();
    EMPTY.get_or_init(RowMark::default)
}

/// How `a` and `b` stand in an add-on's `column` of `list`; `None` for the others.
pub(super) fn compare(
    list: &AddonList,
    column: BrowserColumn,
    a: &ListRow,
    b: &ListRow,
) -> Option<Ordering> {
    let (a, b) = (list.mark(column, a)?, list.mark(column, b)?);
    let text = |m: &RowMark| m.text.to_lowercase();
    Some(
        a.order
            .total_cmp(&b.order)
            .then_with(|| text(a).cmp(&text(b))),
    )
}

/// A row the library has not, as the columns read it.
fn row_of(id: i64, row: &ListRow) -> TrackRow {
    TrackRow {
        id,
        path: row.file.clone(),
        title: row.title.clone(),
        artist: row.artist.clone(),
        album: row.album.clone(),
        duration_s: (row.duration_s > 0.0).then_some(row.duration_s),
        ..TrackRow::default()
    }
}

/// The fold of the add-on's entry `key`.
pub(super) fn group(key: &PageKey) -> Group {
    Group::Addon(egui::Id::unique(("addon-lists", &key.addon, &key.page)))
}

/// A list's name in the row's colour, then its marks in theirs.
fn name_and_marks(ui: &Ui, entry: &ListEntry) -> LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = LayoutJob::default();
    let format = |colour| egui::TextFormat::simple(font.clone(), colour);
    job.append(&entry.name, 0.0, format(egui::Color32::PLACEHOLDER));
    for (text, colour) in &entry.marks {
        job.append(text, Space::S, format(*colour));
    }
    job
}

impl Browser {
    /// Asks the add-on for the rows of its list while that is the one shown,
    /// and builds the list again when they changed. A list that is gone
    /// gives its place to the collection.
    pub(super) fn follow_addon_list(&mut self) {
        let Some(Source::Addon(key)) = self.lit_source() else {
            return;
        };
        let key = key.clone();
        let Some(rows) = addon::list_rows(&key) else {
            self.addon_list = None;
            self.show(Source::Collection);
            return;
        };
        let same = |l: &AddonList| l.key == key && Arc::ptr_eq(&l.rows, &rows);
        if !self.addon_list.as_ref().is_some_and(same) {
            let columns = addon::list_columns(&key);
            self.addon_list = Some(AddonList { key, rows, columns });
            self.recompute();
        }
    }

    /// Shows the list `key`, its entry unfolded. Asks the add-on for nothing:
    /// this may come from inside it, and the next frame asks.
    pub(crate) fn show_addon_list(&mut self, key: ListKey) {
        self.folds.insert(Fold::Group(group(&key.page)), true);
        self.toggled = Some(Fold::Group(group(&key.page)));
        self.show(Source::Addon(key));
    }

    /// The add-on's list shown, when it is one.
    pub(super) fn shown_addon_list(&self) -> Option<&AddonList> {
        let Source::Addon(key) = &self.source else {
            return None;
        };
        let list = self.addon_list.as_ref()?;
        (list.key == *key && !self.matching()).then_some(list)
    }

    /// The rows behind the list shown, when it is an add-on's.
    pub(super) fn addon_rows(&self) -> Option<&[ListRow]> {
        self.shown_addon_list().map(|l| &*l.rows)
    }

    /// The columns the add-on fills in the list shown; none in the others.
    pub(super) fn addon_columns(&self) -> &'static [BrowserColumn] {
        self.shown_addon_list().map_or(&[], AddonList::filled)
    }

    /// The columns to draw, those an add-on's list always shows among them.
    pub(crate) fn drawn_columns(&self) -> Vec<BrowserColumn> {
        self.shown_columns(self.columns.visible_with(self.addon_columns()))
    }

    /// The title of `column` over the list shown: an add-on names its own.
    pub(crate) fn column_title(&self, column: BrowserColumn) -> &str {
        let at = BrowserColumn::OWN.iter().position(|&c| c == column);
        at.and_then(|at| self.shown_addon_list()?.columns.get(at))
            .map_or_else(|| column.name(), String::as_str)
    }

    /// The track ids of the list `key`. A track the library has not gets an
    /// id by its place, so it keeps it while others come in.
    pub(super) fn list_addon(&mut self, key: &ListKey) -> Vec<i64> {
        let before = std::mem::take(&mut self.external);
        self.external_origin.clear();
        // Ids start over for each list: no mark of another list's row stays.
        self.cue_marks.borrow_mut().retain(|id, _| *id >= 0);
        let rows = self
            .addon_list
            .as_ref()
            .filter(|l| l.key == *key)
            .map_or_else(|| Arc::from([]), |l| Arc::clone(&l.rows));
        let mut ids = Vec::with_capacity(rows.len());
        for (n, row) in rows.iter().enumerate() {
            let own = -(n as i64) - 1;
            self.external.push(row_of(own, row));
            self.external_origin.push(None);
            ids.push(self.track_of_file(&row.file).unwrap_or(own));
        }
        self.forget_covers(&before);
        ids
    }

    /// Keeps what an add-on says its files were made from, by their path.
    pub(crate) fn keep_origins(&mut self, origins: HashMap<String, String>) {
        self.origins = origins;
    }

    /// The format the file `path` was made from, when an add-on told.
    pub(super) fn came_from(&self, path: &str) -> Option<&str> {
        self.origins.get(path).map(String::as_str)
    }

    /// The library's track with the file `path`.
    pub(crate) fn track_of_file(&self, path: &str) -> Option<i64> {
        self.by_path.get(path).copied()
    }

    /// Whether the row `id` stands for a track of an add-on's list that has
    /// no file yet.
    pub(super) fn addon_missing(&self, id: i64) -> bool {
        id < 0
            && matches!(self.source, Source::Addon(_))
            && self.row(id).is_none_or(|t| t.path.is_empty())
    }

    /// What an add-on's `column` says of the shown row `n`.
    pub(super) fn addon_mark(&self, column: BrowserColumn, n: usize) -> Option<&RowMark> {
        let list = self.shown_addon_list()?;
        list.mark(column, list.rows.get(*self.view_source.get(n)?)?)
    }

    /// What the add-on says of its list's entry `entry`, for the search.
    pub(super) fn addon_text(&self, entry: usize) -> Option<String> {
        let list = self.shown_addon_list()?;
        let row = list.rows.get(entry)?;
        let marks = list.filled().iter().filter_map(|&c| list.mark(c, row));
        Some(marks.map(|m| m.text.as_str()).collect::<Vec<_>>().join(" "))
    }

    /// Draws an add-on's column; false for the others.
    pub(super) fn addon_cell(&self, ui: &mut Ui, column: BrowserColumn, n: usize) -> bool {
        let Some(mark) = self.addon_mark(column, n) else {
            return false;
        };
        let label = ui.label(RichText::new(&mark.text).color(mark.colour));
        if !mark.tip.is_empty() {
            label.on_hover_text(&mark.tip);
        }
        true
    }

    /// What the add-on says over its list.
    pub(super) fn addon_bar(&mut self, ui: &mut Ui) {
        if let (Source::Addon(key), Some(_)) = (&self.source, self.addon_rows()) {
            addon::list_bar(key, ui);
        }
    }

    /// The selected rows as the add-on counts them, for its part of the
    /// right-click panel.
    pub(super) fn addon_selection(&self) -> Option<(ListKey, Vec<usize>)> {
        self.addon_rows()?;
        let Source::Addon(key) = &self.source else {
            return None;
        };
        Some((key.clone(), self.selected_entries()))
    }

    /// The right-click panel on a row of an add-on's list: the track list's
    /// own for a track with a file, then the add-on's entries. The one
    /// picked of those, by its place.
    pub(super) fn addon_panel(
        ui: &mut Ui,
        (key, rows): &(ListKey, Vec<usize>),
        panel: &track_menu_view::Panel,
        out: &mut track_menu_view::Out,
    ) -> Option<usize> {
        let entries = addon::rows_menu(key, rows);
        ui.horizontal_top(|ui| {
            if !panel.path.is_empty() {
                track_menu_view::show(ui, panel, out);
                if !entries.is_empty() {
                    ui.separator();
                }
            }
            if entries.is_empty() {
                return None;
            }
            let caption = addon::page(&key.page).map_or_else(String::new, |p| p.title);
            track_menu_view::page_column(ui, &caption, &entries)
        })
        .inner
    }

    /// An add-on's entry with lists: it opens and closes them, as PLAYLISTS
    /// does, with a + for a new one.
    pub(super) fn addon_lists(
        &mut self,
        ui: &mut Ui,
        key: &PageKey,
        page: &Page,
        lists: &[ListEntry],
    ) {
        let group = group(key);
        let fold = Fold::Group(group);
        let forced = self.forced_open(&fold);
        let hint = (!page.add_hint.is_empty()).then_some(page.add_hint.as_str());
        let salt = format!("addon/{}/{}", key.addon, key.page);
        let ((open, header), plus) = widgets::plus_row(ui, hint, |ui| {
            let (open, _) = widgets::fold_arrow(ui, &salt, forced);
            let header = widgets::tree_head_item_mark(
                ui,
                Some(page_mark(page)),
                page_work(page),
                &page.title,
            );
            (open, header.on_hover_text(&page.hint))
        });
        super::tree_items::carries(&header, TreeNode::AddonPages);
        self.folds.insert(fold.clone(), open);
        if header.clicked() {
            self.folds.insert(fold.clone(), !open);
            self.toggled = Some(fold);
        }
        if self.tree_cursor_on(group) {
            super::tree::mark_cursor(ui, header.rect);
        }
        header.styled_menu(|ui| addon::entry_menu(key, None, ui));
        if let Some(plus) = plus {
            egui::Popup::menu(&plus).show(|ui| addon::entry_menu(key, None, ui));
        }
        if open {
            super::tree::one_step_in(ui, |ui| {
                for entry in lists {
                    self.addon_list_entry(ui, key, entry);
                }
                if lists.is_empty() {
                    crate::toolkit::text::hint(ui, tr("No lists yet."));
                }
            });
        }
    }

    fn addon_list_entry(&mut self, ui: &mut Ui, page: &PageKey, entry: &ListEntry) {
        let source = Source::Addon(ListKey {
            page: page.clone(),
            list: entry.id.clone(),
        });
        let lit = self.lit_source() == Some(&source);
        let name = name_and_marks(ui, entry);
        let row = widgets::tree_item_with(ui, lit, Icon::Playlist, name)
            .interact(egui::Sense::drag())
            .on_hover_text(&entry.hint);
        row.dnd_set_drag_payload(SourceDrag(source.clone()));
        if row.clicked() {
            self.show(source);
        }
        row.styled_menu(|ui| addon::entry_menu(page, Some(&entry.id), ui));
    }
}

/// What stands before the title of an add-on's entry: its own icon, or a page's.
pub(super) fn page_mark(page: &Page) -> widgets::Mark<'_> {
    page.picture.as_ref().map_or_else(
        || widgets::Mark::Icon(page.icon.unwrap_or(Icon::File)),
        widgets::Mark::Picture,
    )
}

pub(super) fn page_work(page: &Page) -> widgets::Work {
    widgets::Work {
        running: page.running,
        dot: page.busy,
    }
}

#[cfg(test)]
impl Browser {
    /// Shows `source`, as a click on its row does (tests).
    pub(crate) fn show_source(&mut self, source: Source) {
        self.show(source);
    }

    pub(crate) fn source(&self) -> &Source {
        &self.source
    }

    /// Shows `column`, as its entry in the columns menu does (tests).
    pub(crate) fn show_column(&mut self, column: BrowserColumn) {
        assert!(self.column_offered(column), "{column:?} is in the menu");
        self.columns.set_shown(column, true);
    }

    /// Types `text` in the search box (tests).
    pub(crate) fn set_search(&mut self, text: &str) {
        text.clone_into(&mut self.search);
        self.recompute();
    }

    /// Clicks the header of `column` (tests).
    pub(crate) fn sort_by(&mut self, column: BrowserColumn) {
        self.sort = crate::columns::sort_clicked(&self.sort, column);
        self.recompute();
    }
}
