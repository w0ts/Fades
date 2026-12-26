//! The left pane's top-level items, drawn in the order the person chose,
//! and moved by dragging one by its header (a line shows where it lands).

use eframe::egui::{self, Response, Ui};

use crate::theme;
use crate::toolkit::Space;

use super::tree_order::{Place, Spans, drop_place, ordered, placed};
use super::{Browser, NextDrag, NodeDrag, SourceDrag, TargetDrag, TreeItemDrag, TreeNode};

/// The order of the pane's top-level items: as saved in the settings, made
/// whole, and the one a drag in the pane chose (for the settings to take).
#[derive(Debug)]
pub(super) struct TreeOrder {
    saved: Vec<TreeNode>,
    items: Vec<TreeNode>,
    moved: Option<Vec<TreeNode>>,
}

impl Default for TreeOrder {
    fn default() -> Self {
        Self {
            saved: Vec::new(),
            items: TreeNode::ORDER.to_vec(),
            moved: None,
        }
    }
}

/// Makes `response` (a top-level item's header) carry its item when
/// dragged, to move it in the pane.
pub(super) fn carries(response: &Response, item: TreeNode) {
    response
        .interact(egui::Sense::drag())
        .dnd_set_drag_payload(TreeItemDrag(item));
}

/// Makes `response` (an entry that opens what is not a list, such as an
/// add-on's page) carry `target` when dragged, for the favorites; an
/// add-on's page also moves its item in the pane.
pub(super) fn carries_target(response: &Response, target: crate::favorites::Target) {
    response
        .interact(egui::Sense::drag())
        .dnd_set_drag_payload(TargetDrag(target));
}

/// The top-level item being dragged, if any: by its header, or by a row
/// that carries its source, its page (or the Next row) for the favorites
/// as well.
fn dragged_item(ctx: &egui::Context) -> Option<TreeNode> {
    if let Some(drag) = egui::DragAndDrop::payload::<TreeItemDrag>(ctx) {
        return Some(drag.0);
    }
    if let Some(drag) = egui::DragAndDrop::payload::<TargetDrag>(ctx) {
        return match &drag.0 {
            crate::favorites::Target::Page(page) => Some(page.item()),
            _ => None,
        };
    }
    if egui::DragAndDrop::has_payload_of_type::<NextDrag>(ctx) {
        return Some(TreeNode::Next);
    }
    egui::DragAndDrop::payload::<SourceDrag>(ctx).and_then(|d| TreeNode::of_dragged(&d.0))
}

impl Browser {
    /// The order the settings keep (`saved`, as saved), made whole.
    pub fn set_tree_order(&mut self, saved: &[TreeNode]) {
        if self.tree_order.saved == saved {
            return;
        }
        self.tree_order.saved = saved.to_vec();
        self.tree_order.items = ordered(saved, &TreeNode::ORDER);
    }

    /// The order a drag in the pane chose, once, for the settings.
    pub fn take_moved_tree_order(&mut self) -> Option<Vec<TreeNode>> {
        self.tree_order.moved.take()
    }

    /// The pane's top-level items, top to bottom.
    pub(crate) fn tree_items(&self) -> &[TreeNode] {
        &self.tree_order.items
    }

    /// Every top-level item in its place, then the drop of a dragged one.
    pub(super) fn top_items(&mut self, ui: &mut Ui) {
        let mut spans = Vec::new();
        let mut after_page = false;
        for item in self.tree_order.items.clone() {
            // (A touch screen's rows are all equally far apart.)
            if item.is_page() && !after_page && !self.touch_sources() && self.page_shown(item) {
                ui.add_space(Space::L);
            }
            let top = ui.cursor().min.y;
            self.top_item(ui, item);
            let bottom = ui.cursor().min.y;
            if bottom > top {
                spans.push((item, top, bottom));
                after_page = item.is_page();
            }
        }
        self.drop_top_item(ui, &spans);
    }

    /// Whether a page's entry shows.
    fn page_shown(&self, item: TreeNode) -> bool {
        match item {
            TreeNode::AddonPages => !crate::addon::pages().is_empty(),
            other => self.shown(other) && self.item_holds(other),
        }
    }

