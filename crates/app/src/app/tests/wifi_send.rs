//! Send and accept in the whole app: two apps in one process over loopback,
//! each in a folder of its own. Nothing leaves 127.0.0.1, no Bonjour (the
//! devices Bonjour would have found are handed to the sender), nothing of the
//! user's. The wire's own security tests are in `fades-wifisync`.

use std::net::Ipv4Addr;
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui;
use fades_control::device::Device;
use fades_control::{Action, MappingSet};
use fades_wifisync::Fingerprint;
use fades_wifisync::discovery::Found;

use super::wifi_share::{
    all_identified, app_on_file, app_on_file_with, identify_tracks, owner_with_playlists,
    playlist_of, pump, track_named,
};
use super::wifi_share::{controls_with, things_phase};
use super::{Harness, RATE, write_wav};
use crate::controls::Controls;
use crate::wifi_sync::send::Status;
use crate::wifi_sync::things::Phase;
use crate::wifi_sync::{request, timer};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Receive on, for an hour from now, and the listener up.
fn receive_on(h: &mut Harness) {
    h.app.settings.wifi_sync.receive_hours = 1;
    h.app.settings.wifi_sync.receive_until = timer::until_from(now(), 1);
    h.until("the receiver listens", |a| a.wifi.borrow().listening());
}

fn status(h: &Harness) -> Status {
    h.app
        .wifi
        .borrow()
        .send_view()
        .expect("the popup is open")
        .status
}

fn node_of(h: &mut Harness, name: &str) -> i64 {
    h.app
        .browser
        .library()
        .unwrap()
        .nodes()
        .unwrap()
        .into_iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("no list {name}"))
        .id
}

fn fingerprint(h: &Harness) -> Fingerprint {
    h.app.wifi.borrow().fingerprint().expect("an identity")
}

fn incoming(h: &Harness) -> usize {
    h.app.wifi.borrow().incoming().len()
}

/// What Bonjour would have found: the receiver, by its name and fingerprint.
fn see(sender: &mut Harness, receiver: &Harness) -> Fingerprint {
    let wifi = receiver.app.wifi.borrow();
    let fp = wifi.fingerprint().expect("an identity");
    let found = Found {
        name: "Receiver".to_owned(),
        addresses: vec![Ipv4Addr::LOCALHOST],
        port: wifi.port().expect("listening"),
        fingerprint_prefix: fp.to_hex(),
    };
    drop(wifi);
    sender.app.wifi.borrow_mut().see_receiver(found);
    fp
}

fn send(sender: &mut Harness, receiver: &Harness) -> Result<(), String> {
    let fp = see(sender, receiver);
    let settings = sender.app.settings.wifi_sync.clone();
    // As the popup does: the tracks go with their places in these folders.
    sender
        .app
        .wifi
        .borrow()
        .use_roots(fades_library::received::Roots {
            music: vec![sender.dir.join("")],
            received: Vec::new(),
        });
    sender.app.wifi.borrow_mut().send_to(&settings, &fp)
}

/// The owner (named Sam) with the popup of "Shared" open.
fn sender_of_shared() -> Harness {
    let mut mac = owner_with_playlists();
    mac.app.settings.wifi_sync.name = "Sam".to_owned();
    mac.frame();
    let node = node_of(&mut mac, "Shared");
    mac.app.wifi.borrow_mut().begin_send_playlist(node);
    mac
}

fn offer_arrives(sender: &mut Harness, receiver: &mut Harness) {
    pump(sender, receiver, "the offer arrives", |_, r| {
        incoming(r) > 0
    });
}

fn accept(receiver: &mut Harness) {
    let id = receiver.app.wifi.borrow().incoming()[0].id;
    let settings = receiver.app.settings.wifi_sync.clone();
    receiver
        .app
        .wifi
        .borrow_mut()
        .accept_offer(
            &settings,
            id,
            // As the popup does, into a collection's folder for receiving.
            Some(crate::wifi_sync::receive::Into {
                collection: "Collection".to_owned(),
                folder: receiver.dir.join("Received"),
                layout: None,
            }),
        )
        .unwrap();
}

#[test]
fn receive_is_off_by_default_and_nothing_listens_or_is_announced() {
    let mut h = app_on_file("send-off");
    assert_eq!(h.app.settings.wifi_sync.receive_until, 0);
    for _ in 0..5 {
        h.frame();
    }
    let wifi = h.app.wifi.borrow();
    assert!(!wifi.listening(), "no listener");
    let view = wifi.receive_view();
    assert!(!view.listening && !view.announced && view.left.is_none());
    assert_eq!(view.hours, 1, "the default is one hour");
}

