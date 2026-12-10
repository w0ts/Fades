//! Interop tests against the official program. They are NEVER part of a normal
//! run: every test is ignored unless asked for, and needs the path of a
//! downloaded and verified binary in `FADES_BEP_SYNCTHING`. See
//! `crates/bep/scripts/interop.md`.
//!
//! WRITTEN BUT NEVER RUN: the command line flags, the REST paths and the
//! config field names below come from the public documentation and may need
//! small changes for the version that is used.
//!
//! Two loopback instances in temporary folders; discovery, relays, address
//! translation and usage reports are switched off in the config BEFORE the
//! first start, and HOME points into the temporary folder so nothing is
//! written elsewhere.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use fades_bep::{CancelToken, Config, DeviceId, Error, Identity, Mode, Report};
use serde_json::json;

const FOLDER: &str = "fades-interop";

fn binary() -> PathBuf {
    let path = std::env::var_os("FADES_BEP_SYNCTHING")
        .expect("set FADES_BEP_SYNCTHING to the verified syncthing binary");
    PathBuf::from(path)
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    listener.local_addr().expect("an address").port()
}

/// One instance of the official program, killed (by its own process handle)
/// when dropped.
struct Instance {
    child: Child,
    gui_port: u16,
    pub listen_port: u16,
    api_key: String,
    pub device_id: DeviceId,
}