    fn top_item(&mut self, ui: &mut Ui, item: TreeNode) {
        match item {
            TreeNode::Next => self.suggest_node(ui),
            TreeNode::Collections => {
                if self.collection_node(ui) {
                    super::tree::one_step_in(ui, |ui| self.collection_rows(ui));
                }
            }
            TreeNode::Playlists => self.playlists_section(ui),
            TreeNode::Guests => self.guests_tree(ui),
            TreeNode::Received => self.remote_section(ui, true),
            TreeNode::Computers => self.remote_section(ui, false),
            TreeNode::LibraryXml => self.library_xml_tree(ui),
            TreeNode::Overbridge => self.overbridge_section(ui),
            TreeNode::AddonPages => self.addon_entries(ui, crate::addon::pages()),
            TreeNode::TrackEditor => self.editor_entry(ui),
            // A part of History, not an item of its own.
            TreeNode::Archive => {}
            // (Other DJ programs have no place on a touch device.)
            TreeNode::DjSoftware if self.touch_sources() => {}
            empty if !self.item_holds(empty) => {}
            hideable if !self.shown(hideable) => {}
            TreeNode::Music => self.music_tree(ui),
            TreeNode::SampleSets => self.sets_node(ui),
            TreeNode::Recordings => self.recordings_node(ui),
            TreeNode::Sets => self.sets_entry(ui),
            TreeNode::Loops => self.loops_node(ui),
            TreeNode::History => self.history_tree(ui),
            TreeNode::Folders => self.folders_section(ui),
            TreeNode::DjSoftware => self.programs_tree(ui),
            TreeNode::Tagging => self.tagging_entry(ui),
            TreeNode::Duplicates => self.dupes_entry(ui),
            TreeNode::Trash => self.trash_entry(ui),
        }
    }

    /// While an item is dragged over the pane, a line where it would land;
    /// let go, it moves there.
    fn drop_top_item(&mut self, ui: &Ui, spans: &Spans) {
        let ctx = ui.ctx();
        let Some(item) = dragged_item(ctx) else {
            return;
        };
        let Some(pos) = pointer_pos(ctx) else {
            return;
        };
        if !ui.clip_rect().contains(pos) {
            return;
        }
        let Some((place, y)) = drop_place(spans, pos.y) else {
            return;
        };
        if ctx.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ctx);
            let order = placed(&self.tree_order.items, item, place);
            if order != self.tree_order.items {
                self.tree_order.items.clone_from(&order);
                self.tree_order.moved = Some(order);
            }
            return;
        }
        drop_line(ui, ui.clip_rect().x_range(), y);
    }

    /// While a playlist or folder is dragged over `row`, the row of list `node`, a line
    /// above or below it, where it would land; let go, it moves there.
    pub(super) fn drop_beside(&mut self, ui: &Ui, row: &Response, node: i64) {
        let ctx = ui.ctx();
        let Some(drag) = egui::DragAndDrop::payload::<NodeDrag>(ctx) else {
            return;
        };
        let Some(pos) = pointer_pos(ctx) else {
            return;
        };
        if drag.0 == node || !row.contains_pointer() {
            return;
        }
        let (place, y) = if pos.y < row.rect.center().y {
            (Place::Before(node), row.rect.top())
        } else {
            (Place::After(node), row.rect.bottom())
        };
        if crate::widgets::released::<NodeDrag>(row).is_some() {
            let parent = self.nodes.iter().find(|n| n.id == node);
            self.place_node(drag.0, parent.and_then(|n| n.parent), Some(place));
            return;
        }
        drop_line(ui, ui.clip_rect().x_range(), y);
    }
}

/// Where the pointer is; for a finger just lifted, where it was: it is gone
/// in the frame that lets go.
fn pointer_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    ctx.input(|i| i.pointer.interact_pos())
}

/// The line where what is dragged would land.
fn drop_line(ui: &Ui, across: egui::Rangef, y: f32) {
    let accent = theme::get(ui.ctx()).accent;
    ui.painter()
        .hline(across, y, egui::Stroke::new(2.0, accent));
}
