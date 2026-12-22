//! The Trash page, shown in place of the track list where the trash is
//! Fades' own (iPhone, iPad): the deleted files in one table with when each
//! goes for good, Put Back and Delete Now, and Empty Trash over it.

use eframe::egui::{self, Ui};
use egui_extras::{Column, TableBuilder};

use super::sets_page::{cell, row_button};
use super::{Browser, ListPage};
use crate::i18n::tr;
use crate::toolkit::ink::{Ink, rich};
use crate::toolkit::{Button, Icon, Role, page};
use crate::trash::{self, Item, KeepFor, Reason, rules};
use crate::widgets::{self, Sorted};
use crate::wifi_sync::audio::size_text;

/// The table's columns, before the one with the buttons.
const HEADS: [&str; 3] = ["Name", "Deleted for good", "Size"];

/// An item's cells, under [`HEADS`].
fn cells(item: &Item, now_ms: u64, keep: KeepFor) -> [String; 3] {
    let name = match &item.reason {
        Reason::Deleted => item.name.clone(),
        Reason::Sharing { device } => {
            format!("{} ({} {device})", item.name, tr("removed by"))
        }
    };
    [
        name,
        rules::goes_text(item.deleted_ms, now_ms, keep),
        size_text(item.bytes),
    ]
}

/// What a row asked for this frame.
enum Pick {
    Back(String),
    Delete(String, String),
}

impl Browser {
    /// Shows the Trash page in place of the track list.
    pub(crate) fn open_trash_page(&mut self) {
        self.open_list_page(ListPage::Trash);
    }

    /// The page in the place of the track list.
    pub(super) fn trash_page(&mut self, ui: &mut Ui) {
        let held = self.trash.held();
        let mut empty = false;
        page::toolbar(
            ui,
            |_| {},
            |ui| {
                let button = Button::new(tr("Empty Trash")).role(Role::Danger);
                empty = ui.add_enabled(held.can_empty(), button).clicked();
            },
        );
        let pick = page::content(ui, |ui| self.trash_content(ui));
        let footer = match self.trash.listing.unreadable {
            0 => format!("{}. {}", held.text(), self.trash.listing.keep.line()),
            n => format!(
                "{}. {n} {}",
                held.text(),
                tr("more cannot be read and are left as they are.")
            ),
        };
        page::footer(ui, &footer, false, |_| {});
        if empty {
            self.ask_empty_trash();
        }
        match pick {
            Some(Pick::Back(id)) => self.put_back(vec![id]),
            Some(Pick::Delete(id, name)) => self.ask_delete_now(id, &name),
            None => {}
        }
    }

    fn trash_content(&self, ui: &mut Ui) -> Option<Pick> {
        if self.trash.listing.items.is_empty() {
            page::empty(ui, Icon::Trash, "The Trash is empty", None);
            return None;
        }
        let (row, keep, now_ms) = (self.row_height, self.trash.listing.keep, trash::now_ms());
        let width = ui.available_width();
        let narrow = width < super::track_list_page::NARROW;
        let busy = self.trash.held().busy;
        let mut pick = None;
        TableBuilder::new(ui)
            .id_salt("trash")
            .striped(true)
            .resizable(true)
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::initial(width * 0.4).clip(true))
            .column(Column::auto().clip(true))
            .column(Column::auto().clip(true))
            .column(Column::remainder())
            .header(row, |mut header| {
                for title in HEADS {
                    header.col(|ui| {
                        widgets::column_head(ui, tr(title), Sorted::No);
                    });
                }
                header.col(|_| {});
            })
            .body(|body| {
                let items = &self.trash.listing.items;
                body.rows(row, items.len(), |mut r| {
                    let item = &items[r.index()];
                    let [name, goes, size] = cells(item, now_ms, keep);
                    r.col(|ui| cell(ui, rich(name, Ink::Text).strong()));
                    for text in [goes, size] {
                        r.col(|ui| cell(ui, rich(text, Ink::Dim)));
                    }
                    r.col(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            if row_button(ui, (Icon::Undo, "Put Back"), Role::Plain, narrow) {
                                pick = Some(Pick::Back(item.id.clone()));
                            }
                            let delete = (Icon::Trash, "Delete Now");
                            if row_button(ui, delete, Role::Danger, narrow) {
                                pick = Some(Pick::Delete(item.id.clone(), item.name.clone()));
                            }
                        });
                    });
                });
            });
        pick
    }
}