fn run_checked(binary: &Path, home: &Path, args: &[&str]) {
    let output = Command::new(binary)
        .args(args)
        .env("HOME", home)
        .env("STNODEFAULTFOLDER", "1")
        .env("STNOUPGRADE", "1")
        .output()
        .expect("the binary starts");
    assert!(
        output.status.success(),
        "{args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Replaces `<name>old</name>` with `<name>new</name>`; refuses to go on when
/// the element is not there, so nothing starts with discovery still on.
fn set_option(config: &mut String, name: &str, old: &str, new: &str) {
    let from = format!("<{name}>{old}</{name}>");
    let to = format!("<{name}>{new}</{name}>");
    assert!(
        config.contains(&from),
        "config.xml has no {from}: adapt this test"
    );
    *config = config.replace(&from, &to);
}

/// The device ID is the SHA-256 of the certificate: read it from cert.pem.
fn device_id_of(home: &Path) -> DeviceId {
    let pem = std::fs::read_to_string(home.join("cert.pem")).expect("cert.pem");
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body.trim())
        .expect("a PEM certificate");
    DeviceId::from_cert_der(&der)
}

impl Instance {
    fn start(binary: &Path, root: &Path, name: &str) -> Self {
        let home = root.join(format!("{name}-home"));
        std::fs::create_dir_all(&home).expect("home");
        let home_arg = home.to_str().expect("utf-8 path");
        run_checked(binary, &home, &["generate", &format!("--home={home_arg}")]);
        let (gui_port, listen_port) = (free_port(), free_port());
        let config_path = home.join("config.xml");
        let mut config = std::fs::read_to_string(&config_path).expect("config.xml");
        for name in [
            "globalAnnounceEnabled",
            "localAnnounceEnabled",
            "relaysEnabled",
            "natEnabled",
        ] {
            set_option(&mut config, name, "true", "false");
        }
        set_option(&mut config, "urAccepted", "0", "-1");
        set_option(
            &mut config,
            "listenAddress",
            "default",
            &format!("tcp://127.0.0.1:{listen_port}"),
        );
        set_option(&mut config, "startBrowser", "true", "false");
        std::fs::write(&config_path, config).expect("write config.xml");
        let api_key = format!("interop-{name}-key");
        let child = Command::new(binary)
            .args([
                "serve",
                &format!("--home={home_arg}"),
                "--no-browser",
                "--no-restart",
                &format!("--gui-address=127.0.0.1:{gui_port}"),
                &format!("--gui-apikey={api_key}"),
            ])
            .env("HOME", &home)
            .env("STNODEFAULTFOLDER", "1")
            .env("STNOUPGRADE", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the binary starts");
        let device_id = device_id_of(&home);
        let me = Self {
            child,
            gui_port,
            listen_port,
            api_key,
            device_id,
        };
        me.wait_ready();
        me
    }

    /// A tiny HTTP/1.0 client for the instance's own loopback REST port.
    fn rest(&self, method: &str, path: &str, body: Option<&serde_json::Value>) -> (u16, String) {
        let payload = body.map_or_else(String::new, ToString::to_string);
        let mut stream = TcpStream::connect(("127.0.0.1", self.gui_port)).expect("the REST port");
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("timeout");
        let request = format!(
            "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1\r\nX-API-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            self.api_key,
            payload.len()
        );
        stream.write_all(request.as_bytes()).expect("send");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("answer");
        let status = answer
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let text = answer
            .split_once("\r\n\r\n")
            .map_or_else(String::new, |(_, b)| b.to_string());
        (status, text)
    }

    fn wait_ready(&self) {
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end {
            if let Ok(mut s) = TcpStream::connect(("127.0.0.1", self.gui_port)) {
                let _ = s.write_all(b"GET /rest/noauth/health HTTP/1.0\r\n\r\n");
                let mut answer = String::new();
                if s.read_to_string(&mut answer).is_ok() && answer.contains(" 200 ") {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        panic!("the instance never became ready");
    }

    fn put(&self, path: &str, body: &serde_json::Value) {
        let (status, text) = self.rest("PUT", path, Some(body));
        assert!(
            (200..300).contains(&status),
            "PUT {path} gave {status}: {text}"
        );
    }

    /// A receive-only folder with trash-can versioning, shared with `peer`.
    fn share_folder(&self, path: &Path, peer: DeviceId) {
        self.put(
            &format!("/rest/config/devices/{peer}"),
            &json!({"deviceID": peer.to_string(), "name": "fades", "addresses": ["dynamic"], "autoAcceptFolders": false}),
        );
        self.put(
            &format!("/rest/config/folders/{FOLDER}"),
            &json!({
                "id": FOLDER, "label": FOLDER, "path": path.to_str().expect("utf-8"),
                "type": "receiveonly", "fsWatcherEnabled": false, "rescanIntervalS": 3600,
                "devices": [{"deviceID": peer.to_string()}],
                "versioning": {"type": "trashcan", "params": {"cleanoutDays": "0"}},
            }),
        );
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

fn make_source(root: &Path) {
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("empty.txt", Vec::new()),
        ("small.txt", b"hello".to_vec()),
        ("big.bin", bytes(1, 5 * 128 * 1024 + 17)),
        ("nested/deeper/data.bin", bytes(2, 300_000)),
        ("nested/with space.txt", bytes(3, 10)),
        ("nested/caf\u{e9}.txt", bytes(4, 4000)),
    ];
    for (name, data) in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, data).expect("file");
    }
    std::fs::create_dir_all(root.join("emptydir")).expect("dir");
}

fn read_tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for item in std::fs::read_dir(dir).expect("dir") {
            let item = item.expect("entry");
            let rel = item
                .path()
                .strip_prefix(root)
                .expect("below")
                .to_string_lossy()
                .replace('\\', "/");
            if rel.starts_with(".st") {
                continue;
            }
            if item.file_type().expect("type").is_dir() {
                out.push((format!("{rel}/"), Vec::new()));
                walk(root, &item.path(), out);
            } else {
                out.push((rel, std::fs::read(item.path()).expect("read")));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// Waits for the instance to hold exactly the source tree.
fn wait_same(nas_dir: &Path, source: &Path) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if read_tree(nas_dir) == read_tree(source) {
            return;
        }
        assert!(
            Instant::now() < end,
            "the NAS folder never matched the source"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

struct Setup {
    _root: tempfile::TempDir,
    source: PathBuf,
    nas_dir: PathBuf,
    nas: Instance,
    identity: Identity,
}

fn setup() -> Setup {
    let root = tempfile::tempdir().expect("scratch");
    let source = root.path().join("source");
    let nas_dir = root.path().join("nas-folder");
    std::fs::create_dir_all(&source).expect("source");
    std::fs::create_dir_all(&nas_dir).expect("nas folder");
    make_source(&source);
    let nas = Instance::start(&binary(), root.path(), "nas");
    let identity = Identity::generate().expect("identity");
    nas.share_folder(&nas_dir, identity.device_id());
    Setup {
        _root: root,
        source,
        nas_dir,
        nas,
        identity,
    }
}

fn config(setup: &Setup, dir: &Path, mode: Mode) -> Config {
    let mut config = Config::new(
        setup.identity.clone(),
        format!("127.0.0.1:{}", setup.nas.listen_port),
        setup.nas.device_id,
        FOLDER,
        dir,
        mode,
    );
    config.tuning.folder_wait = Duration::from_secs(60);
    config.tuning.settle = Duration::from_secs(20);
    config
}

fn backup(setup: &Setup) -> Report {
    let config = config(setup, &setup.source, Mode::Backup);
    fades_bep::run_backup(&config, &CancelToken::new(), &mut |e| {
        println!("{}", e.message());
    })
    .expect("the backup runs")
}

#[test]
#[ignore = "needs a Syncthing binary: set FADES_BEP_SYNCTHING"]
fn backup_then_byte_compare() {
    let setup = setup();
    let report = backup(&setup);
    wait_same(&setup.nas_dir, &setup.source);
    assert!(report.complete, "{report:?}");
}

#[test]
#[ignore = "needs a Syncthing binary: set FADES_BEP_SYNCTHING"]
fn restore_byte_compare() {
    let setup = setup();
    backup(&setup);
    wait_same(&setup.nas_dir, &setup.source);
    let target = tempfile::tempdir().expect("target");
    let config = config(&setup, &target.path().join("restored"), Mode::Restore);
    let report = fades_bep::run_restore(&config, &CancelToken::new(), &mut |e| {
        println!("{}", e.message());
    })
    .expect("the restore runs");
    assert!(report.complete, "{report:?}");
    assert_eq!(
        read_tree(&target.path().join("restored")),
        read_tree(&setup.source)
    );
}

#[test]
#[ignore = "needs a Syncthing binary: set FADES_BEP_SYNCTHING"]
fn a_changed_file_sends_only_the_changed_blocks() {
    let setup = setup();
    backup(&setup);
    wait_same(&setup.nas_dir, &setup.source);
    let path = setup.source.join("big.bin");
    let mut data = std::fs::read(&path).expect("read");
    data[2 * 128 * 1024 + 3] ^= 0x5A;
    std::thread::sleep(Duration::from_millis(50));
    std::fs::write(&path, data).expect("write");
    let again = backup(&setup);
    wait_same(&setup.nas_dir, &setup.source);
    assert!(
        again.bytes_transferred <= 2 * 128 * 1024,
        "sent {} bytes for one changed block",
        again.bytes_transferred
    );
}

#[test]
#[ignore = "needs a Syncthing binary: set FADES_BEP_SYNCTHING"]
fn a_wrong_device_id_is_refused() {
    let setup = setup();
    let mut config = config(&setup, &setup.source, Mode::Backup);
    config.nas_device_id = Identity::generate().expect("identity").device_id();
    config.tuning.max_attempts = 1;
    match fades_bep::run_backup(&config, &CancelToken::new(), &mut |_| {}) {
        Err(Error::WrongDevice { .. }) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(read_tree(&setup.nas_dir), Vec::<(String, Vec<u8>)>::new());
}
