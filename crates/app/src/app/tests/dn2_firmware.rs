//! A Digitone II deck learns what its box runs by Wishes' own detection:
//! a stock box and a Wishes one reach the deck and the library as such, and
//! the snapshot rule follows (a Wishes snapshot only onto Wishes, a stock
//! one onto either). The box's answers are scripted: no MIDI, no USB.

use super::Harness;
use crate::deck_view::DeckEvent;
use crate::dn2::firmware::{Firmware, settle};
use crate::dn2::{Link, Runtime};
use crate::snapshots::Store;
use crate::snapshots::fsnap::Meta;
use crate::snapshots::rules::DeckBox;
use crate::status::DeckType;
use fades_dn2::wishes::buildinfo::BuildInfo;
use wishmidi::frame::Reply;

/// A Digitone II deck whose box plays; its firmware not known yet.
fn deck(name: &str, dir: &std::path::Path) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    h.app.browser.set_snapshot_store(Store::at(dir));
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    h.app.dn2.links[0] = Link::Playing;
    h.frame();
    h
}

/// A Digitone II snapshot saved on `firmware` ("stock" or "wishes").
fn snapshot(dir: &std::path::Path, name: &str, firmware: &str) -> std::path::PathBuf {
    let meta = Meta {
        name: name.into(),
        device_type: "Digitone II".into(),
        usb_pid: fades_dn2::usb::BoxId::digitone_ii().usb_pid,
        firmware: firmware.into(),
        ..Meta::default()
    };
    Store::at(dir).save(&meta, b"project").unwrap()
}

/// Whether a load of `path` onto deck 0 gets as far as its question.
fn offered(h: &mut Harness, path: &std::path::Path) -> bool {
    h.app.box_snapshot_ask = None;
    h.app
        .handle_deck_events(vec![DeckEvent::OverbridgeSnapshotLoad {
            deck: 0,
            path: path.to_path_buf(),
        }]);
    h.frame();
    h.app.box_snapshot_ask.take().is_some()
}

#[test]
fn a_stock_box_and_a_wishes_box_reach_the_deck_and_the_snapshot_rule() {
    let dir = tempfile::tempdir().unwrap();
    let stock_snap = snapshot(dir.path(), "Stock set", "stock");
    let wishes_snap = snapshot(dir.path(), "Wishes set", "wishes");

    // A stock box: silent to Wishes' questions.
    let mut h = deck("fw-stock", dir.path());
    assert_eq!(h.app.dn2.deck_box(0), None, "not known before it answers");
    assert!(!offered(&mut h, &stock_snap), "nothing loads while asked");
    let (found, _) = settle(|_, _| None);
    assert_eq!(found, Firmware::Stock);
    h.app.dn2.told_firmware(0, found, None);
    h.frame();
    assert_eq!(
        h.app.dn2.deck_box(0),
        Some(DeckBox {
            device_type: "Digitone II".into(),
            wishes: false,
        })
    );
    assert!(!h.app.decks[0].dn2.look.as_ref().unwrap().wishes);
    assert!(offered(&mut h, &stock_snap), "stock onto stock");
    assert!(!offered(&mut h, &wishes_snap), "Wishes onto stock: refused");

    // A Wishes box older than live control: LIVE STATUS 2, HELLO 0.
    let mut h = deck("fw-wishes", dir.path());
    let (found, _) = settle(|seq, cmd| {
        Some(Reply {
            seq,
            cmd,
            status: if cmd == wishmidi::live::CMD_LIVE {
                2
            } else {
                0
            },
            data: vec![0, 3],
        })
    });
    assert_eq!(found, Firmware::Wishes);
    let build = BuildInfo {
        version: "2.0".into(),
        ..BuildInfo::default()
    };
    h.app.dn2.told_firmware(0, found, Some(&build));
    h.frame();
    assert_eq!(
        h.app.dn2.deck_box(0),
        Some(DeckBox {
            device_type: "Digitone II".into(),
            wishes: true,
        }),
        "one Digitone II folder, whatever it runs"
    );
    assert!(h.app.decks[0].dn2.look.as_ref().unwrap().wishes);
    assert_eq!(
        h.app.dn2.facts(0).and_then(|f| f.build.clone()),
        Some(build)
    );
    assert!(offered(&mut h, &stock_snap), "stock onto Wishes");
    assert!(offered(&mut h, &wishes_snap), "Wishes onto Wishes");
}
