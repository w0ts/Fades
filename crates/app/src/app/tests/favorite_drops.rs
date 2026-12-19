//! The favorites over every page of the right pane, and every item of the
//! left pane dropped onto a slot: kept there (and in the settings), and a
//! click on the slot opens what a click on the row opens.

use eframe::egui::{self, Pos2, Rect};

use super::Harness;
use super::cues::{click, frame_with, texts};
use super::layout::themed;
use super::tree_order::{drag_and_drop, pane, text_in};
use crate::browser::TreeNode;
use crate::collections::CollectionAction;

fn harness(name: &str) -> Harness {
    let mut h = themed(name);
    h.screen = egui::vec2(1500.0, 2400.0);
    h.app.settings.show_track_editor = true;
    h.frame();
    h
}

/// The favorites' row as drawn last.
fn bar(h: &Harness) -> Rect {
    h.app.browser.drawn.favorites
}

/// The middle of the first empty slot.
fn empty_slot(h: &mut Harness) -> Pos2 {
    let shapes = frame_with(h, Vec::new());
    let area = bar(h);
    texts(&shapes)
        .into_iter()
        .find(|(t, r)| t == "·" && area.contains(r.center()))
        .map_or_else(|| panic!("an empty favorite is drawn"), |(_, r)| r.center())
}

/// Drags the pane's row starting with `row` onto the first empty slot; the
/// slot it filled.
fn drop_row(h: &mut Harness, row: &str) -> usize {
    let before = h.app.browser.favorites.clone();
    let slot = empty_slot(h);
    let shapes = frame_with(h, Vec::new());
    let from = text_in(&shapes, pane(h), row).center();
    drag_and_drop(h, from, slot);
    let favorites = &h.app.browser.favorites;
    let filled = (0..favorites.len())
        .find(|&i| favorites[i] != before.get(i).cloned().unwrap_or_default())
        .unwrap_or_else(|| panic!("{row} dropped fills a slot: {favorites:?}"));
    assert_eq!(
        h.app.settings.favorites, *favorites,
        "the settings keep the slots"
    );
    filled
}

/// Clicks the slot whose label starts with `label`.
fn click_slot(h: &mut Harness, label: &str) {
    let shapes = frame_with(h, Vec::new());
    let at = text_in(&shapes, bar(h), label).center();
    click(h, at, egui::PointerButton::Primary);
    h.frame();
}

/// Clicks the pane's row starting with `label`.
fn click_row(h: &mut Harness, label: &str) {
    let shapes = frame_with(h, Vec::new());
    let at = text_in(&shapes, pane(h), label).center();
    click(h, at, egui::PointerButton::Primary);
    h.frame();
}

/// What opens one page.
type Opens = fn(&mut Harness);

#[test]
fn the_favorites_stay_over_every_page_and_hide_when_asked() {
    let mut h = harness("favorites-over-pages");
    let opens: [(&str, Opens); 4] = [
        ("Tagging", |h| h.app.browser.open_tagging_page()),
        ("Duplicates", |h| h.app.browser.open_dupes_page()),
        ("Sets", |h| h.app.browser.open_sets_page()),
        ("Track Editor", |h| h.app.browser.open_editor_page()),
    ];
    for (page, open) in opens {
        open(&mut h);
        h.frame();
        frame_with(&mut h, Vec::new());
        let row = bar(&h);
        assert!(row.is_positive(), "the favorites over {page}");
        assert!(
            row.left() >= pane(&h).right() - 1.0,
            "{page}: the row stands in the right pane: {row:?}"
        );
        empty_slot(&mut h);
    }
    let editor = h.app.browser.editor_place().expect("the editor shows");
    assert!(
        editor.top() >= bar(&h).bottom(),
        "the Track Editor goes under the favorites: {editor:?} {:?}",
        bar(&h)
    );
    h.app.settings.show_favorites = false;
    h.frame();
    frame_with(&mut h, Vec::new());
    assert_eq!(bar(&h), Rect::NOTHING, "hidden, it stays hidden");
}

#[test]
fn a_page_dropped_on_a_slot_is_kept_and_its_click_opens_the_page() {
    let mut h = harness("favorites-page-drop");
    let slot = drop_row(&mut h, "Tagging");
    assert_eq!(h.app.browser.favorites[slot], "$PAGE/TAGGING");
    assert_eq!(
        h.app.browser.tree_items(),
        TreeNode::ORDER,
        "dropped on a slot, the item does not move in the pane"
    );
    assert!(!h.app.browser.tagging_page_shown());
    click_slot(&mut h, "Tagging");
    assert!(
        h.app.browser.tagging_page_shown(),
        "the slot opens the Tagging page"
    );

    let slot = drop_row(&mut h, "Track Editor");
    assert_eq!(h.app.browser.favorites[slot], "$PAGE/EDITOR");
    click_slot(&mut h, "Track Editor");
    assert!(h.app.browser.editor_page_open());
    assert!(!h.app.browser.tagging_page_shown(), "one page at a time");
}

#[test]
fn a_collection_dropped_on_a_slot_is_kept_and_its_click_switches_it() {
    let mut h = harness("favorites-collection-drop");
    h.app
        .apply_collection_action(CollectionAction::Create("Vinyl rips".into()));
    h.frame();
    // The row reads with its tick: "✓  Vinyl rips".
    let slot = drop_row(&mut h, "✓  Vinyl rips");
    let saved = h.app.browser.favorites[slot].clone();
    assert!(saved.starts_with("$COLLECTION/"), "{saved}");
    let on = |h: &Harness| {
        let list = &h.app.settings.collections;
        let at = list.list().iter().position(|c| c.name == "Vinyl rips");
        at.is_some_and(|i| list.is_active(i))
    };
    assert!(on(&h), "a new collection starts on");
    click_slot(&mut h, "Vinyl rips");
    assert!(!on(&h), "the slot switches it off, as its row does");
}

#[test]
fn a_session_dropped_on_a_slot_is_kept_and_its_click_lists_it() {
    let mut h = harness("favorites-session-drop");
    let ids = h.tracks(&["Played", "Waiting"]);
    let now = fades_library::clock::LocalTime::now();
    let lib = h.app.browser.library().unwrap();
    let session = lib.start_history_session(now).unwrap();
    lib.add_history_entry(session, ids[0], 0, now).unwrap();
    h.app.browser.history_changed(session);
    h.frame();
    assert_eq!(h.app.browser.view_ids().len(), 2, "the collection first");
    // History opens to show the current session.
    click_row(&mut h, "History");
    let slot = drop_row(&mut h, "Current session");
    assert_eq!(h.app.browser.favorites[slot], "$HISTORY");
    click_slot(&mut h, "History");
    assert_eq!(h.app.browser.view_ids(), [ids[0]], "the session's track");
}
