//! A headless Fades Sync device for by-hand tests between real machines: a
//! synthetic library (SQLite file of its own), the sync engine with the
//! `fades-library` and `fades-catalog` folders, and a round every few
//! seconds (export, publish, wait, import). Never run by the tests; it
//! listens and, with `--discovery` or `--relay`, contacts the public
//! discovery servers or relays. No audio file travels: the audio folders
//! are planned by the app.
//!
//! ```text
//! lib_peer --home DIR --name NAME [--port N|none] [--peer ID[=ADDR,..]]...
//!          [--take ID=whole|LIST,LIST] [--seed N] [--round-s N]
//!          [--discovery] [--relay] [--confirm]
//! ```
//!
//! Commands, one per line, in `DIR/cmd` (read and removed each second):
//! `add UID TITLE`, `title UID TITLE`, `rate UID N`, `delete UID`,
//! `playlist NAME UID..`. The node stops cleanly when `DIR/stop` appears.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fades_bep::engine::{EngineConfig, SyncEngine};
use fades_bep::folder::FolderConfig;
use fades_bep::state::FileState;
use fades_bep::{
    CancelToken, ConnectionHandler, DeviceId, DiscoveryConfig, Identity, Node, NodeConfig,
    NodeEvent, Peer, RelayConfig,
};
use fades_library::{Library, NodeKind};
use fades_syncdata::scope::{Catalog, Parts, Scope};
use fades_syncdata::scope_file::{Local, Takes};
use fades_syncdata::{
    EngineTransport, FOLDER_CATALOG, FOLDER_LIBRARY, ImportOutcome, PolicyResolver, RunOptions,
    ScopeSource, SyncConfig, SyncData, scope_db, scope_file, shard, snapshot,
};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
enum Want {
    Whole,
    Lists(Vec<String>),
}

#[derive(Debug, Default)]
struct Args {
    home: PathBuf,
    name: String,
    port: Option<u16>,
    peers: Vec<Peer>,
    takes: Vec<(DeviceId, Want)>,
    seed: usize,
    round: Duration,
    discovery: bool,
    relay: bool,
    confirm: bool,
}

fn stamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", now.as_secs(), now.subsec_millis())
}

fn say(what: &str, text: &str) {
    println!("{} {what} {text}", stamp());
}

fn fail(text: &str) -> ! {
    eprintln!("lib_peer: {text}");
    std::process::exit(2);
}

fn device(text: &str) -> DeviceId {
    text.parse()
        .unwrap_or_else(|e| fail(&format!("bad device ID {text}: {e}")))
}

fn parse_args() -> Args {
    let mut args = Args {
        port: Some(0),
        round: Duration::from_secs(10),
        ..Args::default()
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .unwrap_or_else(|| fail(&format!("{flag} needs a value")))
        };
        match flag.as_str() {
            "--home" => args.home = PathBuf::from(value()),
            "--name" => args.name = value(),
            "--port" => {
                let v = value();
                args.port = (v != "none").then(|| v.parse().unwrap_or_else(|_| fail(&v)));
            }
            "--peer" => {
                let v = value();
                let (id, addrs) = v.split_once('=').unwrap_or((&v, ""));
                let id = device(id);
                let list: Vec<String> = addrs
                    .split(',')
                    .filter(|a| !a.is_empty())
                    .map(str::to_owned)
                    .collect();
                let peer = Peer::new(id, id.short_text());
                args.peers.push(if list.is_empty() {
                    peer
                } else {
                    peer.with_addresses(list)
                });
            }
            "--take" => {
                let v = value();
                let (id, what) = v.split_once('=').unwrap_or_else(|| fail(&v));
                let want = if what == "whole" {
                    Want::Whole
                } else {
                    Want::Lists(what.split(',').map(str::to_owned).collect())
                };
                args.takes.push((device(id), want));
            }
            "--seed" => {
                let v = value();
                args.seed = v.parse().unwrap_or_else(|_| fail(&v));
            }
            "--round-s" => {
                let v = value();
                args.round = Duration::from_secs(v.parse().unwrap_or_else(|_| fail(&v)));
            }
            "--discovery" => args.discovery = true,
            "--relay" => args.relay = true,
            "--confirm" => args.confirm = true,
            other => fail(&format!("unknown flag {other}")),
        }
    }
    if args.home.as_os_str().is_empty() || args.name.is_empty() {
        fail("--home and --name are required");
    }
    args
}

/// The catalog from the library's own lists, and what this device takes
/// from each peer: everything, or the lists named, looked up by name in
/// the catalog that peer published.
#[derive(Debug)]
struct HeadlessScope {
    library_root: PathBuf,
    takes: Vec<(DeviceId, Want)>,
}

impl ScopeSource for HeadlessScope {
    fn catalog(&self, lib: &mut Library) -> Result<(Catalog, BTreeMap<String, u64>), String> {
        let catalog = scope_db::catalog(lib).map_err(|e| e.to_string())?;
        Ok((catalog, BTreeMap::new()))
    }

