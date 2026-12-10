//! A headless sync node for by-hand tests between real machines: one
//! `Node` with a `SyncEngine`, a throwaway or kept identity, the folders and
//! peers given on the command line, and every event printed as one line.
//! Never run by the tests; it listens and, with `--discovery` or `--relay`,
//! contacts the public discovery servers or relays.
//!
//! ```text
//! sync_peer --home DIR --name NAME [--port N|none] [--peer ID[=ADDR,ADDR]]...
//!           [--folder ID=PATH[=sendreceive|sendonly|receiveonly]]...
//!           [--discovery] [--relay] [--accept-pending] [--compress]
//!           [--rescan-ms N] [--status-s N]
//! ```
//!
//! `DIR/identity` is created once (the key is never printed), `DIR/state`
//! holds the engine's index. The node stops cleanly when `DIR/stop` appears.
//! Port mapping, broadcast discovery and mDNS stay off.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fades_bep::engine::{ConflictCopyResolver, EngineConfig, SyncEngine};
use fades_bep::folder::FolderConfig;
use fades_bep::proto::FolderType;
use fades_bep::state::FileState;
use fades_bep::{
    ConnectionHandler, DeviceId, DiscoveryConfig, Identity, Node, NodeConfig, NodeEvent, Peer,
    RelayConfig,
};

#[derive(Default)]
struct Args {
    home: PathBuf,
    name: String,
    port: Option<u16>,
    peers: Vec<Peer>,
    folders: Vec<FolderConfig>,
    discovery: Option<DiscoveryConfig>,
    relay: Option<RelayConfig>,
    accept_pending: bool,
    compress: bool,
    rescan: Duration,
    status_every: Duration,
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
    eprintln!("sync_peer: {text}");
    std::process::exit(2);
}

fn parse_peer(text: &str) -> Peer {
    let (id, addresses) = text.split_once('=').unwrap_or((text, ""));
    let device: DeviceId = id
        .parse()
        .unwrap_or_else(|e| fail(&format!("bad device ID {id}: {e}")));
    let list: Vec<String> = addresses
        .split(',')
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect();
    let peer = Peer::new(device, device.short_text());
    if list.is_empty() {
        peer
    } else {
        peer.with_addresses(list)
    }
}

fn parse_folder(text: &str) -> FolderConfig {
    let mut parts = text.splitn(3, '=');
    let (Some(id), Some(path)) = (parts.next(), parts.next()) else {
        fail(&format!("bad folder {text}: use ID=PATH[=kind]"))
    };
    let kind = match parts.next().unwrap_or("sendreceive") {
        "sendreceive" => FolderType::SendReceive,
        "sendonly" => FolderType::SendOnly,
        "receiveonly" => FolderType::ReceiveOnly,
        other => fail(&format!("unknown folder kind {other}")),
    };
    FolderConfig::new(id, path).with_kind(kind)
}

fn parse_args() -> Args {
    let mut args = Args {
        port: Some(0),
        rescan: Duration::from_secs(2),
        status_every: Duration::from_secs(10),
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
                args.port = (v != "none")
                    .then(|| v.parse().unwrap_or_else(|_| fail(&format!("bad port {v}"))));
            }
            "--peer" => args.peers.push(parse_peer(&value())),
            "--folder" => args.folders.push(parse_folder(&value())),
            "--rescan-ms" => {
                let v = value();
                args.rescan = Duration::from_millis(v.parse().unwrap_or_else(|_| fail(&v)));
            }
            "--status-s" => {
                let v = value();
                args.status_every = Duration::from_secs(v.parse().unwrap_or_else(|_| fail(&v)));
            }
            "--discovery" => args.discovery = Some(DiscoveryConfig::public()),
            "--relay" => args.relay = Some(RelayConfig::public()),
            "--accept-pending" => args.accept_pending = true,
            "--compress" => args.compress = true,
            other => fail(&format!("unknown flag {other}")),
        }
    }
    if args.home.as_os_str().is_empty() || args.name.is_empty() {
        fail("--home and --name are required");
    }
    args
}

fn node_config(args: &Args, identity: Identity) -> NodeConfig {
    let mut config = NodeConfig::lan_only(identity, args.name.clone(), args.peers.clone());
    config.listen_port = args.port;
    config.discoverable = true;
    config.discovery.clone_from(&args.discovery);
    config.relay.clone_from(&args.relay);
    config
}

fn start_engine(args: &Args, me: DeviceId) -> Arc<SyncEngine> {
    let mut cfg = EngineConfig::new(args.name.clone())
        .on_event(|e| say("SYNC", &format!("{e:?} | {}", e.message())));
    cfg.rescan_interval = args.rescan;
    cfg.compress_data = args.compress;
    let store = Arc::new(FileState::new(args.home.join("state")));
    let engine = SyncEngine::new(me, store, Arc::new(ConflictCopyResolver), cfg);
    for folder in &args.folders {
        if let Err(e) = std::fs::create_dir_all(&folder.path) {
            fail(&format!("cannot create {}: {e}", folder.path.display()));
        }
        if let Err(e) = engine.add_folder(folder.clone()) {
            fail(&format!("folder {}: {e}", folder.id));
        }
    }
    engine
}

fn print_status(node: &Node, engine: &SyncEngine, folders: &[FolderConfig]) {
    let peers: Vec<String> = node
        .connected_peers()
        .iter()
        .map(DeviceId::short_text)
        .collect();
    for folder in folders {
        if let Some(s) = engine.status(&folder.id) {
            say(
                "STATUS",
                &format!(
                    "folder={} files={} bytes={} dirs={} seq={} connected={peers:?}",
                    s.id, s.files, s.bytes, s.directories, s.max_sequence
                ),
            );
        }
    }
}

fn handle_event(node: &Node, event: &NodeEvent, accept: bool) {
    say("NODE", &format!("{event:?} | {}", event.message()));
    if let NodeEvent::PendingDevice { device, name, .. } = event
        && accept
    {
        let label = if name.is_empty() {
            device.short_text()
        } else {
            name.clone()
        };
        match node.add_peer(Peer::new(*device, label)) {
            Ok(()) => say("ACCEPT", &device.to_string()),
            Err(e) => say("ACCEPT-FAILED", &e.to_string()),
        }
    }
}

fn run(args: &Args, stop_file: &Path) {
    let _ = std::fs::remove_file(stop_file);
    let identity = Identity::load_or_create(&args.home.join("identity"))
        .unwrap_or_else(|e| fail(&format!("identity: {e}")));
    let me = identity.device_id();
    say("DEVICE", &me.to_string());
    let engine = start_engine(args, me);
    let node = Node::start(
        node_config(args, identity),
        Arc::clone(&engine) as Arc<dyn ConnectionHandler>,
    )
    .unwrap_or_else(|e| fail(&format!("node: {e}")));
    say("LISTEN", &format!("{:?}", node.listen_port()));
    let mut last_status = Instant::now();
    while !stop_file.exists() {
        if let Ok(event) = node.events().recv_timeout(Duration::from_millis(200)) {
            handle_event(&node, &event, args.accept_pending);
        }
        if last_status.elapsed() >= args.status_every {
            print_status(&node, &engine, &args.folders);
            last_status = Instant::now();
        }
    }
    say("STOP", "stop file found");
    node.stop();
    engine.stop();
    say("STOPPED", "");
}

fn main() {
    let args = parse_args();
    if let Err(e) = std::fs::create_dir_all(&args.home) {
        fail(&format!("cannot create {}: {e}", args.home.display()));
    }
    run(&args, &args.home.join("stop"));
}
