//! What a crash may leave behind, as seen against the other program on a
//! real network (2026-12-08): a file received a few seconds before the
//! process was killed had no record on restart, was scanned as a new local
//! file, and beat the peer's later deletion (it came back on both sides).

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::CancelToken;
use crate::Identity;
use crate::engine::{ConflictCopyResolver, EngineConfig, SyncEngine};
use crate::folder::{Folder, FolderConfig};
use crate::proto::FileInfo;
use crate::scan;
use crate::state::{FileState, MemoryState, StateStore};
use crate::vector::{self, Order};

use super::wait_until;

/// The record a peer would announce for `name` as it is on disk.
fn announced(dir: &std::path::Path, name: &str, by: u64, counter: u64) -> FileInfo {
    let path = dir.join(name);
    let meta = fs::metadata(&path).unwrap();
    let entry = scan::file_entry(
        &path,
        name.into(),
        PathBuf::from(name),
        &meta,
        &CancelToken::new(),
    )
    .unwrap()
    .unwrap();
    FileInfo {
        version: Some(vector::single(by, counter)),
        modified_by: by,
        ..entry.to_file_info(by)
    }
}

#[test]
fn a_file_without_a_record_that_a_peer_announced_takes_the_peers_version() {
    let dir = tempfile::tempdir().unwrap();
    let me = Identity::generate().unwrap().device_id();
    let peer = Identity::generate().unwrap().device_id();
    let store = MemoryState::default();
    let folder = Folder::open(FolderConfig::new("f", dir.path()), me, &store).unwrap();
    fs::write(dir.path().join("received.bin"), b"sent by the peer").unwrap();
    fs::write(dir.path().join("edited.bin"), b"changed here since").unwrap();
    fs::write(dir.path().join("mine.bin"), b"made on this device").unwrap();
    let received = announced(dir.path(), "received.bin", peer.short(), 5);
    fs::write(dir.path().join("other.bin"), b"what the peer had").unwrap();
    let different = announced(dir.path(), "other.bin", peer.short(), 6);
    let edited = FileInfo {
        name: "edited.bin".into(),
        ..different
    };
    folder.with_db(|db| {
        let view = db.peers.entry(peer).or_default();
        view.files.insert(received.name.clone(), received.clone());
        view.files.insert(edited.name.clone(), edited.clone());
    });

    folder.scan(&CancelToken::new()).unwrap();

    let local = |name: &str| folder.with_db(|db| db.files[name].clone());
    let got = local("received.bin");
    assert_eq!(
        vector::compare(got.version.as_ref(), received.version.as_ref()),
        Order::Equal,
        "a received file is not a new edit"
    );
    assert_eq!(got.modified_by, peer.short());
    // Different content than the peer announced: a change of this device.
    let changed = local("edited.bin");
    assert_eq!(
        vector::compare(changed.version.as_ref(), edited.version.as_ref()),
        Order::Concurrent
    );
    assert_eq!(local("mine.bin").modified_by, me.short());
}

#[test]
fn changed_state_is_written_within_the_save_gap_without_a_scan() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("first.bin"), b"there from the start").unwrap();
    let store = Arc::new(FileState::new(dir.path().join("state")));
    let me = Identity::generate().unwrap().device_id();
    let mut cfg = EngineConfig::new("test");
    // No scan will be due for the whole test.
    cfg.rescan_interval = Duration::from_secs(3600);
    cfg.save_gap = Duration::from_millis(400);
    let engine = SyncEngine::new(
        me,
        Arc::clone(&store) as Arc<dyn StateStore>,
        Arc::new(ConflictCopyResolver),
        cfg,
    );
    engine.add_folder(FolderConfig::new("f", &data)).unwrap();
    wait_until(|| engine.status("f").is_some_and(|s| s.max_sequence > 0));
    // A change recorded right after a save stays unsaved at first (the gap).
    fs::write(data.join("late.bin"), b"recorded, not yet saved").unwrap();
    engine.rescan("f").unwrap();
    let on_disk = |store: &FileState| {
        store
            .load("f")
            .unwrap()
            .is_some_and(|s| s.files.iter().any(|f| f.name == "late.bin"))
    };
    wait_until(|| on_disk(&store));
    engine.stop();
}
