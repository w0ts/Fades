//! The sync engine between two nodes on loopback: two-way sync, deletes,
//! conflicts, folder types, resuming, corrupt data, ignore patterns, and
//! the index surviving a restart (delta exchange). No outside program.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::net_tests::{config, local};
use crate::engine::{
    Conflict, ConflictCopyResolver, ConflictResolver, EngineConfig, Resolution, SyncEngine,
    SyncEvent,
};
use crate::folder::FolderConfig;
use crate::proto::FolderType;
use crate::state::{FileState, MemoryState, StateStore};
use crate::{ConnectionHandler, DeviceId, Identity, Node, Peer};

const WAIT: Duration = Duration::from_secs(15);

#[derive(Debug)]
struct Fixed(Resolution, Mutex<Vec<String>>);

impl ConflictResolver for Fixed {
    fn resolve(&self, c: &Conflict) -> Resolution {
        self.1.lock().unwrap().push(c.name.clone());
        self.0.clone()
    }
}

struct Side {
    dir: TempDir,
    identity: Identity,
    id: DeviceId,
    /// The port the node listens on, once it runs (the system picks it:
    /// a port picked beforehand could be taken by a test running beside).
    port: Option<u16>,
    store: Arc<dyn StateStore>,
    events: Arc<Mutex<Vec<SyncEvent>>>,
    engine: Option<Arc<SyncEngine>>,
    node: Option<Node>,
}

fn quick() -> impl Fn(EngineConfig) -> EngineConfig {
    |mut c| {
        c.rescan_interval = Duration::from_millis(200);
        c.save_gap = Duration::from_millis(50);
        c.retry_after = Duration::from_millis(300);
        c
    }
}

