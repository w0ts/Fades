//! The Collection node of the left pane and its collections: one row per
//! collection, local ones first, then those other devices sent (read only). A
//! click switches a row on or off; a long press (or a right click) opens its
//! menu.

use eframe::egui::{self, Response, Ui};

use crate::collections::{CollectionAction, Collections};
use crate::i18n::tr;

use super::walk::{Fold, Group};
use super::{Browser, Source, SourceDrag};

/// The Collection node's fold, as the tree encoder and the saved state know it.
const FOLD: &str = "collections";

/// How long a press stays still before it counts as a long one.
const HOLD_SECS: f32 = 0.5;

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
            let label = self.collection_label();
            let selected = self.collection_selected();
            let collection =
                crate::widgets::tree_head_item(ui, selected, label).interact(egui::Sense::drag());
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
        });
    }

    /// The rows under the open Collection node: the local collections, then
    /// those other devices sent.
    pub(super) fn collection_rows(&mut self, ui: &mut Ui) {
        let collections = self.collections.list.clone();
        for (index, c) in collections.list().iter().enumerate() {
            let on = collections.is_active(index);
            let action = CollectionAction::Toggle(index);
            let menu = Some((&collections, index));
            self.collection_row(ui, &c.name, on, action, menu);
        }
        let names = self.synced_collection_names();
        if names.is_empty() {
            return;
        }
        crate::toolkit::text::caption(ui, tr("From other devices"));
        for name in names {
            let is_on = collections.synced_on(&name);
            let action = CollectionAction::ToggleSynced(name.clone());
            self.collection_row(ui, &name, is_on, action, None);
        }
    }

    /// One collection's row: a tick, its name; a click hands `action` to the
    /// app, and a long press is not a click but opens `menu` (the local
    /// collection's menu; a synced one has none).
    fn collection_row(
        &mut self,
        ui: &mut Ui,
        name: &str,
        on: bool,
        action: CollectionAction,
        menu: Option<(&Collections, usize)>,
    ) {
        let tick = if on { "✓" } else { "   " };
        let row = crate::widgets::tree_item(ui, false, format!("{tick}  {name}"));
        let long = long_press(ui, &row);
        if row.clicked() && !long {
            self.choose_collection(action);
        }
        let Some((collections, index)) = menu else {
            return;
        };
        let mut popup = egui::Popup::context_menu(&row);
        if long {
            popup = popup.open_memory(egui::SetOpenCommand::Bool(true));
        }
        popup.show(|ui| {
            crate::widgets::menu_look(ui);
            self.collection_menu(ui, collections, index);
        });
    }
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
