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

/// The snapshot at `path` as the library carries it.
fn carried(path: &std::path::Path) -> crate::snapshots::SnapshotDrag {
    let meta = Store::read_meta(path).unwrap();
    crate::snapshots::SnapshotDrag {
        path: path.to_path_buf(),
        device_type: meta.device_type.clone(),
        meta,
    }
}

/// Carries the snapshot at `path` over deck `deck`'s card and lets it go
/// there: the texts painted while it hovered.
fn drop_on_deck(h: &mut Harness, path: &std::path::Path, deck: usize) -> Vec<String> {
    let at = h.app.decks[deck]
        .card_rect()
        .expect("the deck was drawn")
        .center();
    egui::DragAndDrop::set_payload(&h.ctx, carried(path));
    let shapes = super::cues::frame_with(h, vec![egui::Event::PointerMoved(at)]);
    let texts = super::cues::texts(&shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    super::cues::frame_with(h, vec![super::tree_order::press(at, false)]);
    h.frame();
    texts
}

#[test]
fn a_snapshot_dropped_on_its_box_s_deck_asks_to_load_it() {
    let dir = tempfile::tempdir().unwrap();
    let stock = snapshot(dir.path(), "Digitone II");
    let mut h = playing("snap-drop-takes", true, dir.path());
    let texts = drop_on_deck(&mut h, &stock, 0);
    assert!(
        texts.iter().any(|t| t == "Load the snapshot onto the box"),
        "the deck says what a drop does: {texts:?}"
    );
    assert!(h.app.box_snapshot_ask.is_some(), "stock onto Wishes: asked");
}

#[test]
fn a_snapshot_dropped_on_a_track_deck_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let stock = snapshot(dir.path(), "Digitone II");
    let mut h = playing("snap-drop-tracks", true, dir.path());
    let texts = drop_on_deck(&mut h, &stock, 1);
    assert!(
        texts.iter().any(|t| t == "Not an Overbridge deck"),
        "the forbidden sign says why: {texts:?}"
    );
    assert!(h.app.box_snapshot_ask.is_none(), "no question");
    assert_eq!(h.app.dn2.asked(), []);
    assert!(
        !egui::DragAndDrop::has_any_payload(&h.ctx),
        "the drag is over"
    );
}

#[test]
fn a_wishes_snapshot_dropped_on_a_stock_box_shows_why_and_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let on_wishes = snapshot(dir.path(), "Wishes");
    let mut h = playing("snap-drop-stock", false, dir.path());
    let texts = drop_on_deck(&mut h, &on_wishes, 0);
    assert!(
        texts
            .iter()
            .any(|t| t == "Saved on Wishes: this box runs stock"),
        "{texts:?}"
    );
    assert!(h.app.box_snapshot_ask.is_none());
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
    egui::DragAndDrop::set_payload(&h.ctx, carried(&wishes));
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

/// OVERBRIDGE as the User wants it (2026-12-22): a click on its name or on
/// a device type lists the snapshots in the right pane without opening
/// anything; the arrow alone opens it, and then shows the device types,
/// never the snapshots themselves.
#[test]
fn overbridge_lists_on_a_click_and_opens_only_by_its_arrow() {
    let dir = tempfile::tempdir().unwrap();
    let wishes = snapshot(dir.path(), "Wishes");
    snapshot(dir.path(), "Digitone II");
    let mut h = playing("snap-click", true, dir.path());
    h.app.browser.fold_overbridge(true);
    h.frame();
    h.frame();
    assert!(h.app.browser.overbridge_open());
    let shapes = super::cues::frame_with(&mut h, Vec::new());
    let drawn: Vec<String> = super::cues::texts(&shapes)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    assert!(drawn.iter().any(|t| t == "Wishes") && drawn.iter().any(|t| t == "Digitone II"));
    assert!(
        !drawn.iter().any(|t| t == "Live"),
        "no snapshot in the left pane: {drawn:?}"
    );

    super::fades_sync::click_text(&mut h, "Wishes");
    assert_eq!(h.app.browser.page_label(), "the Overbridge snapshots");
    assert_eq!(
        h.app.browser.listed_snapshots(),
        std::slice::from_ref(&wishes)
    );

    super::fades_sync::click_text(&mut h, "OVERBRIDGE");
    assert_eq!(h.app.browser.listed_snapshots().len(), 2, "every snapshot");
    assert!(
        h.app.browser.overbridge_open(),
        "a click on its name does not close it"
    );

    h.app.browser.fold_overbridge(false);
    h.frame();
    h.frame();
    assert!(!h.app.browser.overbridge_open());
    super::fades_sync::click_text(&mut h, "OVERBRIDGE");
    h.frame();
    assert_eq!(h.app.browser.listed_snapshots().len(), 2);
    assert!(!h.app.browser.overbridge_open(), "nor open it");
}
