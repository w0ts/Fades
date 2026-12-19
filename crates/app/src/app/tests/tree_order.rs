//! The order of the left pane's top-level items: saved in the settings,
//! drawn and walked in it, moved in Preferences or by a drag in the pane.

use eframe::egui::{self, Pos2, Rect};
use egui::epaint::ClippedShape;
use fades_library::NodeKind;

use super::Harness;
use super::cues::{click, frame_with, texts};
use super::layout::themed;
use crate::browser::{TrackDrag, TreeNode};
use crate::prefs::Page;

pub(super) fn pane(h: &Harness) -> Rect {
    Rect::from_min_max(
        Pos2::ZERO,
        egui::pos2(h.app.browser.kept_left_width(), h.screen.y),
    )
}

/// The first painted text starting with `start` inside `area`.
pub(super) fn text_in(shapes: &[ClippedShape], area: Rect, start: &str) -> Rect {
    texts(shapes)
        .into_iter()
        .find(|(t, r)| t.starts_with(start) && area.contains(r.center()))
        .map_or_else(|| panic!("{start} is drawn"), |(_, r)| r)
}

/// The pane drawn, the tops of the texts starting with `starts`.
fn tops(h: &mut Harness, starts: &[&str]) -> Vec<f32> {
    h.frame();
    let shapes = frame_with(h, Vec::new());
    let area = pane(h);
    starts
        .iter()
        .map(|s| text_in(&shapes, area, s).top())
        .collect()
}

fn assert_top_to_bottom(h: &mut Harness, starts: &[&str]) {
    let ys = tops(h, starts);
    assert!(
        ys.windows(2).all(|w| w[0] < w[1]),
        "{starts:?} top to bottom: {ys:?}"
    );
}

