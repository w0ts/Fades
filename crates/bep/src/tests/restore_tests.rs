use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::peer::{Content, Corrupt, Opts, Rogue, bytes, content, dir_info, info_for};
use super::{FOLDER, config_for, new_peer, run_collect, wait_until};
use crate::{CancelToken, Error, Event, Mode, proto};

const BLOCK: usize = 128 * 1024;

fn tree() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("empty.txt", Vec::new()),
        ("small.txt", b"hello".to_vec()),
        ("big.bin", bytes(11, 3 * BLOCK + 99)),
        ("exact.bin", bytes(12, BLOCK)),
        ("nested/deeper/data.bin", bytes(13, 200_000)),
        ("nested/with space.txt", bytes(14, 10)),
    ]
}

fn offered() -> Content {
    content(&tree(), &["emptydir", "nested", "nested/deeper"])
}

fn read_all(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for item in fs::read_dir(dir).unwrap() {
            let item = item.unwrap();
            let rel = item
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if item.file_type().unwrap().is_dir() {
                out.push((format!("{rel}/"), Vec::new()));
                walk(root, &item.path(), out);
            } else {
                out.push((rel, fs::read(item.path()).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn expected_tree() -> Vec<(String, Vec<u8>)> {
    let mut want: Vec<(String, Vec<u8>)> = tree()
        .into_iter()
        .map(|(n, d)| (n.to_string(), d))
        .collect();
    for d in ["emptydir/", "nested/", "nested/deeper/"] {
        want.push((d.to_string(), Vec::new()));
    }
    want.sort();
    want
}

#[test]
fn a_fresh_directory_is_restored_byte_identical() {
    let dest = tempfile::tempdir().unwrap();
    let target = dest.path().join("restored");
    let peer = new_peer(Opts::sender(FOLDER, offered()));
    let config = config_for(&peer, &target, Mode::Restore);
    let (result, events) = run_collect(&config, &CancelToken::new());
    let report = result.unwrap();
    assert!(report.complete, "{report:?}");
    assert_eq!(report.files, 6);
    assert_eq!(report.directories, 3);
    assert_eq!(read_all(&target), expected_tree());
    let total: u64 = tree().iter().map(|(_, d)| d.len() as u64).sum();
    assert_eq!(report.bytes_transferred, total);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Progress {
            files_done: 6,
            files_total: 6,
            ..
        }
    )));
    assert_eq!(events.last(), Some(&Event::UpToDate));
    let ccs = peer.stats.client_configs.lock().unwrap();
    assert_eq!(
        ccs[0].folders[0].r#type,
        proto::FolderType::ReceiveOnly as i32
    );
    // Every request carried the block's hash and stayed inside the folder.
    for r in peer.stats.requests.lock().unwrap().iter() {
        assert_eq!(r.folder, FOLDER);
        assert_eq!(r.hash.len(), 32);
        assert!(r.size > 0 && r.size as usize <= BLOCK);
    }
    // The modification time of the index was applied.
    let modified = fs::metadata(target.join("small.txt"))
        .unwrap()
        .modified()
        .unwrap();
    let secs = modified
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!((1_700_000_000..1_700_000_100).contains(&secs));
    wait_until(|| {
        peer.stats
            .closes
            .lock()
            .unwrap()
            .iter()
            .any(|r| r == "done")
    });
}

#[test]
fn a_compressed_index_restores_too() {
    let dest = tempfile::tempdir().unwrap();
    let mut opts = Opts::sender(FOLDER, offered());
    opts.lz4_index = true;
    let peer = new_peer(opts);
    let config = config_for(&peer, dest.path(), Mode::Restore);
    assert!(
        run_collect(&config, &CancelToken::new())
            .0
            .unwrap()
            .complete
    );
    assert_eq!(read_all(dest.path()), expected_tree());
}

#[test]
fn many_small_files_use_the_window() {
    let files: Vec<(String, Vec<u8>)> = (0..60)
        .map(|n| (format!("f/{n:03}.bin"), bytes(n, 1000 + n as usize)))
        .collect();
    let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
    let peer = new_peer(Opts::sender(FOLDER, content(&refs, &["f"])));
    let dest = tempfile::tempdir().unwrap();
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(report.complete);
    assert_eq!(report.files_transferred, 60);
    for (n, d) in &files {
        assert_eq!(&fs::read(dest.path().join(n)).unwrap(), d);
    }
}

#[test]
fn a_partial_file_resumes_and_only_missing_blocks_are_requested() {
    let dest = tempfile::tempdir().unwrap();
    let big = bytes(11, 3 * BLOCK + 99);
    // A cut transfer left a .part with the first block right, the second
    // block wrong, the rest zero.
    let mut partial = vec![0u8; big.len()];
    partial[..BLOCK].copy_from_slice(&big[..BLOCK]);
    partial[BLOCK..BLOCK + 10].copy_from_slice(&[9; 10]);
    fs::write(dest.path().join("big.bin.part"), &partial).unwrap();
    let peer = new_peer(Opts::sender(FOLDER, offered()));
    let config = config_for(&peer, dest.path(), Mode::Restore);
    assert!(
        run_collect(&config, &CancelToken::new())
            .0
            .unwrap()
            .complete
    );
    assert_eq!(read_all(dest.path()), expected_tree());
    let asked: Vec<i64> = peer
        .stats
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.name == "big.bin")
        .map(|r| r.offset)
        .collect();
    assert!(!asked.contains(&0), "the right block was kept: {asked:?}");
    assert_eq!(asked.len(), 3);
}

#[test]
fn a_second_restore_of_the_same_folder_fetches_nothing() {
    let dest = tempfile::tempdir().unwrap();
    let peer = new_peer(Opts::sender(FOLDER, offered()));
    let config = config_for(&peer, dest.path(), Mode::Restore);
    assert!(
        run_collect(&config, &CancelToken::new())
            .0
            .unwrap()
            .complete
    );
    let before = peer.stats.requests.lock().unwrap().len();
    let again = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(again.complete);
    assert_eq!(again.bytes_transferred, 0);
    assert_eq!(peer.stats.requests.lock().unwrap().len(), before);
    assert_eq!(read_all(dest.path()), expected_tree());
}

#[test]
fn a_cut_connection_resumes_on_the_next_one() {
    let dest = tempfile::tempdir().unwrap();
    let mut opts = Opts::sender(FOLDER, offered());
    opts.drop_first_after = Some(3);
    let peer = new_peer(opts);
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let (result, events) = run_collect(&config, &CancelToken::new());
    let report = result.unwrap();
    assert!(report.complete);
    assert_eq!(report.attempts, 2);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Reconnecting { .. }))
    );
    assert_eq!(read_all(dest.path()), expected_tree());
    assert_eq!(peer.stats.connections.load(Ordering::SeqCst), 2);
}