impl Side {
    fn new() -> Self {
        let identity = Identity::generate().unwrap();
        Self {
            dir: TempDir::new().unwrap(),
            id: identity.device_id(),
            identity,
            port: None,
            store: Arc::new(MemoryState::default()),
            events: Arc::new(Mutex::new(Vec::new())),
            engine: None,
            node: None,
        }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root().join(name)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let p = self.path(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        fs::read(self.path(name)).ok()
    }

    fn start_engine(
        &mut self,
        folder: FolderConfig,
        resolver: Arc<dyn ConflictResolver>,
        tweak: impl Fn(EngineConfig) -> EngineConfig,
    ) {
        fs::create_dir_all(self.root()).unwrap();
        let log = Arc::clone(&self.events);
        let cfg = tweak(quick()(EngineConfig::new("test"))).on_event(move |e| {
            log.lock().unwrap().push(e);
        });
        let engine = SyncEngine::new(self.id, Arc::clone(&self.store), resolver, cfg);
        engine.add_folder(folder).unwrap();
        self.engine = Some(engine);
    }

    fn folder(&self) -> FolderConfig {
        FolderConfig::new("docs", self.root())
    }

    /// `other` as this side's peer, at its port when its node runs already.
    fn other(other: &Side) -> Peer {
        Peer::new(other.id, "other").with_addresses(other.port.map(local).into_iter().collect())
    }

    fn start_node(&mut self, other: &Side) {
        let engine = Arc::clone(self.engine.as_ref().unwrap());
        let mut c = config(self.identity.clone(), vec![Self::other(other)]);
        c.listen_port = Some(0);
        c.folders = Vec::new();
        let node = Node::start(c, engine as Arc<dyn ConnectionHandler>).unwrap();
        self.port = node.listen_port();
        self.node = Some(node);
    }

    fn stop(&mut self) {
        if let Some(n) = self.node.take() {
            n.stop();
        }
        if let Some(e) = self.engine.take() {
            e.stop();
        }
    }

    fn saw(&self, pred: impl Fn(&SyncEvent) -> bool) -> bool {
        self.events.lock().unwrap().iter().any(pred)
    }

    fn engine(&self) -> &Arc<SyncEngine> {
        self.engine.as_ref().unwrap()
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        self.stop();
    }
}

fn eventually(what: &str, mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + WAIT;
    while !cond() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn pair(a: FolderType, b: FolderType) -> (Side, Side) {
    let (mut sa, mut sb) = (Side::new(), Side::new());
    let (fa, fb) = (sa.folder().with_kind(a), sb.folder().with_kind(b));
    sa.start_engine(fa, Arc::new(ConflictCopyResolver), |c| c);
    sb.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    (sa, sb)
}

/// Starts both nodes; the first learns the second's port once it runs.
fn connect(a: &mut Side, b: &mut Side) {
    a.start_node(b);
    b.start_node(a);
    a.node.as_ref().unwrap().add_peer(Side::other(b)).unwrap();
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

#[test]
fn two_way_sync_moves_files_and_folders_both_ways() {
    let (mut a, mut b) = pair(FolderType::SendReceive, FolderType::SendReceive);
    let big = bytes(700_000, 3);
    a.write("music/set/one.bin", &big);
    a.write("top.txt", b"top");
    fs::create_dir_all(a.path("empty-dir")).unwrap();
    b.write("from-b.txt", b"hello from b");
    connect(&mut a, &mut b);
    eventually("b has a's files", || {
        b.read("music/set/one.bin").as_deref() == Some(&big[..])
            && b.read("top.txt").as_deref() == Some(&b"top"[..])
            && b.path("empty-dir").is_dir()
    });
    eventually("a has b's file", || {
        a.read("from-b.txt").as_deref() == Some(&b"hello from b"[..])
    });
    eventually("both report up to date", || {
        a.saw(|e| matches!(e, SyncEvent::UpToDate { .. }))
            && b.saw(|e| matches!(e, SyncEvent::UpToDate { .. }))
    });
    // A change made later, while connected, travels too.
    a.write("top.txt", b"changed on a");
    a.engine().rescan("docs").unwrap();
    eventually("the change reaches b", || {
        b.read("top.txt").as_deref() == Some(&b"changed on a"[..])
    });
    assert!(!b.path("music/set/one.bin.part").exists());
}

#[test]
fn a_delete_travels_as_a_tombstone() {
    let (mut a, mut b) = pair(FolderType::SendReceive, FolderType::SendReceive);
    a.write("gone/inner.txt", b"x");
    a.write("stay.txt", b"y");
    connect(&mut a, &mut b);
    eventually("b has the files", || b.read("gone/inner.txt").is_some());
    fs::remove_file(a.path("gone/inner.txt")).unwrap();
    fs::remove_dir(a.path("gone")).unwrap();
    a.engine().rescan("docs").unwrap();
    eventually("b removed file and folder", || {
        !b.path("gone/inner.txt").exists() && !b.path("gone").exists()
    });
    assert!(b.read("stay.txt").is_some());
    // The tombstone is in b's index, so a restart of b does not bring it back.
    let status = b.engine().status("docs").unwrap();
    assert_eq!(status.files, 1);
}

#[test]
fn a_conflict_goes_to_the_resolver_and_take_remote_converges() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let seen = Arc::new(Fixed(Resolution::TakeRemote, Mutex::new(Vec::new())));
    let (fa, fb) = (a.folder(), b.folder());
    a.start_engine(fa, seen.clone(), |c| c);
    b.start_engine(
        fb,
        Arc::new(Fixed(Resolution::Defer, Mutex::new(Vec::new()))),
        |c| c,
    );
    a.write("same.txt", b"edited on a");
    b.write("same.txt", b"edited on b!!");
    a.engine().rescan("docs").unwrap();
    b.engine().rescan("docs").unwrap();
    connect(&mut a, &mut b);
    eventually("a took b's version", || {
        a.read("same.txt").as_deref() == Some(&b"edited on b!!"[..])
    });
    {
        let asked = seen.1.lock().unwrap();
        assert!(!asked.is_empty() && asked.iter().all(|n| n == "same.txt"));
    }
    assert_eq!(b.read("same.txt").as_deref(), Some(&b"edited on b!!"[..]));
    assert!(a.saw(|e| matches!(e, SyncEvent::Conflict { .. })));
}

#[test]
fn keep_both_leaves_a_conflict_copy_that_syncs_on() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let (fa, fb) = (a.folder(), b.folder());
    a.start_engine(
        fa,
        Arc::new(Fixed(Resolution::KeepBoth, Mutex::new(Vec::new()))),
        |c| c,
    );
    b.start_engine(
        fb,
        Arc::new(Fixed(Resolution::Defer, Mutex::new(Vec::new()))),
        |c| c,
    );
    a.write("song.txt", b"a's take");
    b.write("song.txt", b"b's take, longer");
    a.engine().rescan("docs").unwrap();
    b.engine().rescan("docs").unwrap();
    connect(&mut a, &mut b);
    let copy = |s: &Side| {
        fs::read_dir(s.root())
            .unwrap()
            .filter_map(Result::ok)
            .find(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("song.sync-conflict-")
                    && Path::new(&n)
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("txt"))
            })
    };
    eventually("a has the copy and b's version", || {
        copy(&a).is_some() && a.read("song.txt").as_deref() == Some(&b"b's take, longer"[..])
    });
    let copy_name = copy(&a).unwrap().file_name();
    assert_eq!(fs::read(a.root().join(&copy_name)).unwrap(), b"a's take");
    eventually("the copy reaches b", || b.root().join(&copy_name).exists());
}

