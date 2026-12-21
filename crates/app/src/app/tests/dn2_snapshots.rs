//! Snapshots of an Overbridge deck's box, in the app: the deck's save
//! reaches the box's runtime; a load from the library or a drop always asks
//! first; Cancel sends nothing; a snapshot of another device type is
//! refused without a question. No test touches a real box (the runtime is
//! detached and only records what it was asked).

use std::path::PathBuf;

use eframe::egui;

use super::Harness;
use crate::deck_view::DeckEvent;
use crate::dn2::snapshot_job::Ask;
use crate::dn2::{Link, Runtime};
use crate::snapshots::fsnap::Meta;
use crate::snapshots::{Facts, Store};
use crate::status::DeckType;

/// A DN2 on deck 0, playing, its firmware known (`wishes` or stock); the
/// snapshots kept in `dir`.
fn playing(name: &str, wishes: bool, dir: &std::path::Path) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    h.app.browser.set_snapshot_store(Store::at(dir));
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.app.dn2.links[0] = Link::Playing;
    h.app.dn2.set_facts(
        0,
        Some(Facts {
            wishes,
            build: None,
        }),
    );
    h.frame();
    h
}

/// A snapshot of a Digitone II saved as `device_type`.
fn snapshot(dir: &std::path::Path, device_type: &str) -> PathBuf {
    let meta = Meta {
        name: "Live".into(),
        device_type: device_type.into(),
        usb_pid: fades_dn2::usb::BoxId::digitone_ii().usb_pid,
        firmware: if device_type == "Wishes" {
            "wishes"
        } else {
            "stock"
        }
        .into(),
        ..Meta::default()
    };
    Store::at(dir).save(&meta, b"project").unwrap()
}

#[test]
fn the_deck_s_save_reaches_the_box_s_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = playing("snap-save", true, dir.path());
    let look = h.app.decks[0].dn2.look.clone().unwrap();
    assert!(look.can_save(), "the deck offers the save");
    assert_eq!(look.device_type.as_deref(), Some("Digitone II"));
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeSnapshotSave {
            deck: 0,
            name: "Set A".into(),
        }]);
    h.frame();
    let asked = h.app.dn2.asked();
    assert_eq!(asked.len(), 1);
    let (deck, Ask::Save { meta, .. }) = &asked[0] else {
        panic!("a save: {asked:?}")
    };
    assert_eq!(
        (*deck, meta.name.as_str(), meta.device_type.as_str()),
        (0, "Set A", "Digitone II")
    );
    assert!(
        h.app.decks[0].dn2.look.as_ref().unwrap().snapshot.busy(),
        "the deck shows the work"
    );
}

#[test]
fn a_save_waits_until_the_box_plays() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = playing("snap-save-early", false, dir.path());
    h.app.dn2.links[0] = Link::Off;
    h.frame();
    assert!(!h.app.decks[0].dn2.look.as_ref().unwrap().can_save());
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeSnapshotSave {
            deck: 0,
            name: "x".into(),
        }]);
    assert!(h.app.dn2.asked().is_empty(), "nothing asked of the box");
}

#[test]
fn a_load_asks_first_and_cancel_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = snapshot(dir.path(), "Wishes");
    let mut h = playing("snap-load", true, dir.path());
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeSnapshotLoad {
            deck: 0,
            path: path.clone(),
        }]);
    h.frame();
    assert!(h.app.box_snapshot_ask.is_some(), "the question is up");
    assert!(h.app.dn2.asked().is_empty(), "nothing before the answer");

    h.app.answer_box_snapshot(None);
    h.frame();
    assert!(h.app.box_snapshot_ask.is_none());
    assert!(h.app.dn2.asked().is_empty(), "Cancel sends nothing");

    // From the library's menu, answered with Load.
    h.app
        .handle_browser_actions(vec![crate::browser::BrowserAction::LoadSnapshot {
            deck: 0,
            path: path.clone(),
        }]);
    let load = h
        .app
        .box_snapshot_ask
        .take()
        .and_then(crate::modal::Ask::yes);
    assert!(load.is_some(), "the library's load asks too");
    h.app.answer_box_snapshot(load);
    let asked = h.app.dn2.asked();
    assert!(
        matches!(asked, [(0, Ask::Load { path: p, .. })] if *p == path),
        "{asked:?}"
    );
}