#[test]
fn a_block_that_fails_its_check_is_asked_again_and_a_bad_peer_is_refused() {
    let dest = tempfile::tempdir().unwrap();
    let mut once = Opts::sender(FOLDER, offered());
    once.corrupt = Corrupt::Once;
    let peer = new_peer(once);
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(report.complete, "{report:?}");
    assert_eq!(read_all(dest.path()), expected_tree());
    drop(peer);

    let dest = tempfile::tempdir().unwrap();
    let mut always = Opts::sender(FOLDER, offered());
    always.corrupt = Corrupt::Always;
    let peer = new_peer(always);
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(!report.complete);
    assert_eq!(report.failed.len(), 5, "{:?}", report.failed);
    // No file with data in it was put into place; the empty one is correct.
    let names: Vec<String> = read_all(dest.path()).into_iter().map(|(n, _)| n).collect();
    assert!(
        !names.iter().any(|n| n == "small.txt" || n == "big.bin"),
        "{names:?}"
    );
    assert!(names.contains(&"empty.txt".to_string()));
}

#[test]
fn hostile_names_are_refused_and_nothing_lands_outside() {
    let outer = tempfile::tempdir().unwrap();
    let target = outer.path().join("restore");
    let mut c = content(
        &[
            ("../evil.txt", b"evil".to_vec()),
            ("/abs-evil.txt", b"evil".to_vec()),
            ("a\\b.txt", b"evil".to_vec()),
            ("sub/../../evil2.txt", b"evil".to_vec()),
            ("C:/evil3.txt", b"evil".to_vec()),
            ("e\u{301}.txt", b"nfd".to_vec()),
            (".stfolder/x", b"evil".to_vec()),
            ("unfinished.part", b"evil".to_vec()),
            ("double//slash", b"evil".to_vec()),
            ("ok.txt", b"fine".to_vec()),
            ("Case.txt", b"one".to_vec()),
            ("case.txt", b"two".to_vec()),
            ("lines\nbreak", b"evil".to_vec()),
        ],
        &[],
    );
    let mut link = info_for("a-link", b"", 90, 1);
    link.r#type = proto::FileInfoType::Symlink as i32;
    link.symlink_target = b"/etc".to_vec();
    c.infos.push(link);
    let peer = new_peer(Opts::sender(FOLDER, c));
    let config = config_for(&peer, &target, Mode::Restore);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(!report.complete);
    let names: Vec<String> = read_all(&target).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Case.txt", "ok.txt"], "{names:?}");
    assert_eq!(report.skipped.len(), 12, "{:#?}", report.skipped);
    assert!(
        read_all(outer.path())
            .iter()
            .all(|(n, _)| n.starts_with("restore")),
        "nothing outside the target"
    );
    let requested: Vec<String> = peer
        .stats
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.name.clone())
        .collect();
    assert!(
        requested.iter().all(|n| n == "ok.txt" || n == "Case.txt"),
        "{requested:?}"
    );
}