#[test]
fn merged_resolution_writes_the_apps_bytes_on_both_sides() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let (fa, fb) = (a.folder(), b.folder());
    a.start_engine(
        fa,
        Arc::new(Fixed(
            Resolution::Merged(b"merged!".to_vec()),
            Mutex::new(Vec::new()),
        )),
        |c| c,
    );
    b.start_engine(
        fb,
        Arc::new(Fixed(Resolution::Defer, Mutex::new(Vec::new()))),
        |c| c,
    );
    a.write("m.txt", b"one");
    b.write("m.txt", b"two two");
    a.engine().rescan("docs").unwrap();
    b.engine().rescan("docs").unwrap();
    connect(&mut a, &mut b);
    eventually("both hold the merge", || {
        a.read("m.txt").as_deref() == Some(&b"merged!"[..])
            && b.read("m.txt").as_deref() == Some(&b"merged!"[..])
    });
}

#[test]
fn send_only_never_takes_and_receive_only_never_announces() {
    let (mut a, mut b) = pair(FolderType::SendOnly, FolderType::ReceiveOnly);
    a.write("from-a.txt", b"a");
    b.write("local-only.txt", b"b keeps this");
    connect(&mut a, &mut b);
    eventually("b received", || b.read("from-a.txt").is_some());
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        a.read("local-only.txt").is_none(),
        "a must not take b's file"
    );
    // A later change on a still arrives.
    a.write("from-a.txt", b"a, changed");
    a.engine().rescan("docs").unwrap();
    eventually("b got the change", || {
        b.read("from-a.txt").as_deref() == Some(&b"a, changed"[..])
    });
    assert!(b.read("local-only.txt").is_some());
}

#[test]
fn ignored_names_are_neither_sent_nor_served() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let mut fa = a.folder();
    fa.ignore = vec!["*.tmp".into(), "cache/".into()];
    let fb = b.folder();
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    a.write("keep.txt", b"k");
    a.write("scratch.tmp", b"t");
    a.write("cache/x.bin", b"c");
    connect(&mut a, &mut b);
    eventually("keep arrives", || b.read("keep.txt").is_some());
    std::thread::sleep(Duration::from_millis(600));
    assert!(b.read("scratch.tmp").is_none());
    assert!(b.read("cache/x.bin").is_none());
}

#[test]
fn a_part_file_is_resumed_and_the_result_is_verified() {
    let (mut a, mut b) = pair(FolderType::SendReceive, FolderType::SendReceive);
    let data = bytes(900_000, 9);
    a.write("big.bin", &data);
    // b already holds the first block and a wrong rest.
    let mut part = data.clone();
    for byte in &mut part[200_000..] {
        *byte ^= 0xFF;
    }
    b.write("big.bin.part", &part);
    connect(&mut a, &mut b);
    eventually("b has the right file", || {
        b.read("big.bin").as_deref() == Some(&data[..])
    });
    assert!(!b.path("big.bin.part").exists());
}

