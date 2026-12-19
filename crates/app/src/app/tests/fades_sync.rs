//! Fades Sync in the whole app: settings another device changed are put in
//! on the screen's thread, after a copy of what they replace is kept. The
//! host here is the offline one: nothing runs on the network.

use fades_syncdata::settings::{CAT_KITS, CAT_PREFS};
use fades_syncdata::{Change, Item};

use eframe::egui;

use super::Harness;
use crate::wifi_sync::portable;
use crate::wifi_sync::things::backup;

#[test]
fn an_arrived_preference_is_put_in_and_the_old_one_kept() {
    let mut h = Harness::new("fades-sync-prefs");
    let was = h.app.settings.quantize;
    let page = portable::page("decks").expect("page");
    let mut sent = h.app.settings.clone();
    sent.quantize = !was;
    let backups = h.dir.join("Backups");
    h.app.sync.borrow_mut().arrive(
        vec![Change::Put(Item {
            category: CAT_PREFS.into(),
            name: "decks".into(),
            bytes: portable::encode(&sent, page),
        })],
        backups.clone(),
    );
    h.frame();
    assert_eq!(h.app.settings.quantize, !was, "the other device's value");
    let kept = backup::latest(&backups).expect("a copy was kept");
    assert_eq!(kept.count, 1);
}

#[test]
fn an_unknown_kit_removal_changes_nothing_else_and_nothing_breaks() {
    let mut h = Harness::new("fades-sync-kit");
    let before = h.app.settings.clone();
    h.app.sync.borrow_mut().arrive(
        vec![Change::Delete {
            category: CAT_KITS.into(),
            name: "not-here".into(),
        }],
        h.dir.join("Backups"),
    );
    h.frame();
    assert_eq!(h.app.settings.quantize, before.quantize);
    assert!(
        h.app.sync.borrow_mut().take_arrived().0.is_empty(),
        "taken once"
    );
}

/// A track another device synced whose audio is not on this one shows
/// greyed with the reason, does not load, and is left out of analysis.
#[test]
fn a_track_with_no_audio_here_is_greyed_and_never_loaded() {
    let mut h = Harness::new("fades-sync-no-audio");
    let id = {
        let lib = h.app.browser.library().unwrap();
        let conn = lib.sync_connection();
        conn.execute(
            "INSERT INTO tracks (path, uid, title) VALUES ('fades-sync:abc123', 'abc123', 'Elsewhere')",
            [],
        )
        .unwrap();
        conn.last_insert_rowid()
    };
    h.app.browser.refresh();
    h.frame();
    assert_eq!(
        h.app.browser.track_unavailable(id).as_deref(),
        Some("No audio on this device")
    );
    // Analysis and rescans leave out what `track_unavailable` names.
    assert!(h.app.library_request(id).is_none(), "not loaded");
    h.frame();
}

/// A device added by its ID alone takes the name it announces when it
/// connects, kept in the settings (so saved); a name the person typed stays.
#[test]
fn a_connected_device_names_itself_in_the_settings() {
    let mut h = Harness::new("fades-sync-names");
    let own = h.app.sync.borrow().device_id().expect("id");
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    h.app.settings.fades_sync = h
        .app
        .settings
        .fades_sync
        .with_device(&other.to_string(), own)
        .expect("added");
    let connected = |name: &str| fades_bep::NodeEvent::Connected {
        peer: other,
        name: name.into(),
        route: fades_bep::Route::Relay {
            relay: "relay://x".into(),
            incoming: false,
        },
    };
    h.app.sync.borrow_mut().hear(&connected("Studio Mac"));
    h.frame();
    let d = &h.app.settings.fades_sync.devices[0];
    assert_eq!((d.name.as_str(), d.learned), ("Studio Mac", true));
    h.app.settings.fades_sync = h
        .app
        .settings
        .fades_sync
        .with_name(&other.to_string(), "Home");
    h.app.sync.borrow_mut().hear(&connected("Renamed Mac"));
    h.frame();
    assert_eq!(h.app.settings.fades_sync.devices[0].name, "Home");
}

#[test]
fn the_offline_app_has_an_id_and_runs_nothing() {
    let h = Harness::new("fades-sync-idle");
    let host = h.app.sync.borrow();
    let view = host.view(&h.app.settings.fades_sync);
    assert!(view.id.is_ok());
    assert!(!view.running && view.devices.is_empty());
}