#[test]
fn a_name_that_is_not_utf8_refuses_the_whole_index() {
    use prost::Message as _;
    let good = proto::Index {
        folder: FOLDER.into(),
        files: vec![info_for("aaaa", b"x", 1, 1)],
        last_sequence: 1,
    }
    .encode_to_vec();
    // Field 1 of the FileInfo is the name; put an invalid byte in it.
    let mut bad = good.clone();
    let at = bad.windows(4).position(|w| w == b"aaaa").unwrap();
    bad[at] = 0xFF;
    let mut opts = Opts::sender(FOLDER, content(&[("x", b"x".to_vec())], &[]));
    opts.raw_index = Some(bad);
    let peer = new_peer(opts);
    let dest = tempfile::tempdir().unwrap();
    let mut config = config_for(&peer, dest.path(), Mode::Restore);
    config.tuning.max_attempts = 1;
    assert!(matches!(
        run_collect(&config, &CancelToken::new()).0,
        Err(Error::Protocol(_))
    ));
    assert_eq!(read_all(dest.path()), []);
}

#[test]
fn inconsistent_entries_are_refused() {
    let mut wrong_size = info_for("wrong-size.bin", &bytes(1, 1000), 1, 1);
    wrong_size.size = 999;
    let mut wrong_hash = info_for("wrong-hash.bin", &bytes(2, 1000), 2, 1);
    wrong_hash.blocks_hash = vec![0; 32];
    let mut gap = info_for("gap.bin", &bytes(3, 2 * BLOCK), 3, 1);
    gap.blocks[1].offset += 1;
    let mut bad_block_size = info_for("odd.bin", &bytes(4, 100), 4, 1);
    bad_block_size.block_size = 1000;
    let mut huge = info_for("huge.bin", &bytes(5, 10), 5, 1);
    huge.blocks[0].size = 40 * 1024 * 1024;
    huge.size = 40 * 1024 * 1024;
    let mut short_hash = info_for("short-hash.bin", &bytes(6, 10), 6, 1);
    short_hash.blocks[0].hash.truncate(5);
    let mut no_blocks = info_for("no-blocks.bin", &bytes(7, 10), 7, 1);
    no_blocks.blocks.clear();
    no_blocks.blocks_hash.clear();
    let good = info_for("good.bin", b"good", 8, 1);
    let mut c = Content::default();
    c.data.insert("good.bin".into(), b"good".to_vec());
    c.infos = vec![
        wrong_size,
        wrong_hash,
        gap,
        bad_block_size,
        huge,
        short_hash,
        no_blocks,
        good,
    ];
    let peer = new_peer(Opts::sender(FOLDER, c));
    let dest = tempfile::tempdir().unwrap();
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(!report.complete);
    assert_eq!(report.skipped.len(), 7, "{:#?}", report.skipped);
    let names: Vec<String> = read_all(dest.path()).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["good.bin"]);
}