#[test]
fn data_that_no_longer_matches_the_index_is_refused_then_fixed() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let (fa, fb) = (a.folder(), b.folder());
    // The file is there before a's engine starts, so the scanner's own
    // first scan indexes it; a second scan in flight would see the change
    // below before b asks for anything.
    let first = bytes(300_000, 1);
    a.write("moving.bin", &first);
    // a only rescans when a request finds the file moved under the index.
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |mut c| {
        c.rescan_interval = Duration::from_secs(3600);
        c
    });
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    eventually("a indexed the file", || {
        a.saw(|e| matches!(e, SyncEvent::Scanned { .. }))
    });
    // Change it behind the engine's back (same size).
    let second = bytes(300_000, 2);
    a.write("moving.bin", &second);
    connect(&mut a, &mut b);
    eventually("b reported a refused block", || {
        b.saw(|e| matches!(e, SyncEvent::PullFailed { .. }))
    });
    // The wrong bytes never became the file; once a rescans, the new
    // content arrives.
    assert_ne!(b.read("moving.bin").as_deref(), Some(&first[..]));
    eventually("b ends with the real content", || {
        b.read("moving.bin").as_deref() == Some(&second[..])
    });
}

#[test]
fn a_missing_marker_refuses_the_scan_and_deletes_nothing() {
    let mut a = Side::new();
    let fa = a.folder();
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |c| c);
    a.write("x.txt", b"x");
    a.engine().rescan("docs").unwrap();
    assert_eq!(a.engine().status("docs").unwrap().files, 1);
    fs::remove_dir(a.path(".stfolder")).unwrap();
    fs::remove_file(a.path("x.txt")).unwrap();
    assert!(a.engine().rescan("docs").is_err());
    assert_eq!(a.engine().status("docs").unwrap().files, 1);
}

fn with_file_state(side: &mut Side, dir: &Path) {
    side.store = Arc::new(FileState::new(dir));
}

#[test]
fn the_index_survives_a_restart_and_only_news_travels() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let states = TempDir::new().unwrap();
    let (sa, sb) = (states.path().join("a"), states.path().join("b"));
    fs::create_dir_all(&sa).unwrap();
    fs::create_dir_all(&sb).unwrap();
    with_file_state(&mut a, &sa);
    with_file_state(&mut b, &sb);
    let (fa, fb) = (a.folder(), b.folder());
    a.start_engine(fa.clone(), Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb.clone(), Arc::new(ConflictCopyResolver), |c| c);
    a.write("old.bin", &bytes(200_000, 5));
    connect(&mut a, &mut b);
    eventually("first sync", || b.read("old.bin").is_some());
    eventually("a settled", || {
        a.saw(|e| matches!(e, SyncEvent::UpToDate { .. }))
    });
    let before = b.engine().status("docs").unwrap();
    a.stop();
    b.stop();
    // New engines, same state directories and folders.
    a.events.lock().unwrap().clear();
    b.events.lock().unwrap().clear();
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    let after = b.engine().status("docs").unwrap();
    assert_eq!(after.index_id, before.index_id, "same index identity");
    assert!(after.max_sequence >= before.max_sequence);
    let view = b
        .engine()
        .peer_progress("docs", a.id)
        .expect("b remembers a's index");
    assert!(view.1 > 0, "the highest sequence taken from a is kept");
    a.write("new.txt", b"fresh");
    connect(&mut a, &mut b);
    eventually("the new file arrives", || b.read("new.txt").is_some());
    std::thread::sleep(Duration::from_millis(500));
    let pulled: Vec<String> = b
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            SyncEvent::Pulled { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(pulled, ["new.txt"], "old.bin is not fetched again");
}

#[test]
fn compressed_data_round_trips_both_ways() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let (fa, fb) = (a.folder(), b.folder());
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |mut c| {
        c.compress_data = true;
        c
    });
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |mut c| {
        c.compress_data = true;
        c
    });
    let squashy = vec![b'a'; 1_500_000];
    a.write("from-a.txt", &squashy);
    b.write("from-b.txt", &vec![b'b'; 400_000]);
    connect(&mut a, &mut b);
    eventually("both sides hold both", || {
        b.read("from-a.txt").as_deref() == Some(&squashy[..])
            && a.read("from-b.txt").is_some_and(|d| d.len() == 400_000)
    });
}

#[test]
fn a_folder_the_peer_does_not_share_is_not_synced() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let (fa, mut fb) = (a.folder(), b.folder());
    fb.devices = vec![DeviceId::from_bytes([9; 32])];
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    a.write("secret.txt", b"s");
    connect(&mut a, &mut b);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(b.read("secret.txt").is_none());
}