/// A device that is not listed asked to connect: the question shows
/// anywhere in the app; Escape sets it aside (nothing added, not asked
/// again), Enter accepts (listed with its own name). Never automatic.
#[test]
fn a_device_asking_to_connect_is_asked_about_and_only_the_answer_adds_it() {
    let mut h = Harness::new("fades-sync-request");
    let (one, two) = (
        fades_bep::DeviceId::from_bytes([9; 32]),
        fades_bep::DeviceId::from_bytes([8; 32]),
    );
    let asks = |device, name: &str| fades_bep::NodeEvent::PendingDevice {
        device,
        name: name.into(),
        address: "127.0.0.2:50000".into(),
    };
    let settings = h.app.settings.fades_sync.clone();
    h.app
        .sync
        .borrow_mut()
        .hear_request(&asks(one, "iPad"), &settings);
    h.frame();
    h.frame();
    assert!(
        h.app.sync.borrow().request_ask.is_some(),
        "the question is on show"
    );
    assert!(
        h.app.settings.fades_sync.devices.is_empty(),
        "not accepted by itself"
    );
    h.press_key(egui::Key::Escape);
    h.frame();
    assert!(h.app.sync.borrow().request().is_none(), "set aside");
    assert_eq!(h.app.settings.fades_sync.devices, []);
    let settings = h.app.settings.fades_sync.clone();
    h.app
        .sync
        .borrow_mut()
        .hear_request(&asks(one, "iPad"), &settings);
    assert!(h.app.sync.borrow().request().is_none(), "not asked again");
    h.app
        .sync
        .borrow_mut()
        .hear_request(&asks(two, "Laptop"), &settings);
    h.frame();
    h.frame();
    h.press_key(egui::Key::Enter);
    h.frame();
    let devices = &h.app.settings.fades_sync.devices;
    assert_eq!(devices.len(), 1, "accepted");
    assert_eq!(
        (devices[0].id.clone(), devices[0].name.as_str()),
        (two.to_string(), "Laptop")
    );
    assert!(
        h.app.settings.fades_sync.active().is_empty(),
        "nothing syncs before what to sync is chosen"
    );
}

/// The one gate: a listed device (added or accepted) stays out of every
/// sync until Music is chosen once, also after a restart (the settings read
/// back); the choice then applies to every device, and a paused one stays
/// out.
#[test]
fn nothing_syncs_with_any_device_until_music_is_chosen() {
    use crate::sync_host::settings::Music;
    let mut h = Harness::new("fades-sync-gate");
    let own = h.app.sync.borrow().device_id().expect("id");
    let (one, two) = (
        fades_bep::DeviceId::from_bytes([9; 32]).to_string(),
        fades_bep::DeviceId::from_bytes([8; 32]).to_string(),
    );
    let s = h
        .app
        .settings
        .fades_sync
        .with_device(&one, own)
        .expect("one");
    let s = s.with_device(&two, own).expect("two");
    h.app.settings.fades_sync = s;
    h.frame();
    assert!(h.app.settings.fades_sync.active().is_empty(), "not chosen");
    let text = serde_json::to_string(&h.app.settings.fades_sync).expect("json");
    h.app.settings.fades_sync = serde_json::from_str(&text).expect("read");
    h.frame();
    assert!(h.app.settings.fades_sync.active().is_empty(), "still not");
    let s = h.app.settings.fades_sync.with_music(Music::All);
    h.app.settings.fades_sync = s.with_paused(&two, true);
    h.frame();
    let s = &h.app.settings.fades_sync;
    assert_eq!(s.active().len(), 1, "the one not paused");
    assert!(
        s.devices.iter().all(|d| d.scope.is_whole()),
        "for every device"
    );
}

/// While the Fades Sync page shows, a request to connect is a card on the
/// page, not the question over the app; the request stays waiting.
#[test]
fn the_page_asks_about_a_request_itself_while_it_shows() {
    let mut h = Harness::new("fades-sync-request-page");
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    let settings = h.app.settings.fades_sync.clone();
    h.app.sync.borrow_mut().hear_request(
        &fades_bep::NodeEvent::PendingDevice {
            device: other,
            name: "iPad".into(),
            address: "127.0.0.2:50000".into(),
        },
        &settings,
    );
    // The page marks itself seen each time it draws; a slow frame on a busy
    // machine must not make it look closed.
    for _ in 0..2 {
        h.app.sync.borrow_mut().scope.page_seen = Some(std::time::Instant::now());
        h.frame();
    }
    let host = h.app.sync.borrow();
    assert!(host.request_ask.is_none(), "no question over the app");
    assert_eq!(host.request().map(|r| r.id), Some(other), "still waiting");
}

