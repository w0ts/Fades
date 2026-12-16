use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::coordinator::*;
use crate::policy::{FOLDER_LIBRARY, FOLDER_SETTINGS};
use crate::settings::{
    CAT_MAPPINGS, Change, Item, Seen, SettingsStore, Switches, add_seen, hash_of,
};

use super::*;

/// Copies the peers' files into this device's folders when asked to wait.
struct LoopTransport {
    peers: Vec<(String, PathBuf, PathBuf)>,
    mine: (PathBuf, PathBuf),
    published: Mutex<Vec<String>>,
}

fn copy_tree(from: &Path, to: &Path) {
    if !from.exists() {
        return;
    }
    fs::create_dir_all(to).expect("mkdir");
    for e in fs::read_dir(from).expect("dir").flatten() {
        let dst = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &dst);
        } else {
            fs::copy(e.path(), dst).expect("copy");
        }
    }
}

impl SyncTransport for LoopTransport {
    fn publish(&self, folder: &str) -> Result<(), String> {
        self.published
            .lock()
            .map_err(|e| e.to_string())?
            .push(folder.to_owned());
        Ok(())
    }

    fn wait_for_peers(
        &self,
        folder: &str,
        _t: Duration,
        cancel: &CancelToken,
    ) -> Result<Wait, String> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        for (device, lib, set) in &self.peers {
            if folder == FOLDER_LIBRARY {
                copy_records(lib, &self.mine.0, device);
            } else if folder == FOLDER_SETTINGS {
                let rel = Path::new("settings").join(crate::shard::device_dir(device));
                copy_tree(&set.join(&rel), &self.mine.1.join(&rel));
            }
        }
        Ok(Wait::Settled)
    }
}

#[derive(Default)]
struct Store {
    items: Mutex<Vec<Item>>,
}

impl SettingsStore for Store {
    fn items(&self) -> Vec<Item> {
        self.items.lock().map_or_else(|_| Vec::new(), |i| i.clone())
    }

    fn apply(&self, changes: &[Change]) -> Result<(), String> {
        let mut items = self.items.lock().map_err(|e| e.to_string())?;
        for c in changes {
            match c {
                Change::Put(i) => {
                    items.retain(|x| !(x.category == i.category && x.name == i.name));
                    items.push(i.clone());
                }
                Change::Delete { category, name } => {
                    items.retain(|x| !(&x.category == category && &x.name == name));
                }
            }
        }
        Ok(())
    }
}

struct Node {
    data: SyncData,
    lib: Arc<Mutex<Library>>,
    store: Arc<Store>,
    dir: TempDir,
}

fn nodes() -> [Node; 2] {
    let dirs = [
        tempfile::tempdir().expect("a"),
        tempfile::tempdir().expect("b"),
    ];
    let ids = ["DEV-A", "DEV-B"];
    let paths: Vec<(PathBuf, PathBuf)> = dirs
        .iter()
        .map(|d| (d.path().join("lib"), d.path().join("set")))
        .collect();
    let mut out = Vec::new();
    for (i, dir) in dirs.into_iter().enumerate() {
        let peer = 1 - i;
        let transport = LoopTransport {
            peers: vec![(
                ids[peer].to_owned(),
                paths[peer].0.clone(),
                paths[peer].1.clone(),
            )],
            mine: paths[i].clone(),
            published: Mutex::default(),
        };
        let lib = Arc::new(Mutex::new(Library::open_in_memory().expect("lib")));
        let store = Arc::new(Store::default());
        let config = SyncConfig {
            device: ids[i].to_owned(),
            device_name: ids[i].to_owned(),
            library_root: paths[i].0.clone(),
            settings_root: paths[i].1.clone(),
            backup_dir: dir.path().join("backups"),
            switches: Switches::default(),
            before: Switches::default(),
            library: true,
            wait: Duration::from_secs(1),
            identify: false,
            scope: None,
            catalog_root: None,
            shares: crate::coordinator::Shares::default(),
        };
        let data = SyncData::new(
            config,
            lib.clone(),
            Arc::new(transport),
            Some(store.clone()),
        );
        out.push(Node {
            data,
            lib,
            store,
            dir,
        });
    }
    let [a, b] = <[Node; 2]>::try_from(out).unwrap_or_else(|_| unreachable!());
    [a, b]
}