/// A mapped send-only folder serves files from where they are (outside
/// its directory), copies nothing and never writes or deletes them; a
/// receiver that keeps deletions keeps what arrived when the name leaves
/// the map.
#[test]
fn a_mapped_folder_serves_files_in_place_and_a_keeping_receiver_keeps_them() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let library = TempDir::new().unwrap();
    let song = library.path().join("Artist - Song.mp3");
    let data = bytes(600_000, 7);
    fs::write(&song, &data).unwrap();
    let before = fs::metadata(&song).unwrap().modified().unwrap();
    let map: std::collections::BTreeMap<String, PathBuf> =
        [("u1/Artist - Song.mp3".to_owned(), song.clone())].into();
    let fa = FolderConfig::mapped("docs", a.root(), map);
    let mut fb = b.folder().with_kind(FolderType::ReceiveOnly);
    fb.keep_deleted = true;
    a.start_engine(fa.clone(), Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    connect(&mut a, &mut b);
    eventually("b received the file", || {
        b.read("u1/Artist - Song.mp3").as_deref() == Some(&data[..])
    });
    assert_eq!(b.engine().needed("docs", None).unwrap().files, 0);
    assert_eq!(b.engine().local_files("docs"), ["u1/Artist - Song.mp3"]);
    // Nothing was written next to the mapped folder's directory or the file.
    let copies: Vec<_> = fs::read_dir(a.root()).unwrap().flatten().collect();
    assert!(copies.is_empty(), "no copy made: {copies:?}");
    assert_eq!(fs::metadata(&song).unwrap().modified().unwrap(), before);
    // The name leaves the map: announced as deleted, kept on b.
    let empty = FolderConfig::mapped("docs", a.root(), std::collections::BTreeMap::new());
    a.engine().add_folder(empty).unwrap();
    a.engine().rescan("docs").unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(b.read("u1/Artist - Song.mp3").as_deref(), Some(&data[..]));
    assert!(song.is_file(), "the original is never touched");
    let wrong = FolderConfig::mapped("bad", a.root(), std::collections::BTreeMap::new())
        .with_kind(FolderType::SendReceive);
    assert!(a.engine().add_folder(wrong).is_err(), "mapped is send-only");
}

/// A file the app moved out of a keeping receive-only folder is not
/// fetched again (the folder is never scanned), unless the app forgets it:
/// then it comes back.
#[test]
fn a_forgotten_file_of_a_keeping_receiver_is_fetched_again() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let data = bytes(5000, 3);
    a.write("u1/a.mp3", &data);
    let mut fb = b.folder().with_kind(FolderType::ReceiveOnly);
    fb.keep_deleted = true;
    a.start_engine(a.folder(), Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb.clone(), Arc::new(ConflictCopyResolver), |c| c);
    connect(&mut a, &mut b);
    eventually("b received the file", || b.read("u1/a.mp3").is_some());
    b.engine().flush().unwrap();
    fs::remove_file(b.root().join("u1/a.mp3")).unwrap();
    b.engine().add_folder(fb.clone()).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    assert!(b.read("u1/a.mp3").is_none(), "still listed: not fetched");
    assert_eq!(b.engine().local_files("docs"), ["u1/a.mp3"]);
    b.engine()
        .forget("docs", &["u1/a.mp3".to_owned(), "nope".to_owned()]);
    assert_eq!(b.engine().local_files("docs"), Vec::<String>::new());
    b.engine().add_folder(fb).unwrap();
    eventually("the forgotten file comes back", || {
        b.read("u1/a.mp3").as_deref() == Some(&data[..])
    });
}

