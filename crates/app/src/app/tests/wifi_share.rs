//! What the Fades Share tests of the whole app (`wifi_send`) set up: apps on
//! a library file of their own, tracks every one of which has its identity,
//! playlists, a generic MIDI controller. Two apps in one process over
//! loopback, each in a folder of its own: nothing leaves 127.0.0.1, no
//! Bonjour, nothing of the user's.

use std::time::{Duration, Instant};

use fades_control::device::Device;
use fades_control::{Action, Input, Interaction, Mapping, MappingSet, MidiKind};
use fades_library::NodeKind;

use super::{Harness, WAIT, wav_from};
use crate::browser::Browser;
use crate::controls::Controls;
use crate::sync_host::settings::SyncDevice;
use crate::wifi_sync::things::Phase;
use crate::wifi_sync::{Config, LibrarySource, WifiSync};

/// An app whose browser and sync workers share one library file, with
/// plenty of room for audio.
pub(super) fn app_on_file(name: &str) -> Harness {
    app_on_file_with(name, |_| {})
}

/// [`app_on_file`] with its sync workers' wiring changed by `adjust`.
pub(super) fn app_on_file_with(name: &str, adjust: impl FnOnce(&mut Config)) -> Harness {
    // A folder of its own: the tests run side by side.
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut h = Harness::new(&format!("{name}-{n}"));
    // The devices of these tests may hold the same audio with no tag
    // carrying an identity between them: they match by the hash of the
    // bytes, so nothing is written into files.
    h.app.settings.wifi_sync.burn_identity.0 = false;
    let db = h.dir.join("library.db");
    h.app.browser = Browser::in_file(&db);
    let mut config = Config {
        library: LibrarySource::File(db),
        audio_dir: Some(h.dir.join("Imported")),
        free_space: |_| Some(10_000_000_000),
        ..Config::offline()
    };
    adjust(&mut config);
    *h.app.wifi.borrow_mut() = WifiSync::new(config);
    h
}

/// Every track gets its identity: a Fades Sync device is listed, which is
/// what has the identity worker run. (The test app's Fades Sync has no
/// folder to sync, so nothing of it runs on the network.)
pub(super) fn identify_tracks(h: &mut Harness) {
    // Nothing flows with a device before the Music choice is made.
    h.app
        .settings
        .fades_sync
        .music
        .get_or_insert(crate::sync_host::settings::Music::NoAudio);
    h.app.settings.fades_sync.devices.push(SyncDevice {
        id: fades_bep::DeviceId::from_bytes([7; 32]).to_string(),
        name: "Other device".to_owned(),
        paused: false,
        address: String::new(),
        ..SyncDevice::default()
    });
}

/// The id of the track of this app's library whose file is named `name`.
pub(super) fn track_named(h: &mut Harness, name: &str) -> i64 {
    h.app
        .browser
        .library()
        .unwrap()
        .tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.path.contains(name))
        .unwrap()
        .id
}

/// Frames of both apps until the condition holds.
pub(super) fn pump(
    a: &mut Harness,
    b: &mut Harness,
    what: &str,
    done: impl Fn(&Harness, &Harness) -> bool,
) {
    let start = Instant::now();
    while !done(a, b) {
        assert!(start.elapsed() < WAIT, "timed out: {what}");
        a.frame();
        b.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every track of this app's library has its identity.
pub(super) fn all_identified(app: &crate::App) -> bool {
    app.wifi
        .borrow()
        .hashing()
        .is_some_and(|p| p.total > 0 && p.identified == p.total)
}

/// A playlist of the app holding the tracks named.
pub(super) fn playlist_of(mac: &mut Harness, name: &str, tracks: &[&str]) {
    let ids: Vec<i64> = tracks.iter().map(|t| track_named(mac, t)).collect();
    let lib = mac.app.browser.library().unwrap();
    let node = lib
        .create_node(None, NodeKind::Playlist, name, None)
        .unwrap();
    lib.add_to_playlist(node, &ids).unwrap();
}

/// The owner's Mac: four tracks, the playlists "Shared" (Alpha, Beta) and
/// "Private" (Gamma), every track identified.
pub(super) fn owner_with_playlists() -> Harness {
    let mut mac = app_on_file("wifi-owner");
    let files: Vec<_> = ["Alpha", "Beta", "Gamma", "Delta"]
        .iter()
        .enumerate()
        .map(|(n, name)| wav_from(&mac.dir, name, Some(100 * (n as u32 + 1))))
        .collect();
    mac.app.browser.add_files(&files);
    identify_tracks(&mut mac);
    mac.until("every track is identified", all_identified);
    playlist_of(&mut mac, "Shared", &["Alpha", "Beta"]);
    playlist_of(&mut mac, "Private", &["Gamma"]);
    mac
}

fn note(n: u8) -> Input {
    Input::Midi {
        channel: 0,
        kind: MidiKind::Note,
        number: n,
    }
}

/// Controls with a generic MIDI controller whose table has these rows.
pub(super) fn controls_with(notes: &[u8], table_name: Option<&str>) -> Controls {
    let mut set = MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    };
    set.devices.push(Device::keyboard());
    set.devices.push(Device::midi(
        "Generic MIDI",
        Some("G".into()),
        Some("G".into()),
    ));
    for &n in notes {
        set.mappings.push(Mapping {
            port: Some("G".into()),
            ..Mapping::new(note(n), Action::Cue { deck: 1 }, Interaction::Trigger)
        });
    }
    let mut c = Controls::detached_with_tables(set);
    if let Some(name) = table_name {
        let index = c
            .set
            .tables
            .iter()
            .position(|t| !t.untouched && t.name != "Keyboard")
            .expect("the generic controller's table");
        c.set.tables[index].name = name.to_owned();
    }
    c
}

/// What became of the last mapping taken.
pub(super) fn things_phase(h: &Harness) -> Phase {
    h.app.wifi.borrow().things_phase()
}
