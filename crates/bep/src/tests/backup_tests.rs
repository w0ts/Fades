use std::fs;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::peer::{Mood, Opts, Rogue, TlsMode, bytes, write_tree};
use super::{FOLDER, config_for, new_peer, run_collect, wait_until};
use crate::{CancelToken, DeviceId, Error, Event, Identity, Mode, proto};

fn sample_tree(root: &std::path::Path) -> Vec<(&'static str, Vec<u8>)> {
    let files = vec![
        ("empty.txt", Vec::new()),
        ("small.txt", b"hello".to_vec()),
        ("big.bin", bytes(1, 3 * 128 * 1024 + 77)),
        ("exact.bin", bytes(2, 128 * 1024)),
        ("nested/deeper/data.bin", bytes(3, 200_000)),
        ("nested/with space.txt", bytes(4, 10)),
    ];
    write_tree(root, &files);
    fs::create_dir_all(root.join("emptydir")).unwrap();
    // Names that are never announced.
    fs::write(root.join("unfinished.part"), "x").unwrap();
    fs::create_dir_all(root.join(".stfolder")).unwrap();
    fs::write(root.join(".stignore"), "x").unwrap();
    files
}

#[test]
fn a_directory_arrives_byte_identical_and_the_run_is_confirmed() {
    let src = tempfile::tempdir().unwrap();
    let files = sample_tree(src.path());
    let peer = new_peer(Opts::receiver(FOLDER));
    let config = config_for(&peer, src.path(), Mode::Backup);
    let (result, events) = run_collect(&config, &CancelToken::new());
    let report = result.unwrap();
    assert!(report.complete, "{report:?}");
    assert_eq!(report.files, files.len());
    assert_eq!(report.directories, 3);
    let total: u64 = files.iter().map(|(_, d)| d.len() as u64).sum();
    assert_eq!(report.bytes, total);
    assert_eq!(report.bytes_transferred, total);
    assert_eq!(report.attempts, 1);
    {
        let store = peer.store.lock().unwrap();
        assert_eq!(
            store.files.len(),
            files.len(),
            "{:?}",
            store.files.keys().collect::<Vec<_>>()
        );
        for (name, data) in &files {
            assert_eq!(&store.files[*name].1, data, "{name}");
        }
        assert!(
            !store
                .files
                .keys()
                .any(|k| k.to_lowercase().ends_with(".part") || k.contains(".st"))
        );
        assert!(store.dirs.contains(&"emptydir".to_string()));
        assert!(store.dirs.contains(&"nested/deeper".to_string()));
    }
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::FilesToSend { files: n, .. } if *n == 9))
    );
    assert_eq!(events.last(), Some(&Event::UpToDate));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Connected { peer_name } if peer_name == "test-nas"))
    );
    // What the peer saw of us.
    let hellos = peer.stats.hellos.lock().unwrap();
    assert_eq!(hellos[0].client_name, "Fades");
    assert_eq!(hellos[0].num_connections, 1);
    assert_eq!(
        peer.stats.alpn.lock().unwrap()[0].as_deref(),
        Some(&b"bep/1.0"[..])
    );
    let ccs = peer.stats.client_configs.lock().unwrap();
    assert_eq!(ccs[0].folders.len(), 1);
    assert_eq!(ccs[0].folders[0].id, FOLDER);
    assert_eq!(ccs[0].folders[0].r#type, proto::FolderType::SendOnly as i32);
    assert_eq!(peer.stats.bad_blocks.load(Ordering::SeqCst), 0);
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
fn a_second_run_sends_nothing_and_a_changed_block_sends_one_block() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let peer = new_peer(Opts::receiver(FOLDER));
    let config = config_for(&peer, src.path(), Mode::Backup);
    assert!(
        run_collect(&config, &CancelToken::new())
            .0
            .unwrap()
            .complete
    );
    let again = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(again.complete);
    assert_eq!(again.bytes_transferred, 0);
    assert_eq!(again.files_transferred, 0);
    // Change the middle block of the big file.
    let path = src.path().join("big.bin");
    let mut data = fs::read(&path).unwrap();
    data[128 * 1024 + 5] ^= 0x55;
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&path, &data).unwrap();
    let third = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(third.complete, "{third:?}");
    assert_eq!(third.bytes_transferred, 128 * 1024);
    assert_eq!(peer.store.lock().unwrap().files["big.bin"].1, data);
}