#[test]
fn a_peer_that_offers_nothing_for_the_folder_gives_a_clear_error() {
    let dest = tempfile::tempdir().unwrap();
    let mut other = Opts::sender(FOLDER, offered());
    other.announce_folder = false;
    let peer = new_peer(other);
    let config = config_for(&peer, dest.path(), Mode::Restore);
    match run_collect(&config, &CancelToken::new()).0 {
        Err(e @ Error::FolderNotShared(_)) => assert!(e.to_string().contains(FOLDER)),
        other => panic!("{other:?}"),
    }
    drop(peer);
    // Shared but empty.
    let peer = new_peer(Opts::sender(FOLDER, Content::default()));
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let started = Instant::now();
    match run_collect(&config, &CancelToken::new()).0 {
        Err(Error::NothingOffered(id)) => assert_eq!(id, FOLDER),
        other => panic!("{other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(read_all(dest.path()), []);
}

#[test]
fn a_folder_over_the_size_limit_is_refused_before_anything_is_written() {
    let dest = tempfile::tempdir().unwrap();
    let target = dest.path().join("t");
    let peer = new_peer(Opts::sender(FOLDER, offered()));
    let mut config = config_for(&peer, &target, Mode::Restore);
    config.tuning.max_restore_bytes = 100_000;
    assert!(matches!(
        run_collect(&config, &CancelToken::new()).0,
        Err(Error::TooBig(_))
    ));
    assert!(!target.exists());
    assert!(peer.stats.requests.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn links_in_the_target_are_never_followed() {
    let outer = tempfile::tempdir().unwrap();
    let target = outer.path().join("restore");
    let elsewhere = outer.path().join("elsewhere");
    fs::create_dir_all(&target).unwrap();
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("victim.txt"), "original").unwrap();
    // A directory link where a directory is needed, and a file link where a
    // file goes, and a link where the .part would go.
    std::os::unix::fs::symlink(&elsewhere, target.join("nested")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("victim.txt"), target.join("small.txt")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("victim.txt"), target.join("exact.bin.part"))
        .unwrap();
    let peer = new_peer(Opts::sender(FOLDER, offered()));
    let config = config_for(&peer, &target, Mode::Restore);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(!report.complete);
    assert_eq!(
        fs::read_to_string(elsewhere.join("victim.txt")).unwrap(),
        "original"
    );
    assert_eq!(
        fs::read_dir(&elsewhere).unwrap().count(),
        1,
        "nothing was created through a link"
    );
    assert!(
        report.failed.iter().any(|f| f.starts_with("small.txt")),
        "{:?}",
        report.failed
    );
    assert!(
        report
            .failed
            .iter()
            .any(|f| f.starts_with("nested/deeper/data.bin")),
        "{:?}",
        report.failed
    );
    assert!(
        report.failed.iter().any(|f| f.starts_with("exact.bin")),
        "{:?}",
        report.failed
    );
    // The files that did not touch a link arrived.
    assert_eq!(
        fs::read(target.join("big.bin")).unwrap(),
        bytes(11, 3 * BLOCK + 99)
    );
}

#[test]
fn stopping_leaves_the_partial_file_for_the_next_time() {
    let dest = tempfile::tempdir().unwrap();
    let mut slow = Opts::sender(FOLDER, offered());
    slow.response_delay = Duration::from_millis(100);
    let peer = new_peer(slow);
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(350));
        stopper.cancel();
    });
    let started = Instant::now();
    let (result, _) = run_collect(&config, &cancel);
    handle.join().unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(4));
    let names: Vec<String> = read_all(dest.path()).into_iter().map(|(n, _)| n).collect();
    assert!(
        names.iter().any(|n| n.to_lowercase().ends_with(".part")),
        "{names:?}"
    );
    wait_until(|| {
        peer.stats
            .closes
            .lock()
            .unwrap()
            .iter()
            .any(|r| r == "stopped")
    });
    // A new run finishes the job.
    drop(peer);
    let peer = new_peer(Opts::sender(FOLDER, offered()));
    let config = config_for(&peer, dest.path(), Mode::Restore);
    assert!(
        run_collect(&config, &CancelToken::new())
            .0
            .unwrap()
            .complete
    );
    assert_eq!(read_all(dest.path()), expected_tree());
}

#[test]
fn an_oversized_frame_from_the_peer_is_refused() {
    let dest = tempfile::tempdir().unwrap();
    let mut opts = Opts::sender(FOLDER, offered());
    opts.rogue = Rogue::Oversize;
    let peer = new_peer(opts);
    let config = config_for(&peer, dest.path(), Mode::Restore);
    match run_collect(&config, &CancelToken::new()).0 {
        Err(Error::Protocol(text)) => assert!(text.contains("limit")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn deleted_entries_and_directories_with_the_same_name_are_handled() {
    let mut gone = info_for("gone.txt", b"x", 1, 1);
    gone.deleted = true;
    gone.blocks.clear();
    let mut c = content(&[("keep.txt", b"keep".to_vec())], &[]);
    c.infos.push(gone);
    c.infos.push(dir_info("d", 5, 1));
    let peer = new_peer(Opts::sender(FOLDER, c));
    let dest = tempfile::tempdir().unwrap();
    let config = config_for(&peer, dest.path(), Mode::Restore);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(report.complete);
    let names: Vec<String> = read_all(dest.path()).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["d/", "keep.txt"]);
}