#[test]
fn two_coordinators_sync_library_and_settings_with_progress_events() {
    let [a, b] = nodes();
    a.lib
        .lock()
        .expect("lock")
        .sync_connection()
        .execute(
            "INSERT INTO tracks (path, title, uid) VALUES ('/a/1.mp3', 'One', 'aa01')",
            [],
        )
        .expect("insert");
    a.store
        .apply(&[Change::Put(Item {
            category: CAT_MAPPINGS.into(),
            name: "S4".into(),
            bytes: b"map".to_vec(),
        })])
        .expect("apply");
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let record = move |p: Progress| sink.lock().expect("lock").push(p);
    let a = Arc::new(a);
    a.data
        .run_once(RunOptions::default(), &CancelToken::new(), &record)
        .expect("a");
    b.data
        .run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
        .expect("b");
    assert!(
        b.lib
            .lock()
            .expect("lock")
            .track_by_uid("aa01")
            .expect("q")
            .is_some()
    );
    assert_eq!(b.store.items().len(), 1);
    let seen = events.lock().expect("lock").clone();
    assert_eq!(seen.first(), Some(&Progress::Exporting));
    assert_eq!(seen.last(), Some(&Progress::Done));
    assert!(
        seen.iter()
            .any(|p| matches!(p, Progress::Waiting { folder } if folder == FOLDER_LIBRARY))
    );
}

/// What the app said of a change reaches the ledger of the next round, and
/// the rounds after it: its own form of the change is no edit.
#[test]
fn what_the_app_made_of_a_change_is_not_sent_back() {
    let [a, b] = nodes();
    let item = |bytes: &[u8]| Item {
        category: CAT_MAPPINGS.into(),
        name: "S4".into(),
        bytes: bytes.to_vec(),
    };
    let round = |n: &Node| {
        n.data
            .run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
            .expect("round")
            .settings_changes
    };
    let sent = Change::Put(item(b"MAP"));
    a.store.apply(std::slice::from_ref(&sent)).expect("apply");
    round(&a);
    assert_eq!(round(&b), 1);
    b.store.apply(&[Change::Put(item(b"map"))]).expect("apply");
    let root = b.dir.path().join("set");
    add_seen(&root, &[Seen::new(&sent, hash_of(Some(b"map")), false)]).expect("said");
    for _ in 0..3 {
        assert_eq!((round(&b), round(&a)), (0, 0));
    }
    assert!(!b.dir.path().join("set.seen.json").exists(), "read once");
    assert_eq!(a.store.items(), [item(b"MAP")]);
}

#[test]
fn a_run_on_a_worker_thread_can_be_cancelled_and_joined() {
    let [a, _b] = nodes();
    let data = Arc::new(a.data);
    let handle = data.clone().spawn(RunOptions::default(), |_| {});
    let result = handle.join();
    assert!(result.is_ok());
    let cancelled = CancelToken::new();
    cancelled.cancel();
    assert!(matches!(
        data.run_once(RunOptions::default(), &cancelled, &|_| {}),
        Err(crate::Error::Cancelled)
    ));
}

