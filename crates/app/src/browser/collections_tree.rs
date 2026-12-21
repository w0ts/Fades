//! The Collection node of the left pane and its collections: one row per
//! collection, local ones first, then those other devices sent (read only). A
//! click switches a row on or off; a long press (or a right click) opens its
//! menu.

use eframe::egui::{self, Response, Ui};

use crate::collections::{CollectionAction, Collections};
use crate::favorites::Target;
use crate::i18n::tr;
use crate::toolkit::Icon;

use super::walk::{Fold, Group};
use super::{Browser, BrowserAction, Source, SourceDrag};

/// The Collection node's fold, as the tree encoder and the saved state know it.
const FOLD: &str = "collections";

/// How long a press stays still before it counts as a long one.
const HOLD_SECS: f32 = 0.5;

/// What a click on a row under Collection does.
pub(super) enum RowAction {
    /// A collection's choice, for the app.
    Collection(CollectionAction),
    /// The guest drive (its volume name) joins the Collection list (`true`)
    /// or leaves it.
    Guest(String, bool),
}

impl Browser {
    /// The Collection node, one row like PLAYLISTS: an arrow that opens or
    /// closes the list of collections, the label (a click shows the active
    /// collections' tracks; its menu switches and edits the collections,
    /// above the list's own entries) and a + that makes a collection.
    /// Returns whether the list is open.
    pub(super) fn collection_node(&mut self, ui: &mut Ui) -> bool {
        let group = Group::Caption(FOLD);
        let fold = Fold::Group(group);
        let forced = self.forced_open(&fold);
        let ((open, arrow), plus) = crate::widgets::plus_row(ui, Some("New collection…"), |ui| {
            let (open, arrow) = crate::widgets::fold_arrow(ui, FOLD, forced);
            // The active collections' names: its hover text and the rows under it.
            let label = tr("Collections");
            let selected = self.collection_selected();
            let icon = crate::toolkit::Icon::Crate;
            let collection = crate::widgets::tree_head_item_with(ui, selected, icon, label)
                .interact(egui::Sense::drag())
                .on_hover_text(self.collection_title());
            crate::widgets::arrow_over_selected_bar(ui, &collection, open, selected);
            self.collection_label_actions(ui, &collection);
            (open, arrow)
        });
        if plus.is_some_and(|plus| plus.clicked()) {
            self.name_collection(None);
        }
        if self.tree_cursor_on(group) {
            super::tree::mark_cursor(ui, arrow.rect);
        }
        self.folds.insert(fold, open);
        open
    }

    /// What the label does: a click shows the collections' tracks, a drag
    /// carries the source, the menu opens on a right click, a mouse hold or
    /// a touch long press (ticking collections keeps it open; its other
    /// entries close it themselves).
    fn collection_label_actions(&mut self, ui: &mut Ui, collection: &Response) {
        collection.dnd_set_drag_payload(SourceDrag(Source::Collection));
        let long = long_press(ui, collection);
        if collection.clicked() && !long {
            self.show(Source::Collection);
        }
        let mut popup = egui::Popup::context_menu(collection)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        if long {
            popup = popup.open_memory(egui::SetOpenCommand::Bool(true));
        }
        popup.show(|ui| {
            crate::widgets::menu_look(ui);
            self.collections_menu(ui);
            ui.separator();
            self.node_menu(ui, None);
            // Outside macOS, where no menu bar has them.
            #[cfg(not(target_os = "macos"))]
            {
                ui.separator();
                self.import_menu(ui);
            }
        });
    }

