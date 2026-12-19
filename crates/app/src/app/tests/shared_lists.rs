//! Playlists someone else shared, in the whole app: named after who they
//! came from, not editable, asked about once when they stop being shared.
//! The share is written and taken in from local folders: nothing runs on the
//! network.

use std::path::Path;

use eframe::egui;

use fades_bep::{CancelToken, DeviceId};
use fades_library::{Library, NodeKind};
use fades_syncdata::share_export::{self, GuestShare, ShareList};
use fades_syncdata::share_in::Gate;
use fades_syncdata::{ExportOptions, Exporter, ImportOptions, Importer, scope_db};

use super::Harness;
use crate::browser::shared::Answer;
use crate::sync_host::{Config, SyncHost};

const GUEST: &str = "DEV-G";

/// A host's library with the playlist "Set" holding one track.
fn host_library() -> Library {
    let mut lib = Library::open_in_memory().expect("library");
    let conn = lib.sync_connection();
    conn.execute(
        "INSERT INTO tracks (path, uid, title) VALUES ('/h/one.mp3', 'h1', 'One')",
        [],
    )
    .expect("track");
    let track = conn.last_insert_rowid();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .expect("playlist");
    lib.add_to_playlist(list, &[track]).expect("add");
    lib
}

/// Writes the host's cut (`shared`: "Set" ticked) and takes it into the app.
fn offer(h: &mut Harness, lib: &mut Library, host: &str, dir: &Path, shared: bool) {
    offer_as(h, lib, host, dir, shared, "read");
}

fn offer_as(
    h: &mut Harness,
    lib: &mut Library,
    host: &str,
    dir: &Path,
    shared: bool,
    access: &str,
) {
    Exporter::new(host, dir.join("own"))
        .run(
            lib,
            ExportOptions {
                identify: false,
                compact: false,
            },
            &CancelToken::new(),
        )
        .expect("export");
    let lists = scope_db::catalog(lib)
        .expect("catalog")
        .lists
        .into_values()
        .filter(|l| shared && l.name.ends_with("Set"))
        .map(|l| ShareList {
            key: l.key,
            access: access.to_owned(),
            since: 0,
        })
        .collect::<Vec<_>>();
    let share = GuestShare {
        guest: GUEST.to_owned(),
        host_name: "Ana".to_owned(),
        folder: "f".to_owned(),
        dir: dir.join("share"),
        lists,
    };
    share_export::export(lib, host, &share).expect("cut");
    let gate = Gate {
        host: host.to_owned(),
        mine: [GUEST.to_owned()].into(),
        accepted: share.lists.iter().map(|l| l.key.clone()).collect(),
    };
    let options = ImportOptions {
        backup_dir: Some(dir.join("backups")),
        confirmed: true,
        device_name: GUEST.to_owned(),
    };
    Importer::new(GUEST, &share.dir)
        .with_gate(gate)
        .run(
            h.app.browser.library().expect("library"),
            &options,
            &CancelToken::new(),
        )
        .expect("take in");
    h.app.browser.refresh();
}

fn named(h: &Harness, name: &str) -> Option<i64> {
    h.app
        .browser
        .list_names()
        .into_iter()
        .find(|(_, n)| n == name)
        .map(|(id, _)| id)
}

/// A host that is still listed here, as a guest that may share.
fn listed_host(h: &mut Harness) -> String {
    let id = DeviceId::from_bytes([7; 32]);
    h.app.settings.fades_sync = h
        .app
        .settings
        .fades_sync
        .with_guest_accepted(id, "Ana", DeviceId::from_bytes([1; 32]))
        .expect("guest");
    id.to_string()
}

#[test]
fn a_shared_list_is_named_after_the_host_and_cannot_be_edited() {
    let mut h = Harness::new("shared-lists-lock");
    let host = listed_host(&mut h);
    let mut lib = host_library();
    let dir = h.dir.join("host");
    offer(&mut h, &mut lib, &host, &dir, true);
    h.frame();
    assert!(named(&h, "Shared with me").is_some());
    let set = named(&h, "Set (from Ana)").expect("the shared playlist");
    // Dropping a track on it changes nothing.
    let conn = h.app.browser.library().expect("library").sync_connection();
    conn.execute(
        "INSERT INTO tracks (path, uid, title) VALUES ('/g/two.mp3', 'g2', 'Two')",
        [],
    )
    .expect("track");
    let mine = conn.last_insert_rowid();
    h.app.browser.add_tracks_to_playlist(set, &[mine]);
    h.frame();
    let held = h
        .app
        .browser
        .library()
        .expect("library")
        .node_tracks(set)
        .expect("tracks");
    assert_eq!(held.len(), 1);
}

#[test]
fn the_note_of_a_shared_list_opens_only_with_read_and_write() {
    let mut h = Harness::new("shared-lists-level");
    let host = listed_host(&mut h);
    let mut lib = host_library();
    let dir = h.dir.join("host");
    offer(&mut h, &mut lib, &host, &dir, true);
    h.frame();
    let set = named(&h, "Set (from Ana)").expect("the shared playlist");
    h.app.browser.open_notes(set);
    assert!(!h.app.browser.note_window_open());
    offer_as(&mut h, &mut lib, &host, &dir, true, "read_write");
    h.frame();
    h.app.browser.open_notes(set);
    assert!(h.app.browser.note_window_open());
    h.app.browser.type_note("from me");
    h.frame();
    h.frame();
    let library = h.app.browser.library().expect("library");
    assert_eq!(library.playlist_note(set).expect("note"), "from me");
}

