//! Preferences' Library nodes: one folded list of the left pane's top-level
//! items in the pane's order, each row with its show tick (when it may be
//! hidden) and the buttons that move it up or down; Reset order under it.

use eframe::egui::{self, Ui};

use crate::browser::TreeNode;
use crate::browser::tree_order::{ordered, stepped};
use crate::i18n::tr;
use crate::toolkit::{Button, Space, text};

use super::{Settings, search};

/// What a row's buttons ask.
enum Move {
    Step(TreeNode, bool),
    Reset,
}

pub(super) fn library_nodes(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "Library nodes");
    let order = ordered(&s.tree_order, &TreeNode::ORDER);
    // A feature that is off takes its nodes with it: no tick to bring back.
    // (The Trash shows by itself, where it is the app's own and not empty.)
    let off = s.features.tree_nodes(&[TreeNode::Trash]);
    // Open while the search collects the page's words, so the names are found.
    let open = search::collecting(ui).then_some(true);
    egui::CollapsingHeader::new(tr("Nodes"))
        .id_salt("library-nodes-order")
        .default_open(false)
        .open(open)
        .show(ui, |ui| node_rows(ui, s, &order, &off));
}

/// The nodes shown, each with its tick and its up and down buttons, and
/// Reset order.
fn node_rows(ui: &mut Ui, s: &mut Settings, order: &[TreeNode], off: &[TreeNode]) {
    let offered = |item: &TreeNode| !off.contains(item);
    let first = order.iter().position(offered);
    let last = order.iter().rposition(offered);
    let mut chosen = None;
    egui::Grid::new("library nodes")
        .num_columns(3)
        .spacing(Space::DENSE)
        .show(ui, |ui| {
            for (i, &item) in order.iter().enumerate() {
                if !offered(&item) {
                    continue;
                }
                show_tick(ui, s, item, item.name());
                if let Some(up) = step_buttons(ui, first < Some(i), Some(i) < last) {
                    chosen = Some(Move::Step(item, up));
                }
                ui.end_row();
                // The archive is History's: its tick right under it, no arrows.
                if item == TreeNode::History {
                    ui.horizontal(|ui| {
                        ui.add_space(Space::L);
                        show_tick(ui, s, TreeNode::Archive, TreeNode::Archive.name());
                    });
                    ui.end_row();
                }
            }
        });
    if ui
        .add_enabled(!s.tree_order.is_empty(), Button::new(tr("Reset order")))
        .on_hover_text(tr("Put the nodes back in their first order"))
        .clicked()
    {
        chosen = Some(Move::Reset);
    }
    match chosen {
        Some(Move::Step(item, up)) => s.tree_order = stepped_past(order, item, up, off),
        Some(Move::Reset) => s.tree_order.clear(),
        None => {}
    }
    text::note(
        ui,
        tr(
            "Untick a node to hide it from LIBRARY; nothing is deleted. Move a node with its arrows here, or drag it by its name in the pane.",
        ),
    );
}

/// `order` with `item` one step up or down among the nodes the page shows:
/// past those in `off`, which keep their places.
fn stepped_past(order: &[TreeNode], item: TreeNode, up: bool, off: &[TreeNode]) -> Vec<TreeNode> {
    let at = |o: &[TreeNode]| o.iter().position(|n| *n == item);
    let mut out = order.to_vec();
    loop {
        let Some(from) = at(&out) else { return out };
        let over = if up {
            from.checked_sub(1)
        } else {
            Some(from + 1)
        }
        .and_then(|n| out.get(n).copied());
        out = stepped(&out, item, up);
        if !over.is_some_and(|n| off.contains(&n)) {
            return out;
        }
    }
}

/// The node's show tick; a node that always shows has it ticked, greyed.
fn show_tick(ui: &mut Ui, s: &mut Settings, node: TreeNode, name: &str) {
    if !node.hideable() {
        ui.add_enabled_ui(false, |ui| search::check(ui, &mut true, name));
        return;
    }
    if node == TreeNode::TrackEditor {
        search::check(ui, &mut s.show_track_editor, name);
        return;
    }
    let mut shown = !s.hidden_tree_nodes.contains(&node);
    if search::check(ui, &mut shown, name).changed() {
        s.hidden_tree_nodes.retain(|n| *n != node);
        if !shown {
            s.hidden_tree_nodes.push(node);
        }
    }
}

/// The up and down buttons of a row: `Some(true)` when up is clicked,
/// `Some(false)` when down is.
fn step_buttons(ui: &mut Ui, up: bool, down: bool) -> Option<bool> {
    let mut clicked = None;
    if ui
        .add_enabled(up, Button::new("▲"))
        .on_hover_text(tr("Move up"))
        .clicked()
    {
        clicked = Some(true);
    }
    if ui
        .add_enabled(down, Button::new("▼"))
        .on_hover_text(tr("Move down"))
        .clicked()
    {
        clicked = Some(false);
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_steps_past_the_ones_the_page_does_not_show() {
        use TreeNode as N;
        let order = [N::Recordings, N::Loops, N::SampleSets, N::History];
        let off = [N::Loops, N::SampleSets];
        assert_eq!(
            stepped_past(&order, N::History, true, &off),
            [N::History, N::Recordings, N::Loops, N::SampleSets]
        );
        assert_eq!(
            stepped_past(&order, N::Recordings, false, &off),
            [N::Loops, N::SampleSets, N::History, N::Recordings]
        );
        assert_eq!(stepped_past(&order, N::Recordings, true, &off), order);
        assert_eq!(stepped_past(&order, N::History, false, &off), order);
    }
}
