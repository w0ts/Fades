//! The Overbridge snapshots in the right pane, in place of the track list:
//! all of them (a click on OVERBRIDGE) or one device type's (a click on its
//! folder), one row each with what the snapshot is. A click on a heading
//! sorts by it; a click on a row picks it; a row is dragged onto an
//! Overbridge deck to load it and has the left pane's menu. A double click
//! does nothing: loading always goes through a drop or the menu, so a box's
//! project is never replaced by a stray click.

use eframe::egui::{self, Ui};
use egui_extras::{Column as TableColumn, TableBuilder};

use super::Browser;
use super::sets_page::cell;
use crate::i18n::tr;
use crate::snapshots::listing::{self, Column};
use crate::snapshots::{Entry, SnapshotDrag, rules};
use crate::toolkit::Icon;
use crate::toolkit::ink::{Ink, rich};
use crate::toolkit::page;
use crate::widgets::{self, Sorted, StyledMenu};

/// The footer line: how many snapshots the page lists.
fn summary(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => tr("1 snapshot.").to_owned(),
        n => format!("{n} {}", tr("snapshots.")),
    }
}

/// A row's cells, under [`Column::ALL`].
fn cells(e: &Entry) -> [String; 7] {
    let saved = fades_library::clock::LocalTime::from_unix(e.meta.saved_at);
    [
        e.name.clone(),
        e.device_type.clone(),
        e.meta.model.clone(),
        listing::firmware_text(e),
        e.meta.project_name.clone(),
        listing::saved_text(saved),
        crate::wifi_sync::audio::size_text(e.meta.bytes),
    ]
}

impl Browser {
    /// The snapshots the page lists, in its order.
    fn listed_rows(&self) -> Vec<Entry> {
        listing::rows(
            &self.overbridge.entries,
            self.overbridge.listed.as_deref(),
            self.overbridge.sort,
        )
        .into_iter()
        .cloned()
        .collect()
    }

    #[cfg(test)]
    pub(crate) fn listed_snapshots(&self) -> Vec<std::path::PathBuf> {
        self.listed_rows().into_iter().map(|e| e.path).collect()
    }

    /// The page in the place of the track list.
    pub(super) fn snapshots_page(&mut self, ui: &mut Ui) {
        let listed = self.overbridge.listed.clone();
        let rows = self.listed_rows();
        page::header(ui, listed.as_deref().unwrap_or("Overbridge"), "", |_| {});
        page::content(ui, |ui| {
            if rows.is_empty() {
                page::empty(ui, Icon::Sequencer, "No snapshots yet", None);
            } else {
                self.snapshots_table(ui, &rows);
            }
        });
        page::footer(ui, &summary(rows.len()), false, |_| {});
    }

    fn snapshots_table(&mut self, ui: &mut Ui, rows: &[Entry]) {
        let row = self.row_height;
        let width = ui.available_width();
        let mut builder = TableBuilder::new(ui)
            .id_salt("overbridge-snapshots")
            .striped(true)
            .resizable(true)
            .sense(egui::Sense::click_and_drag())
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(TableColumn::initial(width * 0.25).clip(true));
        for _ in 1..Column::ALL.len() {
            builder = builder.column(TableColumn::auto().clip(true));
        }
        builder
            .column(TableColumn::remainder())
            .header(row, |mut header| {
                for column in Column::ALL {
                    header.col(|ui| self.snapshot_head(ui, column));
                }
                header.col(|_| {});
            })
            .body(|body| {
                body.rows(row, rows.len(), |mut r| {
                    let entry = &rows[r.index()];
                    r.set_selected(self.overbridge.picked.as_ref() == Some(&entry.path));
                    let [name, rest @ ..] = cells(entry);
                    r.col(|ui| cell(ui, rich(name, Ink::Text).strong()));
                    for text in rest {
                        r.col(|ui| cell(ui, rich(text, Ink::Dim)));
                    }
                    r.col(|ui| {
                        if rules::untried(entry.meta.usb_pid) {
                            cell(ui, rich(tr("Untried"), Ink::Warn));
                        }
                    });
                    self.snapshot_row_response(&r.response(), entry);
                });
            });
    }

    /// A heading: its name, the arrow when it sorts, a click sorts by it.
    fn snapshot_head(&mut self, ui: &mut Ui, column: Column) {
        let sort = self.overbridge.sort;
        let sorted = if sort.column == column {
            Sorted::First(sort.ascending)
        } else {
            Sorted::No
        };
        widgets::column_head(ui, tr(column.title()), sorted);
        // The whole cell reacts, not only the text.
        let zone = ui
            .interact(
                ui.max_rect(),
                egui::Id::unique(("snapshot-head", column.title())),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if zone.clicked() {
            self.overbridge.sort = listing::clicked(sort, column);
        }
    }

    /// What a row does: a click picks it, a drag carries it to a deck, a
    /// secondary click opens its menu.
    fn snapshot_row_response(&mut self, response: &egui::Response, entry: &Entry) {
        if response.clicked() || response.secondary_clicked() {
            self.overbridge.picked = Some(entry.path.clone());
        }
        let untried = if rules::untried(entry.meta.usb_pid) {
            format!("\n{}", tr("Not tried on this box yet"))
        } else {
            String::new()
        };
        let response = response.clone().on_hover_text(format!(
            "{}{untried}",
            tr("Drag it onto an Overbridge deck of the same box to load it")
        ));
        if response.drag_started() {
            response.dnd_set_drag_payload(SnapshotDrag(entry.path.clone()));
        }
        response.styled_menu(|ui| self.snapshot_menu(ui, entry));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshots::fsnap::Meta;

    #[test]
    fn the_footer_counts_the_snapshots() {
        assert_eq!(summary(0), "");
        assert_eq!(summary(1), "1 snapshot.");
        assert_eq!(summary(4), "4 snapshots.");
    }

    #[test]
    fn a_rows_cells_say_what_the_snapshot_is() {
        let e = Entry {
            device_type: "Wishes".into(),
            name: "Live".into(),
            path: "/s/Wishes/Live.fsnap".into(),
            meta: Meta {
                model: "Digitone II".into(),
                firmware: "wishes".into(),
                wishes_version: "0.9".into(),
                project_name: "SET A".into(),
                bytes: 2_500_000,
                ..Meta::default()
            },
        };
        let [name, kind, model, firmware, project, _, size] = cells(&e);
        assert_eq!(
            [name, kind, model, firmware, project, size],
            [
                "Live",
                "Wishes",
                "Digitone II",
                "Wishes 0.9",
                "SET A",
                "2.5 MB"
            ]
            .map(String::from)
        );
    }
}