#[test]
fn receive_turns_itself_off_when_its_time_is_up_and_says_so() {
    let mut h = app_on_file("send-expire");
    h.app.settings.wifi_sync.receive_hours = 1;
    h.app.settings.wifi_sync.receive_until = now() + 2;
    h.until("the receiver listens", |a| a.wifi.borrow().listening());
    assert!(h.app.wifi.borrow().receive_view().left.is_some());
    h.until("the time is up", |a| {
        a.settings.wifi_sync.receive_until == 0
    });
    h.frame();
    h.frame();
    let wifi = h.app.wifi.borrow();
    assert!(!wifi.listening(), "the listener stopped");
    let view = wifi.receive_view();
    assert!(!view.listening && !view.announced);
    assert_eq!(
        view.notice.as_deref(),
        Some("Receiving turned off after 1 hour")
    );
}

#[test]
fn a_restart_does_not_extend_receive_and_a_stored_end_is_never_longer_than_twelve_hours() {
    // Closed with Receive on, opened after its end: off at once.
    let mut h = app_on_file("send-restart");
    h.app.settings.wifi_sync.receive_hours = 1;
    h.app.settings.wifi_sync.receive_until = now().saturating_sub(10);
    h.frame();
    h.frame();
    assert!(!h.app.wifi.borrow().listening());
    assert_eq!(h.app.settings.wifi_sync.receive_until, 0);
    // A file edited to last for ever lasts at most twelve hours.
    let mut edited = app_on_file("send-edited");
    edited.app.settings.wifi_sync.receive_hours = 255;
    edited.app.settings.wifi_sync.receive_until = u64::MAX;
    edited.until("the receiver listens", |a| a.wifi.borrow().listening());
    let view = edited.app.wifi.borrow().receive_view();
    assert!(
        view.left
            .is_some_and(|left| left <= std::time::Duration::from_hours(12))
    );
    assert_eq!(view.hours, 1, "an hour that is not offered is the default");
}

/// The list of the tracks coming showed the one track `name` arriving, and
/// shows nothing once it came.
fn listed_as_the_one_arrival(receiver: &Harness, name: &str) {
    let transfers = receiver.app.wifi.borrow().last_transfers();
    assert_eq!((transfers.arrived(), transfers.total()), (1, 1));
    let rows: Vec<_> = transfers.rows().collect();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].name.contains(name), "{}", rows[0].name);
    assert_eq!(rows[0].state, crate::transfer_list::State::Arrived);
    assert!(
        !receiver.app.wifi.borrow().view().transfers.active(),
        "nothing left to show once all came"
    );
}