/// What a folder still needs is counted with its own patterns, or with
/// others (what a wider choice would bring).
#[test]
fn what_is_needed_follows_the_patterns() {
    let (mut a, mut b) = (Side::new(), Side::new());
    a.write("one/a.bin", &bytes(1000, 1));
    a.write("two/b.bin", &bytes(3000, 2));
    let mut fb = b.folder().with_kind(FolderType::ReceiveOnly);
    fb.ignore = vec!["*".into()];
    a.start_engine(a.folder(), Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    connect(&mut a, &mut b);
    eventually("b knows a's index", || {
        b.engine()
            .needed("docs", Some(&[]))
            .is_some_and(|n| n.files == 2)
    });
    assert_eq!(b.engine().needed("docs", None).unwrap().files, 0);
    let only_one = crate::ignore::allow_only(["one/a.bin"]);
    let need = b.engine().needed("docs", Some(&only_one)).unwrap();
    assert_eq!((need.files, need.bytes), (1, 1000));
    assert!(b.read("one/a.bin").is_none(), "everything ignored on b");
    // Shared again with other patterns: the running session takes them.
    let mut wider = b.folder().with_kind(FolderType::ReceiveOnly);
    wider.ignore = only_one;
    b.engine().add_folder(wider).unwrap();
    eventually("the allowed file arrives", || b.read("one/a.bin").is_some());
    assert!(b.read("two/b.bin").is_none());
}

/// Both devices begin to share a folder at about the same time, on a running
/// connection: whichever hears of it first, no index is sent before the
/// other side knows of the folder (it would be dropped, and waited for).
#[test]
fn folders_shared_on_both_sides_at_once_all_arrive() {
    let (mut a, mut b) = pair(FolderType::SendReceive, FolderType::SendReceive);
    let ids: Vec<String> = (0..24).map(|n| format!("more-{n}")).collect();
    let share = |side: &Side, id: &String| {
        let folder = FolderConfig::new(id, side.dir.path().join(id));
        side.engine().add_folder(folder).unwrap();
    };
    // The files are in the index from the first moment, as when the folder
    // was shared before: its first index is all there is to send.
    for id in &ids {
        a.write(&format!("../{id}/file.bin"), &bytes(100, 1));
        share(&a, id);
        a.engine().rescan(id).unwrap();
        a.engine().remove_folder(id);
    }
    connect(&mut a, &mut b);
    eventually("connected", || {
        let heard = a.engine().peer_progress("docs", b.id);
        heard.is_some_and(|(index, _)| index != 0)
    });
    let both = [&a, &b];
    for (n, id) in ids.iter().enumerate() {
        // Each side first in turn, the other a little later.
        for side in [both[n % 2], both[(n + 1) % 2]] {
            share(side, id);
            std::thread::sleep(Duration::from_millis(n as u64 * 7 % 60));
        }
    }
    let missing = || -> Vec<&String> {
        let here = |id: &&String| !b.dir.path().join(id).join("file.bin").is_file();
        ids.iter().filter(here).collect()
    };
    let end = Instant::now() + WAIT;
    while !missing().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(missing(), Vec::<&String>::new(), "never came");
}

/// The files still to come are listed by name and size, sorted, with the
/// folder's own patterns: the same files `needed` counts.
#[test]
fn the_files_still_needed_are_listed_by_name() {
    let (mut a, mut b) = (Side::new(), Side::new());
    a.write("two/b.bin", &bytes(3000, 2));
    a.write("one/a.bin", &bytes(1000, 1));
    a.write("three/c.bin", &bytes(500, 3));
    let mut fb = b.folder().with_kind(FolderType::ReceiveOnly);
    fb.ignore = crate::ignore::allow_only(["one/a.bin", "two/b.bin"]);
    a.start_engine(a.folder(), Arc::new(ConflictCopyResolver), |c| c);
    // Every pull round is refused: the files stay needed.
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |mut c| {
        c.max_pull_bytes = 1;
        c
    });
    assert_eq!(b.engine().needed_files("nope"), None);
    connect(&mut a, &mut b);
    eventually("b knows a's index", || {
        b.engine()
            .needed("docs", None)
            .is_some_and(|n| n.files == 2)
    });
    let listed = b.engine().needed_files("docs").unwrap();
    assert_eq!(
        listed,
        [
            ("one/a.bin".to_owned(), 1000),
            ("two/b.bin".to_owned(), 3000)
        ]
    );
    let need = b.engine().needed("docs", None).unwrap();
    assert_eq!(need.bytes, listed.iter().map(|(_, size)| size).sum::<u64>());
}

/// A send-only folder knows when the receive-only side has a file of it:
/// what a host waits for before it forgets a removed guest.
#[test]
fn a_sender_learns_when_the_receiver_has_a_file() {
    let (mut a, mut b) = (Side::new(), Side::new());
    a.write("share.json", b"one");
    let fa = a.folder().with_kind(FolderType::SendOnly);
    let fb = b.folder().with_kind(FolderType::ReceiveOnly);
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    let id = b.id;
    let has = move |a: &Side| a.engine().peer_has("docs", "share.json", id);
    assert!(!has(&a), "nothing known");
    connect(&mut a, &mut b);
    eventually("a hears b has it", || has(&a));
    // A change counts as not held until it arrived again.
    a.write("share.json", b"two, longer");
    a.engine().rescan("docs").unwrap();
    eventually("a hears b has the change", || has(&a));
    assert_eq!(b.read("share.json").as_deref(), Some(&b"two, longer"[..]));
}