    fn takes(&self) -> Takes {
        let mut takes = Takes::new();
        for (peer, want) in &self.takes {
            let scope = match want {
                Want::Whole => Scope::Whole,
                Want::Lists(names) => {
                    let dir = shard::device_dir(&peer.to_string());
                    let theirs = scope_file::read(&self.library_root, &dir).ok().flatten();
                    let playlists: BTreeSet<String> = theirs
                        .iter()
                        .flat_map(|p| p.catalog.lists.values())
                        .filter(|l| names.contains(&l.name))
                        .map(|l| l.key.clone())
                        .collect();
                    Scope::Parts(Parts {
                        playlists,
                        ..Parts::default()
                    })
                }
            };
            takes.insert(
                peer.to_string(),
                Local {
                    scope,
                    no_audio: true,
                    ..Local::default()
                },
            );
        }
        takes
    }
}

fn sql(lib: &mut Library, text: &str, args: &[&dyn rusqlite::ToSql]) -> Result<usize, String> {
    lib.sync_connection()
        .execute(text, args)
        .map_err(|e| e.to_string())
}

fn track_id(lib: &mut Library, uid: &str) -> Option<i64> {
    lib.track_by_uid(uid).ok().flatten()
}

fn seed(lib: &mut Library, name: &str, count: usize) -> Result<(), String> {
    let have: i64 = lib
        .sync_connection()
        .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if have > 0 || count == 0 {
        return Ok(());
    }
    let mut ids = Vec::new();
    for n in 0..count {
        let uid = format!("{name}{n:04}");
        let path = format!("/synthetic/{name}/{uid}.wav");
        let title = format!("Synthetic {name} {n}");
        sql(
            lib,
            "INSERT INTO tracks (path, title, uid) VALUES (?1, ?2, ?3)",
            &[&path, &title, &uid],
        )?;
        ids.push(lib.sync_connection().last_insert_rowid());
    }
    let half = ids.len() / 2;
    for (list, part) in [("Warmup", &ids[..half]), ("Peak", &ids[half..])] {
        let node = lib
            .create_node(None, NodeKind::Playlist, &format!("{name} {list}"), None)
            .map_err(|e| e.to_string())?;
        lib.add_to_playlist(node, part).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn command(lib: &mut Library, line: &str) -> Result<(), String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    match words.as_slice() {
        ["add", uid, title @ ..] => {
            let path = format!("/synthetic/added/{uid}.wav");
            sql(
                lib,
                "INSERT INTO tracks (path, title, uid) VALUES (?1, ?2, ?3)",
                &[&path, &title.join(" "), uid],
            )
            .map(|_| ())
        }
        ["title", uid, title @ ..] => sql(
            lib,
            "UPDATE tracks SET title = ?2 WHERE uid = ?1",
            &[uid, &title.join(" ")],
        )
        .map(|_| ()),
        ["rate", uid, n] => {
            let id = track_id(lib, uid).ok_or("no such track")?;
            let rating: u8 = n.parse().map_err(|_| "bad rating")?;
            lib.set_rating(id, rating).map_err(|e| e.to_string())
        }
        ["delete", uid] => sql(lib, "DELETE FROM tracks WHERE uid = ?1", &[uid]).map(|_| ()),
        ["playlist", name, uids @ ..] => {
            let ids: Vec<i64> = uids.iter().filter_map(|u| track_id(lib, u)).collect();
            let node = lib
                .create_node(None, NodeKind::Playlist, name, None)
                .map_err(|e| e.to_string())?;
            lib.add_to_playlist(node, &ids).map_err(|e| e.to_string())
        }
        _ => Err(format!("unknown command: {line}")),
    }
}

fn run_commands(home: &Path, library: &Mutex<Library>) {
    let path = home.join("cmd");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let Ok(mut lib) = library.lock() else { return };
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match command(&mut lib, line) {
            Ok(()) => say("CMD", line),
            Err(e) => say("CMD-FAILED", &format!("{line}: {e}")),
        }
    }
}

fn print_state(library: &Mutex<Library>) {
    let Ok(mut lib) = library.lock() else { return };
    let text = snapshot::snapshot(&mut lib).unwrap_or_else(|e| format!("error {e}"));
    let hash = Sha256::digest(text.as_bytes());
    let short = hash[..6].iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    });
    let mut count = |q: &str| -> i64 {
        lib.sync_connection()
            .query_row(q, [], |r| r.get(0))
            .unwrap_or(-1)
    };
    let tracks = count("SELECT COUNT(*) FROM tracks");
    let lists = count("SELECT COUNT(*) FROM nodes");
    let entries = count("SELECT COUNT(*) FROM playlist_entries");
    say(
        "STATE",
        &format!("hash={short} tracks={tracks} lists={lists} entries={entries}"),
    );
}