    /// The rows under the open Collection node: the collections on this
    /// device, a shared one marked by the share icon after its name, then
    /// the guest drives plugged in (no menu: their tracks only join the
    /// list or leave it).
    pub(super) fn collection_rows(&mut self, ui: &mut Ui) {
        let collections = self.collections.list.clone();
        for (index, c) in collections.list().iter().enumerate() {
            if collections.hidden_row(index, self.collections.first_holds) {
                continue;
            }
            let on = collections.is_active(index);
            let action = RowAction::Collection(CollectionAction::Toggle(index));
            let menu = Some((&collections, index));
            let row = self.collection_row(ui, (Icon::Crate, &c.name), on, action, menu);
            super::tree_items::carries_target(&row, Target::CollectionOf(c.id.clone()));
            if !c.shared_with.is_empty() {
                crate::widgets::tree_trailing_icon(ui, &row, Icon::Share);
            }
        }
        for (_, label, name, on) in self.collection_guests() {
            let target = Target::GuestCollection(name.clone());
            let action = RowAction::Guest(name, !on);
            let row = self.collection_row(ui, (Icon::Drive, &label), on, action, None);
            super::tree_items::carries_target(&row, target);
        }
    }

    /// Hands a row's click to the app.
    pub(super) fn choose_row(&mut self, action: RowAction) {
        match action {
            RowAction::Collection(action) => self.choose_collection(action),
            RowAction::Guest(name, on) => self
                .tree_actions
                .push(BrowserAction::GuestCollection { name, on }),
        }
    }

    /// One collection's row: its icon, a tick, its name (`(icon, name)`); a
    /// click hands `action` to the app, and a long press is not a click but
    /// opens `menu` (the local collection's menu; a guest has none). Returns
    /// the row.
    fn collection_row(
        &mut self,
        ui: &mut Ui,
        (icon, name): (Icon, &str),
        on: bool,
        action: RowAction,
        menu: Option<(&Collections, usize)>,
    ) -> egui::Response {
        let text = collection_text(ui, name, on);
        let row = crate::widgets::tree_item_with(ui, false, icon, text);
        let long = long_press(ui, &row);
        if row.clicked() && !long {
            self.choose_row(action);
        }
        let Some((collections, index)) = menu else {
            return row;
        };
        let mut popup = egui::Popup::context_menu(&row);
        if long {
            popup = popup.open_memory(egui::SetOpenCommand::Bool(true));
        }
        popup.show(|ui| {
            crate::widgets::menu_look(ui);
            self.collection_menu(ui, collections, index);
        });
        row
    }
}

/// A collection row's text: a tick, then its name. A collection that is off
/// keeps the tick's room (its name lines up with the others') and shows its
/// name dimmed.
fn collection_text(ui: &Ui, name: &str, on: bool) -> egui::text::LayoutJob {
    use crate::toolkit::ink::{Ink, rich};
    let (tick, label) = if on {
        (rich("✓  ", Ink::Text), rich(name, Ink::Text))
    } else {
        let hidden = egui::RichText::new("✓  ").color(egui::Color32::TRANSPARENT);
        (hidden, rich(name, Ink::Faint))
    };
    let mut job = egui::text::LayoutJob::default();
    for part in [tick, label] {
        part.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Style(egui::TextStyle::Button),
            egui::Align::Center,
        );
    }
    job
}

/// Whether the press on `row` has stayed still for [`HOLD_SECS`], or ended
/// this frame after doing so (that release is no click). A touch screen's
/// long press is a secondary click already; this is the mouse's.
pub(super) fn long_press(ui: &Ui, row: &Response) -> bool {
    let ctx = ui.ctx();
    let id = row.id.with("long_press");
    let down = row.is_pointer_button_down_on();
    let held = ctx.input(|i| {
        i.pointer.primary_down()
            && !i.pointer.is_decidedly_dragging()
            && i.pointer
                .press_start_time()
                .is_some_and(|t| i.time - t >= f64::from(HOLD_SECS))
    });
    if down && held {
        ctx.data_mut(|d| d.insert_temp(id, true));
    } else if down {
        ctx.request_repaint_after_secs(HOLD_SECS / 2.0);
    }
    let fired = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if !down {
        ctx.data_mut(|d| d.remove_temp::<bool>(id));
    }
    fired || (down && held)
}