#[test]
fn what_stops_being_shared_is_asked_about_until_answered_then_never_again() {
    let mut h = Harness::new("shared-lists-ask");
    let host = listed_host(&mut h);
    let mut lib = host_library();
    let dir = h.dir.join("host");
    offer(&mut h, &mut lib, &host, &dir, true);
    offer(&mut h, &mut lib, &host, &dir, false);
    h.frame();
    let asked = h.app.browser.share_question().expect("a question").clone();
    assert_eq!(asked.names, ["Set"]);
    h.frame();
    assert!(h.app.browser.share_question().is_some(), "still waiting");
    h.app.browser.answer_share(&asked.host, Answer::Keep);
    h.frame();
    assert!(h.app.browser.share_question().is_none());
    assert!(named(&h, "Set").is_some(), "kept as their own");
    assert!(named(&h, "Shared with me").is_none());
    offer(&mut h, &mut lib, &host, &dir, false);
    h.frame();
    assert!(h.app.browser.share_question().is_none());
}

#[test]
fn removing_the_host_here_leaves_its_lists_as_ones_own() {
    let mut h = Harness::new("shared-lists-removed");
    let host = listed_host(&mut h);
    let mut lib = host_library();
    let dir = h.dir.join("host");
    offer(&mut h, &mut lib, &host, &dir, true);
    h.frame();
    assert!(named(&h, "Set (from Ana)").is_some());
    h.app.settings.fades_sync = h.app.settings.fades_sync.without_device(&host);
    h.frame();
    assert!(named(&h, "Set").is_some(), "plain, and theirs");
    assert!(named(&h, "Shared with me").is_none());
}

/// The host ticks a playlist: its list of what it offers has arrived.
fn offered(dir: &Path, host: DeviceId, since: u64) {
    let from = dir.join("share-in").join(host.short_text());
    std::fs::create_dir_all(&from).expect("dir");
    let manifest = format!(
        r#"{{"fades_share":1,"host":"{host}","host_name":"Ana","lists":[{{"key":"k","name":"Set","access":"read","since":{since}}}]}}"#
    );
    std::fs::write(from.join("share.json"), manifest).expect("manifest");
}

#[test]
fn something_newly_shared_is_asked_about_on_arrival() {
    let mut h = Harness::new("shared-lists-offer");
    let dir = h.dir.join("sync");
    *h.app.sync.borrow_mut() = SyncHost::new(Config {
        dir: Some(dir.clone()),
        ..Config::offline()
    });
    h.app.settings.fades_sync.discoverable = false;
    h.app.settings.fades_sync.off = true;
    let host = listed_host(&mut h);
    let ana = DeviceId::parse(&host).expect("id");
    offered(&dir, ana, 1);
    h.frame();
    assert!(h.app.sync.borrow().offer_ask.is_none(), "switched off");
    h.app.settings.fades_sync.off = false;
    h.app.settings.fades_sync.guests[0].address = "127.0.0.1:1".into();
    h.frame();
    h.frame();
    let asked = h.app.sync.borrow().offer_ask.as_ref().map(|a| a.0.clone());
    let asked = asked.expect("a question");
    assert_eq!((asked.from.as_str(), asked.name.as_str()), ("Ana", "Set"));
    // Escape is no answer.
    h.press_key(egui::Key::Escape);
    h.frame();
    assert_eq!(h.app.settings.fades_sync.guests[0].answers, []);
    h.frame();
    h.press_key(egui::Key::Enter);
    h.frame();
    let guest = &h.app.settings.fades_sync.guests[0];
    assert!(guest.answers[0].accepted, "{guest:?}");
    // Its music goes into the collection preselected in the question.
    assert_eq!(guest.collection, h.app.settings.collections.list()[0].name);
    h.frame();
    assert!(h.app.sync.borrow().offer_ask.is_none(), "asked once");
}

/// Accepting from one of own devices that lists this one as someone else's
/// makes it someone else's here: the sharing terms come first, only a click
/// agrees, and the list then goes where the question said.
#[test]
fn accepting_from_a_device_whose_roles_differ_asks_for_the_sharing_terms() {
    use crate::sync_host::guests::Role;
    let mut h = Harness::new("shared-lists-terms");
    let dir = h.dir.join("sync");
    *h.app.sync.borrow_mut() = SyncHost::new(Config {
        dir: Some(dir.clone()),
        ..Config::offline()
    });
    h.app.settings.fades_sync.discoverable = false;
    let ana = DeviceId::from_bytes([7; 32]);
    let own = DeviceId::from_bytes([1; 32]);
    let s = h.app.settings.fades_sync.with_device(&ana.to_string(), own);
    let s = s
        .expect("own device")
        .with_peer_roles(|_| Some(Role::Someone));
    h.app.settings.fades_sync = s.expect("heard");
    h.app.settings.fades_sync.devices[0].address = "127.0.0.1:1".into();
    offered(&dir, ana, 1);
    h.frame();
    h.frame();
    assert!(h.app.sync.borrow().offer_ask.is_some(), "a question");
    h.press_key(egui::Key::Enter);
    h.frame();
    assert!(h.app.sync.borrow().scope.agreeing.is_some(), "the terms");
    assert_eq!(h.app.settings.fades_sync.devices.len(), 1, "not yet");
    h.press_key(egui::Key::Enter);
    h.frame();
    assert_eq!(h.app.settings.fades_sync.devices.len(), 1, "only a click");
    super::fades_sync::click_text(&mut h, "I agree");
    let s = &h.app.settings.fades_sync;
    assert!(s.devices.is_empty(), "someone else's now");
    assert!(s.guests[0].answers[0].accepted, "{:?}", s.guests[0]);
    assert_eq!(
        s.guests[0].collection,
        h.app.settings.collections.list()[0].name
    );
}