struct Device {
    data: Arc<SyncData>,
    library: Arc<Mutex<Library>>,
    node: Node,
    engine: Arc<SyncEngine>,
}

fn start(args: &Args) -> Device {
    let identity = Identity::load_or_create(&args.home.join("identity"))
        .unwrap_or_else(|e| fail(&format!("identity: {e}")));
    let me = identity.device_id();
    say("DEVICE", &me.to_string());
    let sync_dir = args.home.join("sync");
    let (library_root, catalog_root) = (sync_dir.join("library"), sync_dir.join("catalog"));
    let mut lib = Library::open(args.home.join("library.sqlite"))
        .unwrap_or_else(|e| fail(&format!("library: {e}")));
    fades_syncdata::db::install(lib.sync_connection())
        .unwrap_or_else(|e| fail(&format!("journal: {e}")));
    seed(&mut lib, &args.name, args.seed).unwrap_or_else(|e| fail(&format!("seed: {e}")));
    let library = Arc::new(Mutex::new(lib));
    let cfg = EngineConfig::new(args.name.clone()).on_event(|e| say("SYNC", &e.message()));
    let store = Arc::new(FileState::new(args.home.join("state")));
    let engine = SyncEngine::new(me, store, Arc::new(PolicyResolver), cfg);
    for (id, path) in [
        (FOLDER_LIBRARY, &library_root),
        (FOLDER_CATALOG, &catalog_root),
    ] {
        let _ = std::fs::create_dir_all(path);
        engine
            .add_folder(FolderConfig::new(id, path))
            .unwrap_or_else(|e| fail(&format!("folder {id}: {e}")));
    }
    let mut node_cfg = NodeConfig::lan_only(identity, args.name.clone(), args.peers.clone());
    node_cfg.listen_port = args.port;
    if args.discovery {
        node_cfg.discovery = Some(DiscoveryConfig::public());
    }
    if args.relay {
        node_cfg.relay = Some(RelayConfig::public());
    }
    let node = Node::start(node_cfg, Arc::clone(&engine) as Arc<dyn ConnectionHandler>)
        .unwrap_or_else(|e| fail(&format!("node: {e}")));
    let peers: Vec<DeviceId> = args.peers.iter().map(|p| p.device_id).collect();
    let config = SyncConfig {
        device: me.to_string(),
        device_name: args.name.clone(),
        library_root: library_root.clone(),
        settings_root: sync_dir.join("settings"),
        backup_dir: args.home.join("backups"),
        switches: fades_syncdata::Switches::default(),
        before: fades_syncdata::Switches::default(),
        library: true,
        wait: Duration::from_secs(20),
        identify: false,
        scope: Some(Arc::new(HeadlessScope {
            library_root,
            takes: args.takes.clone(),
        })),
        catalog_root: Some(catalog_root),
        shares: fades_syncdata::coordinator::Shares::default(),
    };
    let transport = Arc::new(EngineTransport::new(Arc::clone(&engine), peers));
    let data = Arc::new(SyncData::new(config, Arc::clone(&library), transport, None));
    Device {
        data,
        library,
        node,
        engine,
    }
}

fn round(dev: &Device, confirm: bool) {
    let started = Instant::now();
    let options = RunOptions { confirmed: confirm };
    match dev.data.run_once(options, &CancelToken::new(), &|_| {}) {
        Ok(summary) => {
            let import = match &summary.import {
                Some(ImportOutcome::Applied(r)) => format!("applied {r:?}"),
                Some(ImportOutcome::NeedsConfirm(p)) => format!("NEEDS-CONFIRM {p:?}"),
                None => "none".into(),
            };
            say(
                "ROUND",
                &format!(
                    "{} ms waits={:?} import={import}",
                    started.elapsed().as_millis(),
                    summary.waits
                ),
            );
        }
        Err(e) => say("ROUND-FAILED", &e.to_string()),
    }
    print_state(&dev.library);
}

fn main() {
    let args = parse_args();
    if let Err(e) = std::fs::create_dir_all(&args.home) {
        fail(&format!("cannot create {}: {e}", args.home.display()));
    }
    let stop = args.home.join("stop");
    let _ = std::fs::remove_file(&stop);
    let dev = start(&args);
    print_state(&dev.library);
    let mut last = Instant::now();
    while !stop.exists() {
        if let Ok(event) = dev.node.events().recv_timeout(Duration::from_millis(500))
            && !matches!(
                event,
                NodeEvent::DiscoveryAnnounced { .. } | NodeEvent::LookedUp { .. }
            )
        {
            say("NODE", &event.message());
        }
        run_commands(&args.home, &dev.library);
        if last.elapsed() >= args.round {
            round(&dev, args.confirm);
            last = Instant::now();
        }
    }
    say("STOP", "stop file found");
    dev.node.stop();
    dev.engine.stop();
    say("STOPPED", "");
}