#[test]
fn a_large_removal_stops_the_run_with_a_plan() {
    let [a, b] = nodes();
    {
        let mut lib = a.lib.lock().expect("lock");
        let conn = lib.sync_connection();
        for i in 0..400 {
            conn.execute(
                "INSERT INTO tracks (path, title, uid) VALUES (?1, 'x', ?2)",
                params![format!("/a/{i}.mp3"), format!("t{i:04}")],
            )
            .expect("insert");
        }
    }
    a.data
        .run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
        .expect("a");
    b.data
        .run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
        .expect("b");
    a.lib
        .lock()
        .expect("lock")
        .sync_connection()
        .execute("DELETE FROM tracks", [])
        .expect("delete");
    a.data
        .run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
        .expect("a");
    let summary = b
        .data
        .run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
        .expect("b");
    assert!(matches!(
        summary.import,
        Some(ImportOutcome::NeedsConfirm(_))
    ));
    let summary = b
        .data
        .run_once(RunOptions { confirmed: true }, &CancelToken::new(), &|_| {})
        .expect("b");
    assert!(matches!(summary.import, Some(ImportOutcome::Applied(_))));
    assert_eq!(
        b.lib.lock().expect("lock").tracks().expect("tracks").len(),
        0
    );
}

/// A round cuts the playlists shared with a guest (and only a round that
/// has a share does): with no share nothing but the usual folders is
/// written, so the own-devices path is what it was.
#[test]
fn a_round_writes_the_cut_for_a_guest_and_nothing_without_a_share() {
    use crate::share_export::{GuestShare, ShareList};
    let dir = tempfile::tempdir().expect("dir");
    let lib = Arc::new(Mutex::new(Library::open_in_memory().expect("lib")));
    {
        let mut l = lib.lock().expect("lock");
        l.sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES ('/a/1.mp3', 'One', 'aa01')",
                [],
            )
            .expect("insert");
        let list = l
            .create_node(None, fades_library::NodeKind::Playlist, "Mix", None)
            .expect("list");
        let id = l.track_by_uid("aa01").expect("q").expect("row");
        l.add_to_playlist(list, &[id]).expect("add");
    }
    let key = {
        let mut l = lib.lock().expect("lock");
        let cat = crate::scope_db::catalog(&mut l).expect("catalog");
        cat.lists.into_keys().next().expect("key")
    };
    let transport = LoopTransport {
        peers: Vec::new(),
        mine: (dir.path().join("lib"), dir.path().join("set")),
        published: Mutex::default(),
    };
    let share_dir = dir.path().join("share-out").join("DEV-G");
    let config = |shares: crate::coordinator::Shares| SyncConfig {
        device: "DEV-A".to_owned(),
        device_name: "A".to_owned(),
        library_root: dir.path().join("lib"),
        settings_root: dir.path().join("set"),
        backup_dir: dir.path().join("backups"),
        switches: Switches::default(),
        before: Switches::default(),
        library: false,
        wait: Duration::from_secs(1),
        identify: false,
        scope: None,
        catalog_root: None,
        shares,
    };
    let none = SyncData::new(
        config(crate::coordinator::Shares::default()),
        lib.clone(),
        Arc::new(LoopTransport {
            peers: Vec::new(),
            mine: transport.mine.clone(),
            published: Mutex::default(),
        }),
        None,
    );
    none.run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
        .expect("round");
    assert!(!dir.path().join("share-out").exists(), "no share, no cut");
    let share = GuestShare {
        guest: "DEV-G".to_owned(),
        host_name: "A".to_owned(),
        folder: "fades-share-A-G".to_owned(),
        dir: share_dir.clone(),
        lists: vec![ShareList {
            key,
            access: "read".to_owned(),
            since: 0,
        }],
    };
    let data = SyncData::new(
        config(crate::coordinator::Shares {
            out: vec![share],
            receive: Vec::new(),
            mine: std::collections::BTreeSet::new(),
            ..Default::default()
        }),
        lib,
        Arc::new(transport),
        None,
    );
    data.run_once(RunOptions::default(), &CancelToken::new(), &|_| {})
        .expect("round");
    assert!(share_dir.join(crate::share_export::MANIFEST).is_file());
    let text = fs::read_to_string(share_dir.join("records/DEV-A/track-0000.jsonl")).expect("track");
    assert!(text.contains("aa01"));
}