#[test]
fn a_wrong_device_id_is_refused_before_any_data() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let peer = new_peer(Opts::receiver(FOLDER));
    let mut config = config_for(&peer, src.path(), Mode::Backup);
    let other = Identity::generate().unwrap().device_id();
    config.nas_device_id = other;
    let started = Instant::now();
    let (result, events) = run_collect(&config, &CancelToken::new());
    match result {
        Err(Error::WrongDevice { expected, found }) => {
            assert_eq!(expected, other);
            assert_eq!(found, peer.id);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a wrong device is not retried"
    );
    assert!(
        peer.stats.hellos.lock().unwrap().is_empty(),
        "no greeting went out"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Reconnecting { .. }))
    );
    assert!(peer.store.lock().unwrap().files.is_empty());
}

#[test]
fn the_protocol_name_and_tls_13_are_required() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut no_alpn = Opts::receiver(FOLDER);
    no_alpn.tls = TlsMode::NoAlpn;
    let peer = new_peer(no_alpn);
    let config = config_for(&peer, src.path(), Mode::Backup);
    assert!(matches!(
        run_collect(&config, &CancelToken::new()).0,
        Err(Error::Tls(_))
    ));
    assert!(peer.stats.hellos.lock().unwrap().is_empty());
    let mut old = Opts::receiver(FOLDER);
    old.tls = TlsMode::Tls12Only;
    let peer = new_peer(old);
    let config = config_for(&peer, src.path(), Mode::Backup);
    assert!(matches!(
        run_collect(&config, &CancelToken::new()).0,
        Err(Error::Tls(_))
    ));
}

#[test]
fn an_oversized_frame_is_refused() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.rogue = Rogue::Oversize;
    let peer = new_peer(opts);
    let config = config_for(&peer, src.path(), Mode::Backup);
    let started = Instant::now();
    match run_collect(&config, &CancelToken::new()).0 {
        Err(Error::Protocol(text)) => assert!(text.contains("limit"), "{text}"),
        other => panic!("{other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn hostile_requests_get_error_codes_and_never_a_file_outside() {
    let outer = tempfile::tempdir().unwrap();
    let src = outer.path().join("snapshot");
    fs::create_dir_all(&src).unwrap();
    sample_tree(&src);
    fs::write(outer.path().join("secret.txt"), "TOP SECRET").unwrap();
    let ask = |id: i32, folder: &str, name: &str, size: i32| proto::Request {
        id,
        folder: folder.into(),
        name: name.into(),
        size,
        ..Default::default()
    };
    let mut opts = Opts::receiver(FOLDER);
    opts.extra_requests = vec![
        ask(1, FOLDER, "../secret.txt", 10),
        ask(2, FOLDER, "/etc/passwd", 10),
        ask(3, FOLDER, "nested\\..\\..\\secret.txt", 10),
        ask(4, FOLDER, "nosuchfile", 10),
        ask(5, "other-folder", "small.txt", 5),
        ask(6, FOLDER, "small.txt", 0),
        ask(7, FOLDER, "small.txt", i32::MAX),
        ask(8, FOLDER, "emptydir", 10),
        ask(9, FOLDER, "nested/./deeper/data.bin", 10),
        ask(10, FOLDER, "small.txt", 3),
        // The one empty block an empty file is announced with.
        ask(11, FOLDER, "empty.txt", 0),
    ];
    let peer = new_peer(opts);
    let config = config_for(&peer, &src, Mode::Backup);
    assert!(
        run_collect(&config, &CancelToken::new())
            .0
            .unwrap()
            .complete
    );
    let codes = peer.stats.codes.lock().unwrap();
    let code_of = |id: i32| codes.iter().find(|(i, _)| *i == id).map(|(_, c)| *c);
    for id in [1, 2, 3, 4, 5, 7, 9] {
        assert_eq!(
            code_of(id),
            Some(proto::ErrorCode::NoSuchFile as i32),
            "request {id}"
        );
    }
    assert_eq!(code_of(8), Some(proto::ErrorCode::InvalidFile as i32));
    // Ranges that are not one of the file's blocks.
    assert_eq!(code_of(6), Some(proto::ErrorCode::InvalidFile as i32));
    assert_eq!(code_of(10), Some(proto::ErrorCode::InvalidFile as i32));
    assert_eq!(code_of(11), Some(proto::ErrorCode::NoError as i32));
}

#[test]
fn a_file_changed_after_indexing_is_never_sent_with_wrong_data() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let victim = src.path().join("big.bin");
    let hook_path = victim.clone();
    let mut opts = Opts::receiver(FOLDER);
    opts.before_requests = Some(Arc::new(move || {
        let mut data = fs::read(&hook_path).unwrap();
        data[10] ^= 0xFF;
        fs::write(&hook_path, data).unwrap();
    }));
    let peer = new_peer(opts);
    let config = config_for(&peer, src.path(), Mode::Backup);
    let before = fs::read(&victim).unwrap();
    let (result, _) = run_collect(&config, &CancelToken::new());
    let report = result.unwrap();
    assert!(!report.complete, "not every file was confirmed");
    let store = peer.store.lock().unwrap();
    // The changed file never arrived as wrong data: absent, or it is the
    // old content (never the new one under the old hash).
    let new_content = fs::read(&victim).unwrap();
    assert_ne!(before, new_content);
    if let Some((_, data)) = store.files.get("big.bin") {
        assert_eq!(data, &before);
    }
    assert!(
        peer.stats
            .codes
            .lock()
            .unwrap()
            .iter()
            .any(|(_, c)| *c == proto::ErrorCode::InvalidFile as i32)
    );
    assert_eq!(peer.stats.bad_blocks.load(Ordering::SeqCst), 1);
    assert!(
        store.files.contains_key("small.txt"),
        "the other files still went"
    );
}