#[test]
fn nothing_is_taken_before_accept_and_accept_brings_exactly_the_playlist_with_its_audio() {
    let mut sender = sender_of_shared();
    let mut receiver = app_on_file("send-receiver");
    receive_on(&mut receiver);
    // The receiver already has Alpha: it is not copied twice.
    receiver
        .app
        .browser
        .add_files(&[super::wav_from(&receiver.dir, "Alpha", Some(100))]);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);

    let waiting = receiver.app.wifi.borrow().incoming();
    assert_eq!(waiting.len(), 1);
    assert!(
        waiting[0]
            .text
            .starts_with("Sam wants to send you \"Shared\" (2 tracks, "),
        "{}",
        waiting[0].text
    );
    assert!(
        waiting[0].text.ends_with(", with audio)"),
        "{}",
        waiting[0].text
    );
    assert!(matches!(
        status(&sender),
        Status::Waiting(_) | Status::Offering(_)
    ));

    // Frames pass with the popup up: nothing is read, nothing is copied.
    for _ in 0..30 {
        sender.frame();
        receiver.frame();
    }
    assert_eq!(receiver.app.browser.received(), []);
    let view = receiver.app.wifi.borrow().view();
    assert_eq!(view.givers, Vec::new());
    assert!(!receiver.dir.join("Received").join("Sam").exists());
    assert!(
        matches!(status(&sender), Status::Waiting(_)),
        "{:?}",
        status(&sender)
    );

    accept(&mut receiver);
    pump(&mut sender, &mut receiver, "the copy", |s, _| {
        matches!(status(s), Status::Done(_) | Status::Failed(_))
    });
    assert!(
        matches!(status(&sender), Status::Done(_)),
        "{:?}",
        status(&sender)
    );
    receiver.frame();

    let received = receiver.app.browser.received();
    assert_eq!(received.len(), 1);
    let device = received[0].0.clone();
    {
        let lib = receiver.app.browser.library().unwrap();
        let names: Vec<String> = lib
            .remote_playlists(&device)
            .unwrap()
            .into_iter()
            .map(|n| n.name)
            .collect();
        assert_eq!(names, ["Shared"], "no Private, no other list");
    }
    let folder = receiver.dir.join("Received").join("Sam");
    let copies = std::fs::read_dir(&folder).unwrap().count();
    assert_eq!(copies, 1, "only Beta is copied");
    listed_as_the_one_arrival(&receiver, "Beta");
    // Filed under Sam at the place Sam keeps it, and noted as received.
    let beta = receiver
        .app
        .browser
        .library()
        .unwrap()
        .tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.path.contains("Beta"))
        .unwrap();
    assert!(
        std::path::Path::new(&beta.path).starts_with(&folder),
        "{}",
        beta.path
    );
    let noted = receiver
        .app
        .browser
        .library()
        .unwrap()
        .received_file(beta.id)
        .unwrap()
        .unwrap();
    assert_eq!(noted.origin, fades_library::received::Origin::Share);
    assert!(
        std::path::Path::new(&beta.path).ends_with(&noted.place) && noted.place.contains("Beta"),
        "the place came with it: {} at {}",
        noted.place,
        beta.path
    );
    // The token is spent: the same offer cannot be taken again, and the
    // sender holds nothing open.
    assert!(!sender.app.wifi.borrow().send_view().unwrap().status.live());
}

#[test]
fn audio_that_is_here_is_not_copied_again_while_the_receiver_still_identifies_its_tracks() {
    let mut sender = sender_of_shared();
    // The receiver identifies its tracks slowly, and Alpha, which it
    // already has, comes last: the rows are in long before it is known.
    let mut receiver = app_on_file_with("send-slow-identity", |config| {
        config.timing.between_files = std::time::Duration::from_millis(100);
    });
    receive_on(&mut receiver);
    let mut files: Vec<_> = (1..=5)
        .map(|n| super::wav_from(&receiver.dir, &format!("Other {n}"), Some(1000 + n * 100)))
        .collect();
    files.push(super::wav_from(&receiver.dir, "Alpha", Some(100)));
    receiver.app.browser.add_files(&files);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    accept(&mut receiver);
    pump(&mut sender, &mut receiver, "the copy", |s, _| {
        matches!(status(s), Status::Done(_) | Status::Failed(_))
    });
    assert!(
        matches!(status(&sender), Status::Done(_)),
        "{:?}",
        status(&sender)
    );
    let folder = receiver.dir.join("Received").join("Sam");
    let copied: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(copied.len(), 1, "only Beta is copied: {copied:?}");
}

