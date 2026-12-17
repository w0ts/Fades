//! The host over loopback: two hosts, each with its own folder and library,
//! nothing on the network but 127.0.0.1 (every internet feature is off in
//! these configs).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fades_library::Library;

use super::settings::Music;
use super::*;

mod moves;
mod pace;
mod pairs;
mod plan_cost;
mod progress;
mod roles;
mod share;

struct Side {
    host: SyncHost,
    lib: Arc<Mutex<Library>>,
    settings: SyncSettings,
    collections: crate::collections::Collections,
    dir: tempfile::TempDir,
    /// The questions about received music answered so far (each answered
    /// as the person would: into the first collection here).
    answered: Vec<crate::received::sweep::Need>,
}

/// `collections` with the first called "Own" and identities given: each
/// side names its own one differently where it shares it (`Side::called`).
fn named(collections: &crate::collections::Collections) -> crate::collections::Collections {
    let named = collections.renamed(0, "Own").expect("a free name");
    named.with_identities().unwrap_or(named)
}

fn side(name: &str) -> Side {
    let dir = tempfile::tempdir().expect("tempdir");
    let lib = Arc::new(Mutex::new(Library::open_in_memory().expect("library")));
    let config = Config {
        dir: Some(dir.path().to_owned()),
        library: LibrarySource::Shared(Arc::clone(&lib)),
        ios: false,
        network: false,
        port: 0,
        audio_dir: Some(dir.path().join("audio")),
        legacy_audio_dir: None,
        wait: Duration::from_secs(4),
        identify: false,
        things_backup: None,
        device_name: name.to_owned(),
        received_root: dir.path().join("Shared"),
        // As on iPad, in this side's own folder; never the person's.
        bin: leaving::Bin {
            trash: crate::trash::Trash::Own(crate::trash::Own::new(dir.path().join("trash"))),
            memory: None,
        },
    };
    Side {
        host: SyncHost::new(config),
        lib,
        settings: SyncSettings {
            settings: fades_syncdata::Switches {
                mappings: false,
                kits: false,
                prefs: false,
            },
            ..SyncSettings::default()
        },
        // One folder: what is received goes there, under its sender.
        collections: named(&crate::collections::Collections::from_folders(vec![
            dir.path().join("Received"),
        ])),
        dir,
        answered: Vec::new(),
    }
}

impl Side {
    /// This side's first collection under its own name, so two sides have no
    /// two collections of the same name.
    fn called(mut self, name: &str) -> Self {
        self.collections = self.collections.renamed(0, name).expect("a free name");
        self
    }

    /// Syncing on, and this side's collections ticked with every device.
    fn share_all(&mut self) {
        let own = self.id().to_string();
        self.settings = self.settings.sharing_all(&self.collections, &own);
    }

    /// `item` ticked or unticked for the pair with `peer`, on this side.
    fn tick_item(&mut self, peer: DeviceId, item: &str, on: bool) {
        let own = self.id().to_string();
        self.settings = self.settings.with_ticked(&peer.to_string(), item, on, &own);
    }

    fn id(&self) -> DeviceId {
        self.host.device_id().expect("identity")
    }

    fn tick(&mut self) -> Outcome {
        self.tick_with(items::Snapshot::default)
    }

    /// One frame, as the app's: `things` is what a round takes along of
    /// its settings.
    fn tick_with(&mut self, things: impl FnOnce() -> items::Snapshot) -> Outcome {
        // As the app does: every collection has its identity.
        if let Some(next) = self.collections.with_identities() {
            self.collections = next;
        }
        let followed = self.host.follow_pairs(&self.settings, &self.collections);
        if let Some(next) = followed.settings {
            self.settings = next;
        }
        if let Some(next) = followed.collections {
            self.collections = next;
        }
        self.host.use_collections(&self.collections);
        let out = self.host.tick(&self.settings, "", Instant::now());
        if let Some(next) = self.collections.with_left_folders(out.left_folders.iter()) {
            self.collections = next;
        }
        self.answer_needs();
        if let Some(next) = self.host.learned_roles(&self.settings) {
            self.settings = next;
        }
        if let Some(next) = self.host.follow_offers(&self.settings, Instant::now()) {
            self.settings = next;
        }
        if out.due {
            self.host
                .start_round(things(), &self.settings, &self.collections, "");
        }
        out
    }