/// A folder with a size limit fetches nothing larger: the offer of a share
/// is bounded before anything is accepted.
#[test]
fn a_file_over_the_folder_limit_is_not_fetched() {
    let (mut a, mut b) = (Side::new(), Side::new());
    a.write("big", &[7; 4096]);
    a.write("small", b"ok");
    let fa = a.folder().with_kind(FolderType::SendOnly);
    let mut fb = b.folder().with_kind(FolderType::ReceiveOnly);
    fb.max_file = Some(1000);
    a.start_engine(fa, Arc::new(ConflictCopyResolver), |c| c);
    b.start_engine(fb, Arc::new(ConflictCopyResolver), |c| c);
    connect(&mut a, &mut b);
    eventually("the small one arrives", || b.read("small").is_some());
    assert!(b.read("big").is_none());
}

/// T-B1: a peer that announces a folder this device does not offer to it
/// and asks for its blocks anyway gets an error, never data; the folder
/// that is offered still works. (The share folders of a guest rely on it.)
#[test]
fn a_peer_cannot_request_blocks_of_a_folder_not_offered_to_it() {
    use super::new_peer;
    use super::peer::Opts;
    let peer = new_peer({
        let mut opts = Opts::receiver("open");
        opts.also_announce = vec!["secret".to_owned()];
        opts.extra_requests = ["secret", "open"]
            .iter()
            .enumerate()
            .map(|(i, folder)| crate::proto::Request {
                id: i32::try_from(i).unwrap() + 1,
                folder: (*folder).into(),
                name: "a.txt".into(),
                size: 6,
                ..Default::default()
            })
            .collect();
        opts
    });
    let mut a = Side::new();
    a.write("a.txt", b"public");
    let secret = a.dir.path().join("secret-data");
    fs::create_dir_all(&secret).unwrap();
    fs::write(secret.join("a.txt"), b"SECRET").unwrap();
    a.start_engine(
        FolderConfig::new("open", a.root()),
        Arc::new(ConflictCopyResolver),
        |c| c,
    );
    let mut hidden = FolderConfig::new("secret", &secret);
    hidden.devices = vec![DeviceId::from_bytes([9; 32])];
    a.engine().add_folder(hidden).unwrap();
    a.engine().rescan("open").unwrap();
    a.engine().rescan("secret").unwrap();
    let engine = Arc::clone(a.engine());
    let mut c = config(
        a.identity.clone(),
        vec![Peer::new(peer.id, "p").with_addresses(vec![peer.addr.clone()])],
    );
    c.listen_port = Some(0);
    c.folders = Vec::new();
    a.node = Some(Node::start(c, engine as Arc<dyn ConnectionHandler>).unwrap());
    eventually("both requests answered", || {
        peer.stats.codes.lock().unwrap().len() >= 2
    });
    let codes = peer.stats.codes.lock().unwrap().clone();
    let code_of = |id: i32| codes.iter().find(|(i, _)| *i == id).map(|(_, c)| *c);
    assert_eq!(
        code_of(1),
        Some(crate::proto::ErrorCode::NoSuchFile as i32),
        "not offered: refused"
    );
    assert_eq!(
        code_of(2),
        Some(crate::proto::ErrorCode::NoError as i32),
        "offered: served"
    );
}

#[test]
fn the_bytes_moved_are_counted_per_peer_both_ways() {
    let (mut a, mut b) = pair(FolderType::SendReceive, FolderType::SendReceive);
    let big = bytes(300_000, 5);
    a.write("one.bin", &big);
    assert_eq!(a.engine().transferred(b.id).sent, 0, "nothing before");
    connect(&mut a, &mut b);
    eventually("b has a's file", || {
        b.read("one.bin").as_deref() == Some(&big[..])
    });
    let len = big.len() as u64;
    eventually("both sides counted the file's blocks", || {
        a.engine().transferred(b.id).sent >= len && b.engine().transferred(a.id).received >= len
    });
    assert_eq!(
        a.engine().transferred(b.id).received,
        0,
        "b had nothing to send"
    );
}
