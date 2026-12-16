//! The Sets page, shown in place of the track list: the recorded sets in one
//! table (title, length, tracks, how many of them are missing). A click on a
//! row, or its Open, plays the set back; Track list shows what played when
//! (`track_list_page`); Delete removes it (the app asks first).

use std::path::PathBuf;

use eframe::egui::{self, Ui};
use egui_extras::{Column, TableBuilder};

use super::{Browser, BrowserAction, ListPage, SetListing};
use crate::i18n::tr;
use crate::toolkit::ink::{Ink, rich};
use crate::toolkit::{Button, Icon, Role, page};
use crate::widgets::{self, Sorted};

/// The table's columns, before the one with the buttons.
const HEADS: [&str; 4] = ["Title", "Length", "Tracks", "Missing"];

/// A set's cells: its title, its length (minutes:seconds), how many tracks
/// it plays and how many of them the library lacks (blank when none).
pub(super) fn cells(set: &SetListing) -> [String; 4] {
    let secs = set.length_s.max(0.0) as u64;
    let missing = if set.missing == 0 {
        String::new()
    } else {
        set.missing.to_string()
    };
    [
        set.title.clone(),
        format!("{}:{:02}", secs / 60, secs % 60),
        set.tracks.to_string(),
        missing,
    ]
}

/// The footer line: how many sets there are.
pub(super) fn summary(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => tr("1 recorded set.").to_owned(),
        n => format!("{n} {}", tr("recorded sets.")),
    }
}

/// A cell's text: not selectable, so a click on it falls to its row.
pub(super) fn cell(ui: &mut Ui, text: egui::RichText) {
    ui.add(egui::Label::new(text).selectable(false).truncate());
}

/// A row's button: its icon alone, named under the pointer, when the page is
/// too `narrow` for the texts of all of them.
pub(super) fn row_button(
    ui: &mut Ui,
    (icon, label): (Icon, &str),
    role: Role,
    narrow: bool,
) -> bool {
    if narrow {
        let button = Button::icon(icon).role(role);
        return ui.add(button).on_hover_text(tr(label)).clicked();
    }
    ui.add(Button::icon_text(icon, label).role(role)).clicked()
}

/// What a row asked for this frame.
enum Pick {
    Open(PathBuf),
    /// The set's track list, and its title.
    Tracks(PathBuf, String),
    Delete(PathBuf),
}

impl Browser {
    /// Shows the Sets page in place of the track list.
    pub(crate) fn open_sets_page(&mut self) {
        self.open_list_page(ListPage::Sets);
    }

    /// Shows a page with a table of its own in place of the track list.
    pub(super) fn open_list_page(&mut self, page: ListPage) {
        self.addon_page = None;
        self.close_editor_page();
        self.retag.page = false;
        self.dupes.page = false;
        self.suggestions.open = false;
        self.list_page = Some(page);
        self.track_list = None;
    }

    /// The page in the place of the track list.
    pub(super) fn sets_page(&mut self, ui: &mut Ui) {
        if self.track_list.is_some() {
            return self.track_list_page(ui);
        }
        page::header(ui, "Sets", "", |_| {});
        let pick = page::content(ui, |ui| self.sets_content(ui));
        page::footer(ui, &summary(self.performance_sets.len()), false, |_| {});
        match pick {
            Some(Pick::Open(path)) => self
                .tree_actions
                .push(BrowserAction::OpenPerformanceSet(path)),
            Some(Pick::Tracks(path, title)) => self.open_set_tracks(path, title),
            Some(Pick::Delete(path)) => self
                .tree_actions
                .push(BrowserAction::DeletePerformanceSet(path)),
            None => {}
        }
    }

    fn sets_content(&self, ui: &mut Ui) -> Option<Pick> {
        if self.performance_sets.is_empty() {
            page::empty(ui, Icon::Moves, "No recorded sets yet", None);
            return None;
        }
        self.sets_table(ui)
    }

    /// Every set in one table; what its row or buttons asked for.
    fn sets_table(&self, ui: &mut Ui) -> Option<Pick> {
        let row = self.row_height;
        let width = ui.available_width();
        let narrow = width < super::track_list_page::NARROW;
        let mut pick = None;
        let mut builder = TableBuilder::new(ui)
            .id_salt("performance-sets")
            .striped(true)
            .resizable(true)
            .sense(egui::Sense::click())
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::initial(width * 0.4).clip(true));
        for _ in 1..HEADS.len() {
            builder = builder.column(Column::auto().clip(true));
        }
        builder
            .column(Column::remainder())
            .header(row, |mut header| {
                for title in HEADS {
                    header.col(|ui| {
                        widgets::column_head(ui, tr(title), Sorted::No);
                    });
                }
                header.col(|_| {});
            })
            .body(|mut body| {
                for set in &self.performance_sets {
                    let [title, length, tracks, missing] = cells(set);
                    body.row(row, |mut r| {
                        r.col(|ui| cell(ui, rich(title, Ink::Text).strong()));
                        for text in [length, tracks] {
                            r.col(|ui| cell(ui, rich(text, Ink::Dim)));
                        }
                        r.col(|ui| cell(ui, rich(missing, Ink::Warn)));
                        r.col(|ui| {
                            if row_button(ui, (Icon::Play, "Open"), Role::Plain, narrow) {
                                pick = Some(Pick::Open(set.path.clone()));
                            }
                            // Never the icon alone: it would not say what it is.
                            let list = (Icon::Clock, "Track list");
                            if row_button(ui, list, Role::Plain, false) {
                                pick = Some(Pick::Tracks(set.path.clone(), set.title.clone()));
                            }
                            let delete = (Icon::Trash, "Delete");
                            if row_button(ui, delete, Role::Danger, narrow) {
                                pick = Some(Pick::Delete(set.path.clone()));
                            }
                        });
                        if pick.is_none() && r.response().clicked() {
                            pick = Some(Pick::Open(set.path.clone()));
                        }
                    });
                }
            });
        pick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(length_s: f64, tracks: usize, missing: usize) -> SetListing {
        SetListing {
            path: PathBuf::from("/s/a.fset"),
            title: "Friday".into(),
            length_s,
            tracks,
            missing,
        }
    }

    #[test]
    fn a_sets_cells_say_its_length_tracks_and_what_is_missing() {
        assert_eq!(
            cells(&listing(3725.6, 12, 2)),
            ["Friday", "62:05", "12", "2"].map(String::from)
        );
        assert_eq!(
            cells(&listing(-1.0, 0, 0)),
            ["Friday", "0:00", "0", ""].map(String::from)
        );
    }

    #[test]
    fn the_footer_counts_the_sets() {
        assert_eq!(summary(0), "");
        assert_eq!(summary(1), "1 recorded set.");
        assert_eq!(summary(3), "3 recorded sets.");
    }
}