    /// Answers what the sweep asks (someone else's music goes into the
    /// first collection here), and follows what the own devices' music
    /// brings by itself, as the app does.
    fn answer_needs(&mut self) {
        use crate::received::sweep::Need;
        let first = self.collections.list()[0].name.clone();
        let needs: Vec<_> = self.host.received_needs().cloned().collect();
        for need in needs {
            if self.answered.contains(&need) {
                continue;
            }
            self.settings = match &need {
                Need::Person { id, .. } => self.settings.with_guest_collection(id, &first),
            };
            self.answered.push(need);
        }
        if let Some(next) = self
            .host
            .follow_collections(&self.settings, &self.collections)
        {
            self.collections = next;
        }
    }

    fn titles(&self) -> Vec<String> {
        let mut lib = self.lib.lock().expect("lock");
        let mut stmt = lib
            .sync_connection()
            .prepare("SELECT title FROM tracks ORDER BY title")
            .expect("prepare");
        stmt.query_map([], |r| r.get::<_, Option<String>>(0))
            .expect("query")
            .map(|t| t.expect("row").unwrap_or_default())
            .collect()
    }

    /// A track with a real file of a few bytes in `folder` of this side's
    /// own directory.
    fn add_file_track(&self, folder: &str, uid: &str, title: &str) -> i64 {
        let dir = self.dir.path().join("music").join(folder);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(format!("{uid}.mp3"));
        std::fs::write(&path, format!("audio of {title}").repeat(100)).expect("file");
        let mut lib = self.lib.lock().expect("lock");
        lib.sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid, filesize_kib) VALUES (?1, ?2, ?3, 2)",
                rusqlite::params![path.to_string_lossy(), title, uid],
            )
            .expect("insert");
        lib.sync_connection().last_insert_rowid()
    }

    fn list_names(&self) -> Vec<String> {
        let mut lib = self.lib.lock().expect("lock");
        let mut stmt = lib
            .sync_connection()
            .prepare("SELECT name FROM nodes ORDER BY name")
            .expect("prepare");
        stmt.query_map([], |r| r.get::<_, String>(0))
            .expect("query")
            .map(|t| t.expect("row"))
            .collect()
    }

    fn add_track(&self, uid: &str, title: &str) {
        let mut lib = self.lib.lock().expect("lock");
        lib.sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES (?1, ?2, ?3)",
                rusqlite::params![format!("/music/{uid}.mp3"), title, uid],
            )
            .expect("insert");
    }
}

#[test]
fn until_sync_is_used_nothing_runs_and_the_id_is_shown() {
    let mut a = side("A");
    a.tick();
    let view = a.host.view(&a.settings);
    assert!(!view.running);
    assert!(view.listen_port.is_none(), "nothing listens");
    assert_eq!(view.id.as_deref().ok(), Some(a.id().to_string().as_str()));
    // Findable: it listens with no device, and starts no round.
    a.settings = a.settings.with_findable(true);
    assert!(!a.tick().due);
    assert!(a.host.listen_port().is_some(), "listens to be asked");
    assert!(!a.host.busy());
    a.settings = a.settings.with_findable(false);
    a.tick();
    assert!(a.host.listen_port().is_none(), "off again: nothing listens");
}