/// Someone else's device added by its ID takes the name it announces too,
/// and stays out of this person's own devices.
#[test]
fn an_added_guest_names_itself_and_is_not_an_own_device() {
    let mut h = Harness::new("fades-sync-guest-name");
    let own = h.app.sync.borrow().device_id().expect("id");
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    h.app.settings.fades_sync = h
        .app
        .settings
        .fades_sync
        .with_role(crate::sync_host::guests::Role::Someone, other, "", own)
        .expect("added");
    h.app
        .sync
        .borrow_mut()
        .hear(&fades_bep::NodeEvent::Connected {
            peer: other,
            name: "Sam's Mac".into(),
            route: fades_bep::Route::Direct {
                addr: "tcp://192.168.1.9:22000".into(),
                incoming: false,
            },
        });
    h.frame();
    h.frame();
    let sync = &h.app.settings.fades_sync;
    assert!(sync.devices.is_empty(), "not one of my own");
    assert_eq!(sync.guests[0].name, "Sam's Mac");
    assert!(sync.sharing().is_empty(), "nothing shared");
}

/// Nothing browses for nearby devices until the Add device dialog opens,
/// and it stops when it closes, whatever Discoverable says.
#[test]
fn the_nearby_browse_runs_only_while_the_add_dialog_is_open() {
    let mut h = Harness::new("fades-sync-nearby");
    h.app.settings.fades_sync.discoverable = false;
    h.frame();
    h.frame();
    assert!(!h.app.sync.borrow().browsing(), "closed: nothing runs");
    h.app.sync.borrow_mut().scope.adding = true;
    h.frame();
    h.frame();
    assert!(h.app.sync.borrow().browsing(), "open: it browses");
    h.app.sync.borrow_mut().scope.adding = false;
    h.frame();
    assert!(!h.app.sync.borrow().browsing(), "closed again: stopped");
}

#[test]
fn link_sends_its_discovery_to_the_devices_connected_on_the_network() {
    let mut h = Harness::new("fades-sync-link-peers");
    let direct = |n: u8, addr: &str| fades_bep::NodeEvent::Connected {
        peer: fades_bep::DeviceId::from_bytes([n; 32]),
        name: format!("device {n}"),
        route: fades_bep::Route::Direct {
            addr: addr.into(),
            incoming: false,
        },
    };
    h.app.link.enable(true);
    h.app
        .sync
        .borrow_mut()
        .hear(&direct(7, "tcp://192.168.1.9:22000"));
    h.app
        .sync
        .borrow_mut()
        .hear(&direct(8, "tcp://8.8.8.8:22000"));
    h.frame();
    let shown = |h: &Harness| -> Vec<String> {
        h.app.link.peers().iter().map(ToString::to_string).collect()
    };
    assert_eq!(shown(&h), ["192.168.1.9:20809"], "only the LAN device");
    h.app
        .sync
        .borrow_mut()
        .hear(&fades_bep::NodeEvent::Disconnected {
            peer: fades_bep::DeviceId::from_bytes([7; 32]),
            reason: "closed".into(),
        });
    h.frame();
    assert!(shown(&h).is_empty(), "gone with its connection");
    h.app.link.enable(false);
}

/// A connected device says how it lists this one: the app keeps it in the
/// settings (so saved), and one of own devices that says someone else's
/// takes nothing of the library from then on.
#[test]
fn how_a_device_lists_this_one_is_kept_in_the_settings() {
    use crate::sync_host::guests::Role;

    let mut h = Harness::new("fades-sync-roles");
    let own = h.app.sync.borrow().device_id().expect("id");
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    h.app.settings.fades_sync = h
        .app
        .settings
        .fades_sync
        .with_device(&other.to_string(), own)
        .expect("added")
        .with_music(crate::sync_host::settings::Music::All);
    assert_eq!(h.app.settings.fades_sync.agreed().active().len(), 1);
    h.app
        .sync
        .borrow_mut()
        .hear(&fades_bep::NodeEvent::Greeted {
            peer: other,
            role: Role::Someone.word().into(),
        });
    h.frame();
    let s = &h.app.settings.fades_sync;
    assert_eq!(s.devices[0].peer_role, Some(Role::Someone));
    assert_eq!(s.roles_differ(&other.to_string()), Some(Role::Me));
    assert!(s.agreed().active().is_empty(), "nothing of the library");
    let view = h.app.sync.borrow().view(s);
    assert_eq!(view.devices[0].roles_differ, Some(Role::Me));
}