#[test]
fn a_cut_connection_is_retried_and_the_run_completes() {
    let src = tempfile::tempdir().unwrap();
    let files = sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.drop_first_after = Some(2);
    let peer = new_peer(opts);
    let config = config_for(&peer, src.path(), Mode::Backup);
    let (result, events) = run_collect(&config, &CancelToken::new());
    let report = result.unwrap();
    assert!(report.complete);
    assert_eq!(report.attempts, 2);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Reconnecting { attempt: 2, .. }))
    );
    let store = peer.store.lock().unwrap();
    for (name, data) in &files {
        assert_eq!(&store.files[*name].1, data);
    }
    assert_eq!(peer.stats.connections.load(Ordering::SeqCst), 2);
}

#[test]
fn giving_up_after_the_attempts_returns_the_error() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let peer = new_peer(Opts::receiver(FOLDER));
    let mut config = config_for(&peer, src.path(), Mode::Backup);
    // A port with nothing behind it.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    config.nas_addr = closed.local_addr().unwrap().to_string();
    drop(closed);
    config.tuning.max_attempts = 3;
    let (result, events) = run_collect(&config, &CancelToken::new());
    assert!(matches!(result, Err(Error::Io(_))));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Reconnecting { .. }))
            .count(),
        2
    );
}

#[test]
fn stopping_ends_the_run_quickly_while_waiting_and_while_backing_off() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.mood = Mood::Stall;
    let peer = new_peer(opts);
    let mut config = config_for(&peer, src.path(), Mode::Backup);
    config.tuning.settle = Duration::from_secs(60);
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        stopper.cancel();
    });
    let started = Instant::now();
    let (result, _) = run_collect(&config, &cancel);
    handle.join().unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
    wait_until(|| {
        peer.stats
            .closes
            .lock()
            .unwrap()
            .iter()
            .any(|r| r == "stopped")
    });
    // Already stopped before the start.
    let (result, _) = run_collect(&config, &cancel);
    assert!(matches!(result, Err(Error::Cancelled)));
    // Stopped while backing off between attempts.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    config.nas_addr = closed.local_addr().unwrap().to_string();
    drop(closed);
    config.tuning.backoff_start = Duration::from_secs(30);
    config.tuning.backoff_max = Duration::from_secs(30);
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        stopper.cancel();
    });
    let started = Instant::now();
    let (result, _) = run_collect(&config, &cancel);
    handle.join().unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn pings_go_out_when_idle_and_a_silent_peer_times_out() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.mood = Mood::Stall;
    let peer = new_peer(opts);
    let mut config = config_for(&peer, src.path(), Mode::Backup);
    config.tuning.settle = Duration::from_secs(60);
    config.tuning.ping_interval = Duration::from_millis(200);
    config.tuning.receive_timeout = Duration::from_millis(1500);
    config.tuning.max_attempts = 1;
    let (result, _) = run_collect(&config, &CancelToken::new());
    assert!(matches!(result, Err(Error::Timeout(_))), "{result:?}");
    assert!(peer.stats.pings.load(Ordering::SeqCst) >= 3);
}