#[test]
fn a_wishes_snapshot_onto_a_stock_box_is_refused_without_a_question() {
    let dir = tempfile::tempdir().unwrap();
    let on_wishes = snapshot(dir.path(), "Wishes");
    let mut h = playing("snap-refuse", false, dir.path());
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeSnapshotLoad {
            deck: 0,
            path: on_wishes,
        }]);
    h.frame();
    assert!(h.app.box_snapshot_ask.is_none(), "Wishes onto stock: no");
    assert_eq!(h.app.dn2.asked(), []);
}

#[test]
fn the_library_shows_its_overbridge_section_while_a_box_is_plugged_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new("snap-section");
    h.app.browser.set_snapshot_store(Store::at(dir.path()));
    h.frame();
    assert!(!h.app.browser.overbridge_shown(), "no box, no snapshot");
    h.app.dn2 = Runtime::detached(true);
    h.frame();
    assert!(h.app.browser.overbridge_shown(), "a box plugged in");
}

#[test]
fn a_loaded_snapshot_names_the_deck_until_the_deck_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = playing("snap-title", true, dir.path());
    let title = |h: &Harness| {
        h.app.decks[0]
            .dn2
            .look
            .as_ref()
            .map(crate::dn2::Look::title)
    };
    assert_eq!(title(&h).as_deref(), Some("Digitone II"));
    h.app
        .dn2
        .take_told(0, crate::dn2::snapshot_job::Told::Loaded("Set A".into()));
    h.app.dn2.take_told(
        0,
        crate::dn2::snapshot_job::Told::Work(crate::dn2::snapshot_job::Work::Idle),
    );
    h.frame();
    assert_eq!(
        title(&h).as_deref(),
        Some("Digitone II · Set A"),
        "the box type, then the snapshot's name"
    );
    assert_eq!(
        h.app.decks[0].dn2.look.as_ref().unwrap().snapshot,
        crate::dn2::snapshot_job::Work::Idle,
        "no note after a clean load"
    );
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Track, &state);
    h.frame();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(
        title(&h).as_deref(),
        Some("Digitone II"),
        "a new Overbridge deck starts without it"
    );
}

#[test]
fn the_right_pane_lists_the_snapshots_and_a_dragged_one_shows_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let wishes = snapshot(dir.path(), "Wishes");
    snapshot(dir.path(), "Digitone II");
    let mut h = playing("snap-list", true, dir.path());
    h.app.browser.open_snapshots(Some("Wishes".into()));
    h.frame();
    assert_eq!(h.app.browser.page_label(), "the Overbridge snapshots");
    assert_eq!(
        h.app.browser.listed_snapshots(),
        std::slice::from_ref(&wishes),
        "only the Wishes folder's"
    );
    h.app.browser.open_snapshots(None);
    h.frame();
    assert_eq!(h.app.browser.listed_snapshots().len(), 2);

    // A snapshot carried from the list draws its item beside the pointer
    // (the frame takes the payload without trouble) and lands on the deck.
    egui::DragAndDrop::set_payload(&h.ctx, crate::snapshots::SnapshotDrag(wishes.clone()));
    h.frame();
    assert_eq!(
        crate::browser::dragged_item_text(&h.ctx).as_deref(),
        Some("Live")
    );
    egui::DragAndDrop::clear_payload(&h.ctx);
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeSnapshotLoad {
            deck: 0,
            path: wishes,
        }]);
    assert!(
        h.app.box_snapshot_ask.is_some(),
        "the same question as from the left pane"
    );
}
