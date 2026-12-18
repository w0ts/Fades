//! The library tracks an add-on's page lists, taken as the list shown while
//! that page is open: the controllers' browse and load buttons, the arrow
//! keys and the right-click panel act on them as on the track list's own.

use eframe::egui::{self, Ui};

use super::Browser;
use super::track_menu_view::{self, Out, Panel};
use crate::addon::{PageKey, PageTracks};
use crate::toolkit::Icon;

/// A page's list, and what it stands in front of.
pub(super) struct PageList {
    key: PageKey,
    tracks: PageTracks,
    /// The track list's selection, put back when the page is left.
    before: (Vec<i64>, Option<i64>),
}

impl Browser {
    /// The open page's tracks; `None` when the track list is the one shown.
    pub(super) fn page_tracks(&self) -> Option<&PageTracks> {
        self.page_list
            .as_ref()
            .filter(|list| self.addon_page.as_ref() == Some(&list.key))
            .map(|list| &list.tracks)
    }

    /// Takes what the open page lists now. The row the app moved the cursor
    /// to since the last call, if it did: the page goes there.
    pub(crate) fn list_page_tracks(&mut self, tracks: PageTracks) -> Option<usize> {
        let key = self.addon_page.clone()?;
        self.settle_page_list();
        let Some(list) = &mut self.page_list else {
            let before = self.remember_selection();
            self.take_page_tracks(key, tracks, before);
            return None;
        };
        let cursor = self.selection.cursor();
        if list.tracks.ids == tracks.ids && list.tracks.cursor != cursor {
            list.tracks.cursor = cursor;
            list.tracks.selected = self.selection.rows().collect();
            return cursor;
        }
        if list.tracks != tracks {
            let before = std::mem::take(&mut list.before);
            self.take_page_tracks(key, tracks, before);
        }
        None
    }

    fn take_page_tracks(
        &mut self,
        key: PageKey,
        tracks: PageTracks,
        before: (Vec<i64>, Option<i64>),
    ) {
        self.view.clone_from(&tracks.ids);
        self.view_source = (0..self.view.len()).collect();
        self.selection.clear();
        for &row in &tracks.selected {
            self.selection.toggle(row);
        }
        match tracks.cursor {
            Some(row) => self.selection.set_cursor(row),
            None => self.selection.drop_cursor(),
        }
        self.page_list = Some(PageList {
            key,
            tracks,
            before,
        });
    }

    /// The track list again, as it was, once the page that listed its own
    /// tracks is left.
    pub(super) fn settle_page_list(&mut self) {
        if self.page_list.is_none() || self.page_tracks().is_some() {
            return;
        }
        if let Some(list) = self.page_list.take() {
            self.recompute();
            self.restore_selection(&list.before.0, list.before.1);
        }
    }

    /// The row `delta` steps lead to while no track is selected: from where
    /// the page's cursor stands between two tracks, else to an end.
    pub(super) fn row_without_cursor(&self, delta: i32) -> usize {
        let last = self.view.len().saturating_sub(1);
        match self.page_tracks().map(|tracks| tracks.next as i64) {
            None if delta == i32::MAX => last,
            None => 0,
            Some(next) => {
                let row = next + i64::from(delta) - i64::from(delta > 0);
                row.clamp(0, last as i64) as usize
            }
        }
    }

    /// The library's track with the file `path`.
    pub(crate) fn track_of_file(&self, path: &str) -> Option<i64> {
        self.by_path.get(path).copied()
    }

    /// The right-click panel on a page's row: the track list's, for a row
    /// with the library track `id`, then the page's own `entries` under
    /// `caption`. The entry picked, by its place.
    pub(crate) fn page_track_menu(
        &mut self,
        response: &egui::Response,
        id: Option<i64>,
        deck_count: usize,
        (caption, entries): (&str, &[(Icon, String)]),
    ) -> Option<usize> {
        let (mut pending, mut actions, mut picked) = (Vec::new(), Vec::new(), None);
        crate::widgets::panel_menu(response, |ui| {
            ui.horizontal_top(|ui| {
                let mut out = Out {
                    pending: &mut pending,
                    actions: &mut actions,
                };
                let shown = id.is_some_and(|id| self.track_panel(ui, id, deck_count, &mut out));
                if shown && !entries.is_empty() {
                    ui.separator();
                }
                if !entries.is_empty() {
                    picked = track_menu_view::page_column(ui, caption, entries);
                }
            });
        });
        for p in pending {
            self.apply(p);
        }
        self.tree_actions.extend(actions);
        picked
    }

    /// The track list's panel for track `id`; false when it is gone.
    fn track_panel(&self, ui: &mut Ui, id: i64, deck_count: usize, out: &mut Out) -> bool {
        let Some(track) = self.row(id) else {
            return false;
        };
        let panel = Panel {
            facts: self.menu_facts(id, &track.path, deck_count, None),
            shown: id,
            path: &track.path,
            rating: track.rating,
            color: track.color,
        };
        track_menu_view::show(ui, &panel, out);
        true
    }
}

#[cfg(test)]
impl Browser {
    /// Opens the add-on page `key`, as a click on its entry does (tests).
    pub(crate) fn open_addon_page(&mut self, key: PageKey) {
        self.addon_page = Some(key);
    }
}