#[test]
fn a_transfer_is_noted_in_the_one_received_and_the_one_sent_list_with_who_when_and_where() {
    let mut sender = sender_of_shared();
    let mut receiver = app_on_file("send-lists");
    receive_on(&mut receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    accept(&mut receiver);
    pump(&mut sender, &mut receiver, "the copy", |s, _| {
        matches!(status(s), Status::Done(_) | Status::Failed(_))
    });
    assert!(matches!(status(&sender), Status::Done(_)));
    // Each side notes the copy in its own time: wait for both notes.
    let noted = |h: &mut Harness, name: &str| {
        let lib = h.app.browser.library().unwrap();
        lib.nodes()
            .unwrap()
            .into_iter()
            .find(|n| n.name == name)
            .map_or(0, |n| lib.entry_comments(n.id).unwrap().len())
    };
    let start = std::time::Instant::now();
    while noted(&mut receiver, "Received") < 2 || noted(&mut sender, "Sent") < 2 {
        assert!(start.elapsed() < super::WAIT, "timed out: both lists noted");
        sender.frame();
        receiver.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let lines = |h: &mut Harness, name: &str| {
        let lib = h.app.browser.library().unwrap();
        let lists: Vec<_> = lib
            .nodes()
            .unwrap()
            .into_iter()
            .filter(|n| n.name == name)
            .collect();
        assert_eq!(lists.len(), 1, "exactly one list named {name}");
        lib.entry_comments(lists[0].id).unwrap()
    };
    let got = lines(&mut receiver, "Received");
    assert_eq!(got.len(), 2, "both tracks of the offer were copied");
    for line in &got {
        assert!(line.starts_with("Received from Sam · 20"), "{line}");
        assert!(line.ends_with(" · Wi-Fi"), "{line}");
    }
    let went = lines(&mut sender, "Sent");
    assert_eq!(went.len(), 2);
    assert!(went[0].starts_with("Sent to "), "{}", went[0]);
    assert!(went[0].ends_with(" · Wi-Fi"), "{}", went[0]);
    // A second transfer of the same tracks reuses both lists: one entry each,
    // one more line on it.
    let lib = sender.app.browser.library().unwrap();
    let node = lib
        .transfer_list(fades_library::transfer_lists::Direction::Sent)
        .unwrap();
    let tracks = lib.node_tracks(node).unwrap();
    lib.record_transfer(
        fades_library::transfer_lists::Direction::Sent,
        &tracks,
        "Sent to Kim · 2026-12-09 15:00 · Wi-Fi",
    )
    .unwrap();
    let again = lines(&mut sender, "Sent");
    assert_eq!(again.len(), 2);
    assert!(again[0].contains(" | Sent to Kim"), "{}", again[0]);
}

#[test]
fn decline_leaves_no_trace_and_tells_the_sender() {
    let mut sender = sender_of_shared();
    let mut receiver = app_on_file("send-decline");
    receive_on(&mut receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    let id = receiver.app.wifi.borrow().incoming()[0].id;
    let settings = receiver.app.settings.wifi_sync.clone();
    receiver.app.wifi.borrow_mut().decline_offer(&settings, id);
    pump(&mut sender, &mut receiver, "the answer", |s, _| {
        matches!(status(s), Status::Declined(_) | Status::Failed(_))
    });
    assert!(
        matches!(status(&sender), Status::Declined(_)),
        "{:?}",
        status(&sender)
    );
    for _ in 0..10 {
        receiver.frame();
    }
    assert_eq!(incoming(&receiver), 0);
    let view = receiver.app.wifi.borrow().view();
    assert_eq!(view.givers, Vec::new());
    assert!(
        view.receive.blocked.is_empty(),
        "nobody is blocked by a plain decline"
    );
    assert_eq!(receiver.app.browser.received(), []);
    assert!(!receiver.dir.join("Received").exists());
    assert!(!receiver.dir.join("incoming").exists());
}

#[test]
fn a_blocked_device_is_dropped_before_any_popup_until_it_is_unblocked() {
    let mut sender = sender_of_shared();
    let mut receiver = app_on_file("send-block");
    receive_on(&mut receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    let id = receiver.app.wifi.borrow().incoming()[0].id;
    let settings = receiver.app.settings.wifi_sync.clone();
    receiver.app.wifi.borrow_mut().block_sender(&settings, id);
    let blocked = receiver.app.wifi.borrow().receive_view().blocked;
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].0, fingerprint(&sender));
    assert_eq!(blocked[0].1, "Sam");
    pump(&mut sender, &mut receiver, "the answer", |s, _| {
        !status(s).live()
    });

    // The same device offers again: nothing reaches the screen.
    sender.app.wifi.borrow_mut().close_send();
    let node = node_of(&mut sender, "Shared");
    sender.app.wifi.borrow_mut().begin_send_playlist(node);
    send(&mut sender, &receiver).unwrap();
    pump(&mut sender, &mut receiver, "the refusal", |s, _| {
        matches!(status(s), Status::Failed(_) | Status::Declined(_))
    });
    for _ in 0..10 {
        receiver.frame();
    }
    assert_eq!(incoming(&receiver), 0, "dropped before any popup");

    // Unblocked, it can offer again.
    let sender_fp = fingerprint(&sender);
    receiver.app.wifi.borrow_mut().unblock(&sender_fp);
    assert_eq!(receiver.app.wifi.borrow().receive_view().blocked, []);
    sender.app.wifi.borrow_mut().close_send();
    sender.app.wifi.borrow_mut().begin_send_playlist(node);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
}

#[test]
fn closing_the_send_popup_cancels_an_offer_nobody_answered() {
    let mut sender = sender_of_shared();
    let mut receiver = app_on_file("send-cancel");
    receive_on(&mut receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    sender.app.wifi.borrow_mut().close_send();
    // Accepting a cancelled offer takes nothing: the token no longer works.
    accept(&mut receiver);
    pump(&mut sender, &mut receiver, "the refused take", |_, r| {
        matches!(
            r.app.wifi.borrow().tablet_phase(),
            crate::wifi_sync::Phase::Failed(_) | crate::wifi_sync::Phase::Done(_)
        )
    });
    assert_eq!(receiver.app.browser.received(), []);
    assert!(!receiver.dir.join("Received").exists());
    assert!(!receiver.dir.join("incoming").exists());
}

/// A deck plays on the sender: what it shares still goes, at the
/// background's pace (one turn among the background work), and the
/// receiver gets it during the set.
///
/// The track is short and the deck loops it whole: the set lasts as long as
/// the copy takes, however slow the machine, while the work waited for (the
/// track's measures, which hold the turn first, then its copy) stays small.
#[test]
fn a_deck_playing_on_the_sender_still_serves_the_shared_playlist() {
    use fades_engine::{Command, DeckCommand, LoopRange};

    const SECONDS: usize = 10;
    let mut sender = app_on_file("send-deck");
    sender.app.settings.wifi_sync.name = "Sam".to_owned();
    let played = write_wav(
        &sender.dir,
        "Played",
        &vec![3000i16; 2 * RATE as usize * SECONDS],
    );
    sender.app.browser.add_files(&[played]);
    identify_tracks(&mut sender);
    sender.until("every track is identified", all_identified);
    playlist_of(&mut sender, "Set", &["Played"]);
    let track = track_named(&mut sender, "Played");
    sender.app.load_from_library(0, track);
    sender.until_engine("deck A loads", |s| s.decks[0].loaded);
    sender.press(Action::PlayPause { deck: 0 });
    sender.until_engine("deck A plays", |s| s.decks[0].playing);
    sender.app.outbox.push(Command::Deck(
        0,
        DeckCommand::SetLoop(Some(LoopRange {
            start_s: 0.0,
            end_s: SECONDS as f64,
            active: true,
        })),
    ));
    sender.app.flush();
    sender.until_engine("deck A loops", |s| s.decks[0].loop_active);
    sender.frame();
    assert!(sender.app.browser.background_paced(), "the set paces it");
    let node = node_of(&mut sender, "Set");
    sender.app.wifi.borrow_mut().begin_send_playlist(node);

    let mut receiver = app_on_file("send-deck-receiver");
    receive_on(&mut receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    accept(&mut receiver);
    pump(
        &mut sender,
        &mut receiver,
        "the copy during the set",
        |s, _| matches!(status(s), Status::Done(_) | Status::Failed(_)),
    );
    assert!(
        matches!(status(&sender), Status::Done(_)),
        "{}",
        crate::wifi_sync::send::status_text(&status(&sender))
    );
    assert!(
        sender.app.engine_state().decks[0].playing,
        "the deck kept playing"
    );
    receiver.frame();
    assert_eq!(receiver.app.browser.received().len(), 1, "it arrived");
}

/// The sender with a mapping table "Shared one" and the popup open on it.
fn mapping_sender() -> (Harness, String) {
    let mut mac = app_on_file("send-map-sender");
    mac.app.settings.wifi_sync.name = "Sam".to_owned();
    mac.app.controls = Some(controls_with(&[1], Some("Shared one")));
    let key = mac.app.controls.as_ref().unwrap().sync_items()[0]
        .key
        .clone();
    request::send_mapping(&key);
    mac.frame();
    assert!(
        mac.app.wifi.borrow().send_view().is_some(),
        "the popup opened"
    );
    (mac, key)
}

/// Controls that know the keyboard and no MIDI controller.
fn keyboard_only() -> Controls {
    let mut set = MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    };
    set.devices.push(Device::keyboard());
    Controls::detached_with_tables(set)
}

fn tables_of(h: &Harness) -> (usize, Vec<String>) {
    let set = &h.app.controls.as_ref().unwrap().set;
    (
        set.tables.len(),
        set.tables
            .iter()
            .filter(|t| t.active)
            .map(|t| t.name.clone())
            .collect(),
    )
}

#[test]
fn an_accepted_mapping_becomes_an_unused_table_and_nothing_changes_before_accept() {
    let (mut sender, _) = mapping_sender();
    let mut receiver = app_on_file("send-map-receiver");
    receiver.app.controls = Some(controls_with(&[7], None));
    receive_on(&mut receiver);
    let before = tables_of(&receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    for _ in 0..20 {
        sender.frame();
        receiver.frame();
    }
    assert_eq!(
        tables_of(&receiver),
        before,
        "nothing is applied before Accept"
    );
    assert!(matches!(things_phase(&receiver), Phase::Idle));

    accept(&mut receiver);
    pump(&mut sender, &mut receiver, "the import", |s, r| {
        matches!(things_phase(r), Phase::Imported(_) | Phase::Failed(_))
            && matches!(status(s), Status::Done(_) | Status::Failed(_))
    });
    let Phase::Imported(name) = things_phase(&receiver) else {
        panic!("{:?}", things_phase(&receiver));
    };
    assert!(name.contains("(from Sam)"), "{name}");
    let after = tables_of(&receiver);
    assert_eq!(after.0, before.0 + 1);
    assert_eq!(after.1, before.1, "the tables in use did not change");
    assert!(
        matches!(status(&sender), Status::Done(_)),
        "{:?}",
        status(&sender)
    );
}

#[test]
fn a_mapping_for_a_controller_the_receiver_does_not_have_is_refused_with_the_reason() {
    let (mut sender, _) = mapping_sender();
    let mut receiver = app_on_file("send-map-nocontroller");
    receiver.app.controls = Some(keyboard_only());
    receive_on(&mut receiver);
    let before = tables_of(&receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    accept(&mut receiver);
    pump(&mut sender, &mut receiver, "the refusal", |s, _| {
        matches!(status(s), Status::Done(_) | Status::Failed(_))
    });
    let Status::Failed(why) = status(&sender) else {
        panic!("{:?}", status(&sender));
    };
    assert!(why.contains("no controller of that name"), "{why}");
    assert_eq!(tables_of(&receiver), before, "nothing was put in");
}

#[test]
fn a_mapping_with_something_personal_in_it_cannot_be_sent() {
    let mut mac = app_on_file("send-map-personal");
    mac.app.controls = Some(controls_with(&[1], Some("/Users/someone/Private")));
    let key = mac.app.controls.as_ref().unwrap().sync_items()[0]
        .key
        .clone();
    request::send_mapping(&key);
    mac.frame();
    let view = mac.app.wifi.borrow().send_view().expect("the popup opened");
    assert!(view.summary.problem.is_some(), "{view:?}");
    let settings = mac.app.settings.wifi_sync.clone();
    let fp = Fingerprint::from_bytes([9; 32]);
    assert!(mac.app.wifi.borrow_mut().send_to(&settings, &fp).is_err());
}

#[test]
fn the_popups_draw_and_enter_or_escape_never_answer_an_offer() {
    let mut sender = sender_of_shared();
    let mut receiver = app_on_file("send-keys");
    receive_on(&mut receiver);
    send(&mut sender, &receiver).unwrap();
    offer_arrives(&mut sender, &mut receiver);
    // The incoming popup is up on the receiver, the send popup on the sender.
    receiver.frame();
    sender.frame();
    receiver.press_key(egui::Key::Enter);
    receiver.press_key(egui::Key::Escape);
    receiver.frame();
    assert_eq!(
        incoming(&receiver),
        1,
        "a key meant for a text field answers nothing"
    );
    assert_eq!(receiver.app.browser.received(), []);
    // The sender's popup is on the Sync page's neighbour too: the page draws.
    receiver
        .app
        .prefs
        .open_section(&receiver.ctx, crate::prefs::Section::FadesShare);
    receiver.frame();
}

#[test]
fn send_to_on_a_playlist_opens_the_popup_for_a_regular_playlist_only() {
    let mut mac = owner_with_playlists();
    let node = node_of(&mut mac, "Shared");
    request::send_playlist(node);
    mac.frame();
    let view = mac.app.wifi.borrow().send_view().expect("the popup opened");
    assert_eq!(view.summary.title, "Shared");
    assert_eq!(view.summary.count, 2);
    assert!(view.summary.problem.is_none());
    assert_eq!(view.status, Status::Choose);
    // A list that is not shareable (a folder id, nothing) says why.
    mac.app.wifi.borrow_mut().close_send();
    request::send_playlist(-1);
    mac.frame();
    let view = mac.app.wifi.borrow().send_view().expect("the popup opened");
    assert!(view.summary.problem.is_some());
}