pub(super) fn press(at: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Presses at `from`, slides to `to` in small steps and lets go there.
pub(super) fn drag_and_drop(h: &mut Harness, from: Pos2, to: Pos2) {
    frame_with(h, vec![egui::Event::PointerMoved(from)]);
    frame_with(h, vec![press(from, true)]);
    for step in 1..=10 {
        let at = from.lerp(to, step as f32 / 10.0);
        frame_with(h, vec![egui::Event::PointerMoved(at)]);
    }
    frame_with(h, vec![press(to, false)]);
    h.frame();
}

#[test]
fn a_saved_order_draws_the_pane_and_leads_the_encoder_in_it() {
    let mut h = themed("tree-order-saved");
    h.screen = egui::vec2(1500.0, 2400.0);
    h.app.browser.fill_empty_items();
    h.app.settings.tree_order = vec![TreeNode::Loops, TreeNode::History, TreeNode::Next];
    h.frame();
    assert_eq!(
        h.app.browser.tree_items()[..3],
        [TreeNode::Loops, TreeNode::History, TreeNode::Playlists],
        "the items not saved follow the one they follow by default"
    );
    assert_top_to_bottom(
        &mut h,
        &[
            "Loops",
            "History",
            "PLAYLISTS",
            "Tagging",
            "Next",
            "Collections",
        ],
    );
    // The encoder: the Next row stands right under the Track Editor now.
    assert!(!h.app.browser.suggestions.open);
    h.app.browser.move_source(-1);
    assert!(h.app.browser.suggestions.open, "above Collection, Next");
    h.app.browser.move_source(-1);
    assert!(
        h.app.browser.editor_page_open(),
        "above Next, the Track Editor"
    );
}

#[test]
fn moving_an_item_up_in_preferences_moves_it_in_the_pane() {
    let mut h = themed("tree-order-prefs");
    h.screen = egui::vec2(1500.0, 2400.0);
    h.app.browser.fill_empty_items();
    assert_top_to_bottom(&mut h, &["Loops", "History"]);
    h.app.prefs.show_page(Page::Library);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let all = texts(&shapes);
    // History's row in Preferences: the arrow most in line with a History
    // (the pane's History may stand level with another row's arrows).
    let ups: Vec<Rect> = all
        .iter()
        .filter(|(t, _)| t == "▲")
        .map(|(_, r)| *r)
        .collect();
    let (_, up) = all
        .iter()
        .filter(|(t, _)| t == "History")
        .flat_map(|(_, row)| {
            ups.iter()
                .map(move |up| ((up.center().y - row.center().y).abs(), up.center()))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("History's row in Preferences has its arrows");
    click(&mut h, up, egui::PointerButton::Primary);
    h.frame();
    let order = &h.app.settings.tree_order;
    let at = |n| order.iter().position(|o| *o == n).expect("saved");
    assert!(at(TreeNode::History) < at(TreeNode::Loops), "{order:?}");
    h.app.prefs.open = false;
    assert_top_to_bottom(&mut h, &["History", "Loops"]);
}

#[test]
fn an_item_dragged_by_its_header_moves_in_the_pane_and_is_kept() {
    let mut h = themed("tree-order-drag");
    h.screen = egui::vec2(1500.0, 2400.0);
    h.app.browser.fill_empty_items();
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let area = pane(&h);
    let history = text_in(&shapes, area, "History");
    let next = text_in(&shapes, area, "Next");
    // Let go a little above the Next row: before it, at the top.
    drag_and_drop(
        &mut h,
        history.center(),
        Pos2::new(next.center().x, next.top() - 1.0),
    );
    assert_eq!(h.app.browser.tree_items()[0], TreeNode::History);
    assert_eq!(
        h.app.settings.tree_order.first(),
        Some(&TreeNode::History),
        "kept in the settings"
    );
    assert_top_to_bottom(&mut h, &["History", "Next", "Collections", "Loops"]);
}

#[test]
fn an_empty_item_hides_and_comes_back_in_its_place_after_a_drag() {
    let mut h = themed("tree-order-empty");
    h.screen = egui::vec2(1500.0, 2400.0);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let area = pane(&h);
    let drawn = |start: &str| {
        texts(&shapes)
            .iter()
            .any(|(t, r)| t.starts_with(start) && area.contains(r.center()))
    };
    for empty in ["Recordings", "Loops", "History", "All Sample Sets"] {
        assert!(!drawn(empty), "{empty} hides while empty");
    }
    assert!(drawn("PLAYLISTS"), "PLAYLISTS stays, to make a first one");
    // Tagging dragged above Next, with the empty items hidden.
    let tagging = text_in(&shapes, area, "Tagging");
    let next = text_in(&shapes, area, "Next");
    drag_and_drop(
        &mut h,
        tagging.center(),
        Pos2::new(next.center().x, next.top() - 1.0),
    );
    let items = h.app.browser.tree_items().to_vec();
    assert_eq!(items[0], TreeNode::Tagging, "{items:?}");
    assert_eq!(
        items.len(),
        TreeNode::ORDER.len(),
        "the hidden keep a place"
    );
    let at = |n| items.iter().position(|o| *o == n).unwrap();
    assert!(at(TreeNode::Recordings) < at(TreeNode::Loops));
    assert!(at(TreeNode::Loops) < at(TreeNode::History));
    // Filled, they come back where they were.
    h.app.browser.fill_empty_items();
    assert_top_to_bottom(
        &mut h,
        &[
            "Tagging",
            "Next",
            "Recordings",
            "Loops",
            "History",
            "PLAYLISTS",
        ],
    );
}

#[test]
fn a_playlist_dragged_above_or_below_another_stays_there() {
    let mut h = themed("tree-order-playlists");
    h.screen = egui::vec2(1500.0, 2400.0);
    let lib = h.app.browser.library().unwrap();
    let folder = lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .unwrap();
    for (parent, name) in [
        (None, "One"),
        (None, "Two"),
        (None, "Three"),
        (Some(folder), "Inner"),
    ] {
        lib.create_node(parent, NodeKind::Playlist, name, None)
            .unwrap();
    }
    h.app.browser.refresh();
    let held = |h: &mut Harness, parent: Option<i64>| -> Vec<String> {
        let nodes = h.app.browser.library().unwrap().nodes().unwrap();
        let inside = nodes.into_iter().filter(|n| n.parent == parent);
        // (The library's own hidden lists start with an underscore.)
        let names = inside.map(|n| n.name);
        names.filter(|name| !name.starts_with('_')).collect()
    };
    // Lets `name` go near the top (or the bottom) edge of `on`'s row.
    let drag = |h: &mut Harness, name: &str, on: &str, below: bool| {
        h.frame();
        let shapes = frame_with(h, Vec::new());
        let from = text_in(&shapes, pane(h), name).center();
        let on = text_in(&shapes, pane(h), on);
        let y = if below {
            on.bottom() - 1.0
        } else {
            on.top() + 1.0
        };
        drag_and_drop(h, from, Pos2::new(on.center().x, y));
    };
    drag(&mut h, "Three", "One", false);
    assert_eq!(held(&mut h, None), ["Gigs", "Three", "One", "Two"]);
    drag(&mut h, "Three", "Two", true);
    assert_eq!(held(&mut h, None), ["Gigs", "One", "Two", "Three"]);
    // From a folder, it joins the list it is let go beside.
    drag(&mut h, "Inner", "Two", false);
    assert_eq!(held(&mut h, None), ["Gigs", "One", "Inner", "Two", "Three"]);
    assert_eq!(held(&mut h, Some(folder)), [""; 0]);
    // On a folder's own row it still goes inside.
    drag(&mut h, "One", "Gigs", true);
    assert_eq!(held(&mut h, Some(folder)), ["One"]);
    assert!(h.app.settings.tree_order.is_empty(), "the pane's own order");
}

#[test]
fn a_track_dropped_on_a_playlist_still_joins_it_and_moves_nothing() {
    let mut h = themed("tree-order-track-drop");
    h.screen = egui::vec2(1500.0, 2400.0);
    let id = h.tracks(&["Dropped"])[0];
    let lib = h.app.browser.library().unwrap();
    let gig = lib
        .create_node(None, NodeKind::Playlist, "Gig", None)
        .unwrap();
    h.app.browser.refresh();
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let row = text_in(&shapes, pane(&h), "Gig").center();
    frame_with(&mut h, vec![egui::Event::PointerMoved(row)]);
    egui::DragAndDrop::set_payload(&h.ctx, TrackDrag::single(id, "Dropped".into()));
    frame_with(&mut h, vec![press(row, false)]);
    h.frame();
    let tracks = h.app.browser.library().unwrap().node_tracks(gig).unwrap();
    assert_eq!(tracks, [id], "the track joined the playlist");
    assert!(
        h.app.settings.tree_order.is_empty(),
        "the order is untouched"
    );
    assert_eq!(h.app.browser.tree_items(), TreeNode::ORDER);
}