/// An audio file that arrives from another device shows in the Sync
/// page's list of tracks coming, by its name, marked as arrived; one that
/// fails shows with its reason; a file of another folder does not show.
#[test]
fn an_arrived_audio_file_shows_in_the_list_of_tracks_coming() {
    use crate::transfer_list::State;
    use fades_bep::engine::SyncEvent;

    let mut h = Harness::new("fades-sync-transfers");
    let other = fades_bep::DeviceId::from_bytes([5; 32]);
    let folder = "fades-audio-test";
    let path = h.dir.join("audio");
    let mut sync = h.app.sync.borrow_mut();
    sync.receive_audio(other, folder, path);
    sync.hear_sync(&SyncEvent::Pulled {
        folder: folder.into(),
        name: "u1/Artist - Title.mp3".into(),
        bytes: 10,
    });
    sync.hear_sync(&SyncEvent::PullFailed {
        folder: folder.into(),
        name: "u2/Other.flac".into(),
        reason: "the device went away".into(),
    });
    sync.hear_sync(&SyncEvent::Pulled {
        folder: "fades-catalog".into(),
        name: "list.json".into(),
        bytes: 10,
    });
    drop(sync);
    h.frame();
    let view = h.app.sync.borrow().view(&h.app.settings.fades_sync);
    let rows: Vec<(&str, &State)> = view
        .transfers
        .rows()
        .map(|e| (e.name.as_str(), &e.state))
        .collect();
    assert_eq!(
        rows,
        [
            ("Other", &State::Failed("the device went away".into())),
            ("Artist - Title", &State::Arrived),
        ]
    );
    assert_eq!(view.transfers.arrived(), 1);
    assert!(view.transfers.active(), "a failure stays in sight");
}

/// A click on the one text that reads `text` on screen.
pub(super) fn click_text(h: &mut Harness, text: &str) {
    let shapes = super::cues::frame_with(h, Vec::new());
    let found = super::cues::texts(&shapes);
    let at = found
        .iter()
        .find(|(t, _)| t == text)
        .unwrap_or_else(|| panic!("{text} is not drawn: {found:?}"))
        .1
        .center();
    super::cues::click(h, at, egui::PointerButton::Primary);
    h.frame();
}

/// Over the app too, someone else's device is accepted only once the
/// sharing terms are agreed to; Cancel asks about the device again.
#[test]
fn accepting_as_someone_elses_over_the_app_asks_for_the_sharing_terms() {
    use crate::sync_host::terms::Pairing;
    let mut h = Harness::new("fades-sync-request-terms");
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    let settings = h.app.settings.fades_sync.clone();
    h.app.sync.borrow_mut().hear_request(
        &fades_bep::NodeEvent::PendingDevice {
            device: other,
            name: "Sam".into(),
            address: "127.0.0.2:50000".into(),
        },
        &settings,
    );
    h.frame();
    h.frame();
    click_text(&mut h, "Accept as someone else's");
    assert_eq!(
        h.app.sync.borrow().scope.agreeing,
        Some(Pairing::Request(other))
    );
    assert!(h.app.settings.fades_sync.guests.is_empty(), "not yet");
    click_text(&mut h, "Cancel");
    h.frame();
    assert!(
        h.app.settings.fades_sync.guests.is_empty(),
        "nothing accepted"
    );
    assert!(h.app.sync.borrow().request_ask.is_some(), "asked again");
    click_text(&mut h, "Accept as someone else's");
    click_text(&mut h, "I agree");
    assert_eq!(h.app.settings.fades_sync.guests.len(), 1, "accepted");
    assert!(
        h.app.settings.fades_sync.devices.is_empty(),
        "not one of my own"
    );
    assert!(h.app.sync.borrow().request().is_none(), "answered");
}