/// Ticks both sides until `done` holds (90 s at most).
fn run_until(a: &mut Side, b: &mut Side, mut done: impl FnMut(&mut Side, &mut Side) -> bool) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) && !done(a, b) {
        a.tick();
        b.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The stand-ins take the files; their staging folders go once each file
/// was moved, by the sweep's own thread (a second at least, a minute at
/// most).
fn settle_staging(b: &mut Side, from: DeviceId) {
    let staged = b.dir.path().join("audio").join(from.short_text());
    let start = Instant::now();
    for tick in 0.. {
        if (tick >= 20 && audio::present(&staged).is_empty())
            || start.elapsed() > Duration::from_secs(60)
        {
            break;
        }
        b.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What each side did and how it sees the other, for a test that failed.
fn logs(a: &Side, b: &Side) -> String {
    let of = |s: &Side| {
        let view = s.host.view(&s.settings);
        format!("{:#?}\n{:#?}\n{:#?}", s.host.log, view.devices, view.error)
    };
    format!("\n-- a:\n{}\n-- b:\n{}", of(a), of(b))
}

#[test]
fn a_device_that_asks_is_accepted_on_the_other_side_and_syncs() {
    let (mut a, mut b) = (side("Studio Mac").called("Mac music"), side("iPad"));
    a.add_track("aa01", "Opening");
    let (a_id, b_id) = (a.id(), b.id());
    // B lists nobody but gave its ID; A adds B by it and an address.
    b.settings = b.settings.with_id_given();
    b.tick();
    let port = b.host.listen_port().expect("b listens with no device");
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .and_then(|s| s.with_address(&b_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("b on a");
    a.share_all();
    run_until(&mut a, &mut b, |_, b| b.host.request().is_some());
    let request = b.host.request().expect("b is asked");
    assert_eq!((request.id, request.name.as_str()), (a_id, "Studio Mac"));
    assert!(b.titles().is_empty(), "nothing arrived before the answer");
    assert!(b.settings.devices.is_empty(), "never accepted by itself");
    let problem = a.host.view(&a.settings).devices[0].state.problem.clone();
    assert!(problem.is_some_and(|p| p.contains(fades_bep::NOT_ACCEPTED)));
    b.settings = b
        .host
        .answer_request(a_id, pending::Answer::Accept(guests::Role::Me), &b.settings)
        .expect("accepted");
    assert_eq!(b.settings.devices[0].name, "Studio Mac");
    // Accepted, but what to sync with it not chosen yet: nothing flows.
    let start = Instant::now();
    run_until(&mut a, &mut b, |_, _| {
        start.elapsed() > Duration::from_secs(2)
    });
    assert!(b.titles().is_empty(), "nothing before the choice");
    b.settings = b.settings.with_music(Music::NoAudio);
    run_until(&mut a, &mut b, |_, b| {
        b.titles() == ["Opening"] && !b.host.busy()
    });
    assert_eq!(b.titles(), ["Opening"], "synced once accepted");
    assert!(b.host.request().is_none());
}

#[test]
fn a_rejected_device_is_not_asked_about_again() {
    let (mut a, mut b) = (side("Stranger"), side("iPad"));
    let (a_id, b_id) = (a.id(), b.id());
    b.settings = b.settings.with_id_given();
    b.tick();
    let port = b.host.listen_port().expect("listens");
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .and_then(|s| s.with_address(&b_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("b on a");
    run_until(&mut a, &mut b, |_, b| b.host.request().is_some());
    b.settings = b
        .host
        .answer_request(a_id, pending::Answer::Reject, &b.settings)
        .expect("rejected");
    assert_eq!(b.settings.refused.len(), 1);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        a.tick();
        b.tick();
        assert!(b.host.request().is_none(), "no second question");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(b.settings.devices, []);
}

#[test]
fn without_a_folder_a_device_gives_a_plain_error() {
    let mut host = SyncHost::new(Config::offline());
    let other = DeviceId::from_bytes([7; 32]);
    let own = host.device_id().expect("id");
    let settings = SyncSettings::default()
        .with_device(&other.to_string(), own)
        .expect("added");
    host.tick(&settings, "", Instant::now());
    let view = host.view(&settings);
    assert!(!view.running);
    assert!(view.error.is_some_and(|e| e.contains("nowhere")));
}

#[test]
fn a_connected_device_names_itself_unless_the_person_named_it() {
    let mut host = SyncHost::new(Config::offline());
    let own = host.device_id().expect("id");
    let (b, c) = (DeviceId::from_bytes([7; 32]), DeviceId::from_bytes([8; 32]));
    let settings = SyncSettings::default()
        .with_device(&b.to_string(), own)
        .and_then(|s| s.with_device(&c.to_string(), own))
        .expect("added")
        .with_name(&c.to_string(), "My NAS");
    assert!(host.learned_names(&settings).is_none(), "nothing heard yet");
    for (peer, name) in [(b, "Laptop"), (c, "nas-01")] {
        host.hear(&fades_bep::NodeEvent::Connected {
            peer,
            name: name.into(),
            route: fades_bep::Route::Direct {
                addr: "192.168.1.9:22000".into(),
                incoming: true,
            },
        });
    }
    let named = host.learned_names(&settings).expect("learned");
    let names: Vec<&str> = named.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Laptop", "My NAS"]);
    assert!(host.learned_names(&named).is_none(), "once");
    let view = host.view(&named);
    assert_eq!(view.devices[0].name, "Laptop");
}

#[test]
fn two_hosts_sync_a_library_over_loopback() {
    let (mut a, mut b) = (side("Studio Mac").called("Mac music"), side("Laptop"));
    a.add_track("aa01", "Opening");
    let (a_id, b_id) = (a.id(), b.id());
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .expect("b on a");
    a.share_all();
    a.tick();
    let port = a.host.listen_port().expect("a listens");
    b.settings = b
        .settings
        .with_device(&a_id.to_string(), b_id)
        .and_then(|s| s.with_address(&a_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("a on b")
        .with_music(Music::NoAudio);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) {
        a.tick();
        b.tick();
        if b.titles() == ["Opening"] && !b.host.busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        b.titles(),
        ["Opening"],
        "the track reached the other device{}",
        logs(&a, &b)
    );
    let view = b.host.view(&b.settings);
    assert_eq!(view.devices.len(), 1);
    assert_eq!(
        view.devices[0].name, "Studio Mac",
        "the name the device gives itself"
    );
    let named = b.host.learned_names(&b.settings).expect("learned");
    assert_eq!(
        (named.devices[0].name.as_str(), named.devices[0].learned),
        ("Studio Mac", true),
        "kept in the settings"
    );
    assert_eq!(view.devices[0].state.link, peers::Link::Local);
    // A later edit on A is found by the library probe and makes a round.
    a.lib
        .lock()
        .expect("lock")
        .sync_connection()
        .execute("UPDATE tracks SET title = 'Opening (edit)'", [])
        .expect("edit");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) && b.titles() != ["Opening (edit)"] {
        a.tick();
        b.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        b.titles(),
        ["Opening (edit)"],
        "the edit followed{}",
        logs(&a, &b)
    );
    // Paused: the node stops, the device stays listed.
    b.settings = b.settings.with_paused(&a_id.to_string(), true);
    b.settings.discoverable = false;
    b.tick();
    let view = b.host.view(&b.settings);
    assert!(!view.running);
    assert!(view.devices[0].paused);
}

/// Audio that came while the app was not drawn and was not in the library
/// yet when it closed: the next start gives it to its track. What is still
/// coming, or belongs to no track here, is left alone.
#[test]
fn audio_left_out_of_the_library_joins_its_track_at_the_next_start() {
    let (other, mut b) = (side("Mac").id(), side("iPad"));
    let b_id = b.id();
    b.settings = b
        .settings
        .with_device(&other.to_string(), b_id)
        .expect("the other on b");
    let staged = b.dir.path().join("audio").join(other.short_text());
    let put = |uid: &str, name: &str| {
        let file = staged.join(uid).join(name);
        std::fs::create_dir_all(staged.join(uid)).expect("folder");
        std::fs::write(&file, "audio").expect("file");
        file
    };
    let whole = put("u1", "One.mp3");
    put("u2", ".syncthing.Two.mp3.tmp");
    put("u2", ".Two.mp3");
    let unknown = put("u3", "Three.mp3");
    for uid in ["u1", "u2"] {
        b.lib
            .lock()
            .expect("lock")
            .sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES ('fades-sync:' || ?1, ?1, ?1)",
                [uid],
            )
            .expect("insert");
    }
    b.tick();
    let mut lib = b.lib.lock().expect("lock");
    let rows = lib.rows_of_uid("u1").expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, whole.to_string_lossy());
    assert_eq!(
        fades_syncdata::stand_ins(&mut lib).expect("read"),
        ["u2"],
        "its file is not whole"
    );
    assert_eq!(lib.rows_of_uid("u3").expect("rows").len(), 0);
    assert!(unknown.is_file());
}

/// The tracks whose audio arrived and was placed in `side`'s received
/// folder (`<sender>/<file>`): their files' names without extension.
fn arrived_audio(side: &Side) -> Vec<String> {
    let mut out = Vec::new();
    let root = side.dir.path().join("Shared");
    for from in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        for path in walk(&from.path()) {
            if let Some(stem) = path.file_stem() {
                out.push(stem.to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

/// B's audio from A was placed in the default folder, in the folder of
/// the collection it has on A (added on B with A's identity, unasked),
/// under A's folder, where A has it in its music folders (A's places);
/// nothing waits in staging, and the rows point at the placed files.
fn assert_placed(b: &Side, a_id: DeviceId) {
    let mut placed_files: Vec<String> = Vec::new();
    let root = b.dir.path().join("Shared");
    for file in walk(&root) {
        let rel = file.strip_prefix(&root).expect("inside");
        placed_files.push(rel.to_string_lossy().replace('\\', "/"));
    }
    placed_files.sort();
    // A's own name for it names the folder; A's folder is named by its
    // short ID while it has given no name.
    let a = a_id.short_text();
    assert_eq!(
        placed_files,
        [
            format!("Gig/{a}/Live/u3.mp3"),
            format!("Home/{a}/u1.mp3"),
            format!("Home/{a}/u2.mp3")
        ]
    );
    let placed: i64 = b
        .lib
        .lock()
        .expect("lock")
        .sync_connection()
        .query_row(
            "SELECT COUNT(*) FROM tracks t JOIN received_files f ON f.track_id = t.id \
             WHERE t.path LIKE ?1 AND f.origin = 'sync'",
            [format!("{}%", b.dir.path().join("Shared").display())],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(placed, 3);
    let staged = b.dir.path().join("audio").join(a_id.short_text());
    assert!(audio::present(&staged).is_empty(), "staging is empty");
}

/// Every file under `dir`.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// A full side: four tracks with files in two collections (home: u1, u2;
/// Gig: u3 in its folder Live, u4) and three playlists (P1: u1 u2, P2: u3,
/// P3: u4).
fn full_side(name: &str) -> Side {
    let mut a = side(name);
    let home = a.dir.path().join("music").join("home");
    let gig = a.dir.path().join("music").join("gig");
    a.collections = named(
        &crate::collections::Collections::from_folders(vec![home])
            .created("Gig")
            .expect("created")
            .with_folder(1, gig)
            .expect("folder"),
    )
    .renamed(0, "Home")
    .expect("a free name");
    let ids: Vec<i64> = [
        ("home", "u1", "One"),
        ("home", "u2", "Two"),
        ("gig/Live", "u3", "Three"),
        ("gig", "u4", "Four"),
    ]
    .iter()
    .map(|(f, u, t)| a.add_file_track(f, u, t))
    .collect();
    {
        let mut lib = a.lib.lock().expect("lock");
        for (name, rows) in [("P1", &ids[0..2]), ("P2", &ids[2..3]), ("P3", &ids[3..4])] {
            let list = lib
                .create_node(None, fades_library::NodeKind::Playlist, name, None)
                .expect("list");
            lib.add_to_playlist(list, rows).expect("add");
        }
    }
    a
}

/// B, an empty library, accepts A (three playlists, two collections, audio
/// files). Before B chooses, it has nothing of A but A's list of
/// playlists; B picks two playlists and gets exactly those, their tracks and
/// their audio files, which its stand-in rows take.
#[test]
fn an_empty_device_gets_only_the_picked_lists_their_tracks_and_audio() {
    let (mut a, mut b) = (full_side("Studio Mac"), side("iPad"));
    let (a_id, b_id) = (a.id(), b.id());
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .expect("b on a")
        .with_music(Music::All);
    a.tick();
    let port = a.host.listen_port().expect("a listens");
    b.settings = b
        .settings
        .with_device(&a_id.to_string(), b_id)
        .and_then(|s| s.with_address(&a_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("a on b");
    let a_text = a_id.to_string();
    run_until(&mut a, &mut b, |_, b| {
        b.host.peer_summary(&a_text).ok().flatten().is_some()
    });
    let summary = b
        .host
        .peer_summary(&a_text)
        .expect("readable")
        .expect("A's list arrived");
    let names: Vec<&str> = summary.lists.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert_eq!(summary.collections.len(), 2);
    assert!(b.titles().is_empty(), "no track record before the choice");
    assert_eq!(b.list_names(), Vec::<String>::new());
    assert_eq!(arrived_audio(&b), Vec::<String>::new());
    // A shares P1 and P2 with B (Some), and B starts syncing.
    let picks: Vec<String> = summary
        .lists
        .iter()
        .filter(|l| l.name == "P1" || l.name == "P2")
        .map(|l| l.key.clone())
        .collect();
    for key in &picks {
        a.tick_item(b_id, &fades_syncdata::pair::list_item(key), true);
    }
    a.host.sync_now();
    b.settings = b.settings.with_music(Music::NoAudio);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(150) {
        a.tick();
        b.tick();
        if arrived_audio(&b) == ["u1", "u2", "u3"] && b.titles().len() == 3 && !b.host.busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(b.list_names(), ["P1", "P2"]);
    assert_eq!(
        b.titles(),
        ["One", "Three", "Two"],
        "the picked tracks only"
    );
    assert_eq!(arrived_audio(&b), ["u1", "u2", "u3"], "their audio only");
    settle_staging(&mut b, a_id);
    let linked: i64 = b
        .lib
        .lock()
        .expect("lock")
        .sync_connection()
        .query_row(
            "SELECT COUNT(*) FROM tracks WHERE path NOT LIKE 'fades-sync:%'",
            [],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(linked, 3);
    assert_placed(&b, a_id);
    // Nothing was asked: A's collections with audio here were added with
    // A's identities.
    assert!(b.answered.is_empty(), "{:?}", b.answered);
    for c in a.collections.list() {
        assert!(b.collections.index_of_id(&c.id).is_some(), "{}", c.name);
    }
    // A renames Gig: B follows, unasked (the newest name wins).
    let gig = a.collections.list()[1].id.clone();
    a.collections = a.collections.renamed(1, "Gig 2025").expect("renamed");
    let start = Instant::now();
    let named = |b: &Side| {
        b.collections
            .index_of_id(&gig)
            .is_some_and(|i| b.collections.list()[i].name == "Gig 2025")
    };
    while start.elapsed() < Duration::from_secs(60) && !named(&b) {
        a.host.sync_now();
        a.tick();
        b.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(named(&b), "{:?}", b.collections.list());
    assert_eq!(b.answered, Vec::new());
    // A's originals are untouched.
    assert!(a.dir.path().join("music/gig/u4.mp3").is_file());
    assert!(a.dir.path().join("music/home/u1.mp3").is_file());
}

#[test]
fn a_round_only_waiting_for_devices_is_not_working_until_one_is_connected() {
    let host = SyncHost::new(Config::offline());
    let mut view = host.view(&SyncSettings::default());
    view.round = true;
    view.progress = Some(Progress::Waiting {
        folder: "library".to_owned(),
    });
    view.connected = 0;
    assert!(!view.working(), "waiting alone is nothing happening");
    view.connected = 1;
    assert!(view.working(), "a connected device: the exchange is on");
    view.connected = 0;
    view.progress = Some(Progress::Exporting);
    assert!(view.working(), "writing changes is work");
    view.round = false;
    assert!(!view.working());
}