#[test]
fn an_unshared_folder_is_reported_in_plain_words() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.announce_folder = false;
    let peer = new_peer(opts);
    let config = config_for(&peer, src.path(), Mode::Backup);
    let (result, events) = run_collect(&config, &CancelToken::new());
    match result {
        Err(Error::FolderNotShared(id)) => assert_eq!(id, FOLDER),
        other => panic!("{other:?}"),
    }
    assert!(events.contains(&Event::WaitingForFolder));
    assert!(peer.store.lock().unwrap().files.is_empty());
}

#[test]
fn a_close_with_a_reason_is_reported() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.rogue = Rogue::CloseWith("go away".into());
    let peer = new_peer(opts);
    let mut config = config_for(&peer, src.path(), Mode::Backup);
    config.tuning.max_attempts = 1;
    match run_collect(&config, &CancelToken::new()).0 {
        Err(Error::Closed(reason)) => assert_eq!(reason, "go away"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_compressed_index_from_the_peer_is_understood() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.lz4_index = true;
    let peer = new_peer(opts);
    let config = config_for(&peer, src.path(), Mode::Backup);
    assert!(
        run_collect(&config, &CancelToken::new())
            .0
            .unwrap()
            .complete
    );
    // The second run learns that nothing is missing from the compressed Index alone.
    let again = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(again.complete);
    assert_eq!(again.bytes_transferred, 0);
}

#[test]
fn nothing_to_send_and_wrong_settings_are_refused_before_connecting() {
    let empty = tempfile::tempdir().unwrap();
    let peer = new_peer(Opts::receiver(FOLDER));
    let config = config_for(&peer, empty.path(), Mode::Backup);
    assert!(matches!(
        run_collect(&config, &CancelToken::new()).0,
        Err(Error::Config(_))
    ));
    let mut missing = config_for(&peer, &empty.path().join("nope"), Mode::Backup);
    missing.nas_device_id = DeviceId::from_bytes([1; 32]);
    assert!(matches!(
        run_collect(&missing, &CancelToken::new()).0,
        Err(Error::Config(_))
    ));
    let wrong_mode = config_for(&peer, empty.path(), Mode::Restore);
    assert!(matches!(
        crate::run_backup(&wrong_mode, &CancelToken::new(), &mut |_| {}),
        Err(Error::Config(_))
    ));
    assert_eq!(peer.stats.connections.load(Ordering::SeqCst), 0);
}

#[test]
fn without_confirmation_the_run_ends_after_the_settle_time() {
    let src = tempfile::tempdir().unwrap();
    sample_tree(src.path());
    let mut opts = Opts::receiver(FOLDER);
    opts.mood = Mood::NoConfirm;
    let peer = new_peer(opts);
    let mut config = config_for(&peer, src.path(), Mode::Backup);
    config.tuning.settle = Duration::from_millis(600);
    let report = run_collect(&config, &CancelToken::new()).0.unwrap();
    assert!(!report.complete, "no confirmation means not complete");
    assert_eq!(
        peer.store.lock().unwrap().files.len(),
        6,
        "yet everything was sent"
    );
}

#[test]
fn the_wire_addresses_default_to_port_22000() {
    use crate::session::with_port;
    assert_eq!(with_port("nas.local"), "nas.local:22000");
    assert_eq!(with_port("nas.local:2222"), "nas.local:2222");
    assert_eq!(with_port("tcp://nas.local:22000"), "nas.local:22000");
    assert_eq!(with_port("192.168.1.5"), "192.168.1.5:22000");
    assert_eq!(with_port("[::1]:22000"), "[::1]:22000");
    assert_eq!(with_port("::1"), "[::1]:22000");
    assert_eq!(with_port(" nas \n"), "nas:22000");
}
