//! A Digitone II deck's snapshots go through the dn2d that holds the box:
//! the deck's save lands in the library as the box's project, bit for bit,
//! and a snapshot loaded from the library is what the box holds after. The
//! box is a fake behind a dn2d of the test's own (no USB, no MIDI).

use super::Harness;
use crate::browser::BrowserAction;
use crate::deck_view::DeckEvent;
use crate::dn2::recall_dn2d::tests::{FakeDn2, project};
use crate::dn2::{Link, Look, Runtime};
use crate::snapshots::fsnap::Meta;
use crate::snapshots::{Facts, Store};
use crate::status::DeckType;
use fades_dn2::wishes::buildinfo::BuildInfo;

#[test]
fn a_dn2_deck_saves_and_loads_its_snapshots_through_dn2d() {
    let held = project("HELD", Some(b"MTRLheld"));
    let dn2 = FakeDn2::start(&held, true);
    let store_dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new("snap-dn2d");
    h.app.dn2 = Runtime::detached_on_dn2d(dn2.dir.path().to_path_buf());
    h.app
        .browser
        .set_snapshot_store(Store::at(store_dir.path()));
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.app.dn2.links[0] = Link::Playing;
    let build = BuildInfo {
        capabilities: 0x8000,
        version: "2.0".into(),
        ..BuildInfo::default()
    };
    h.app.dn2.set_facts(
        0,
        Some(Facts {
            wishes: true,
            build: Some(build),
        }),
    );
    h.frame();

    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeSnapshotSave {
            deck: 0,
            name: "Set A".into(),
        }]);
    h.until("the save is listed", |app| {
        app.browser.snapshot_entries().len() == 1
            && !app.decks[0].dn2.look.as_ref().unwrap().snapshot.busy()
    });
    let saved = h.app.browser.snapshot_entries()[0].clone();
    let (meta, data) = Store::read(&saved.path).unwrap();
    assert_eq!(data, held.inner(), "the box's project, bit for bit");
    assert_eq!(
        (meta.name.as_str(), meta.firmware.as_str()),
        ("Set A", "wishes")
    );

    let want = project("WANT", Some(b"MTRLwant"));
    let path = Store::at(store_dir.path())
        .save(
            &Meta {
                name: "Set B".into(),
                ..meta
            },
            want.inner(),
        )
        .unwrap();
    h.app
        .handle_browser_actions(vec![BrowserAction::LoadSnapshot { deck: 0, path }]);
    let load = h
        .app
        .box_snapshot_ask
        .take()
        .and_then(crate::modal::Ask::yes);
    assert!(load.is_some(), "asked first");
    h.app.answer_box_snapshot(load);
    h.until("the snapshot names the deck", |app| {
        app.decks[0].dn2.look.as_ref().map(Look::title).as_deref() == Some("Digitone II · Set B")
    });
    assert_eq!(dn2.holds(), want.inner(), "the box holds the snapshot");
    h.until("the deck's work ends", |app| {
        !app.decks[0].dn2.look.as_ref().unwrap().snapshot.busy()
    });
}
