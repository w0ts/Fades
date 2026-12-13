//! A sync node: it listens for the user's other devices, dials the ones in
//! its peer table (by typed address, discovery or relay, when those are
//! switched on), keeps one connection per peer, and hands each connection to
//! a [`ConnectionHandler`] after the greeting and the cluster configuration
//! have been exchanged. What travels over the connection (indexes, files)
//! is the handler's business.
//!
//! No async runtime: a few long-lived threads (listener, one dialer per
//! peer, discovery, relay) and one thread per live connection, all stopped
//! by one [`CancelToken`].

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::config::{CancelToken, DEFAULT_PORT, Tuning};
use crate::device_id::DeviceId;
use crate::discovery::{DiscoveryConfig, DiscoveryTransport};
use crate::frame::Message;
use crate::identity::Identity;
use crate::link::Link;
use crate::local_discovery::LocalDiscoveryConfig;
use crate::mdns::MdnsConfig;
use crate::nat::NatConfig;
use crate::peers::Peer;
use crate::proto::{self, FolderType};
use crate::relay::{RelayConfig, RelayTransport};
use crate::{Error, Result};

/// The shortest gap between two wakes of a dialer by sightings of the same
/// offline device.
const RESIGHT_WAKE: Duration = Duration::from_secs(3);

/// A folder offered to peers in the cluster configuration. A handler that
/// builds its own cluster configuration (see
/// [`ConnectionHandler::folders_for`]) does not need this list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedFolder {
    pub id: String,
    pub label: String,
    pub kind: FolderType,
    /// Our index ID and highest sequence for this folder (0 when unknown).
    pub index_id: u64,
    pub max_sequence: i64,
    /// The peers this folder is offered to; empty means every peer.
    pub devices: Vec<DeviceId>,
}

impl SharedFolder {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: FolderType::SendReceive,
            index_id: 0,
            max_sequence: 0,
            devices: Vec::new(),
        }
    }

    pub(crate) fn offered_to(&self, peer: DeviceId) -> bool {
        self.devices.is_empty() || self.devices.contains(&peer)
    }
}

/// Everything a node needs. `NodeConfig::new` turns on what Fades Sync
/// needs over the internet: global discovery, relays (public pool), NAT port
/// mapping, mDNS, and (not on iOS) local discovery by broadcast. All of it
/// acts only while the peer table is not empty or `discoverable` is set:
/// **a node with no peers that is not discoverable contacts nothing**. Each
/// switch is an `Option`; set it to `None` to turn it off, or use
/// [`NodeConfig::lan_only`] to start with everything off.
#[derive(Debug, Clone)]
pub struct NodeConfig {
    pub identity: Identity,
    /// The name this device shows to its peers.
    pub device_name: String,
    pub peers: Vec<Peer>,
    /// TCP port to listen on (`Some(0)` lets the system pick, see
    /// [`Node::listen_port`]); `None` does not listen at all.
    pub listen_port: Option<u16>,
    /// Listen on IPv6 as well (one dual-stack socket); falls back to IPv4
    /// only when the system has no IPv6.
    pub ipv6: bool,
    pub folders: Vec<SharedFolder>,
    /// Announce this device to global discovery servers and look peers up.
    pub discovery: Option<DiscoveryConfig>,
    /// Reach and be reached through relays.
    pub relay: Option<RelayConfig>,
    /// Ask the router (PCP, NAT-PMP, `UPnP`) to forward the listen port.
    pub nat: Option<NatConfig>,
    /// UDP 21027 broadcast/multicast, compatible with the other program.
    /// Never started on iOS.
    pub local_discovery: Option<LocalDiscoveryConfig>,
    /// mDNS / DNS-SD (`_fades-bep._tcp`), all platforms.
    pub mdns: Option<MdnsConfig>,
    /// Run the switched-on features (announce, relay, port mapping, local
    /// announcements) even with an empty peer table, so that another device
    /// can find this one and ask to connect ([`NodeEvent::PendingDevice`]).
    /// Off by default: then nothing runs until the first peer is added.
    pub discoverable: bool,
    pub tuning: Tuning,
}

impl NodeConfig {
    pub fn new(identity: Identity, device_name: impl Into<String>, peers: Vec<Peer>) -> Self {
        Self {
            discovery: Some(DiscoveryConfig::public()),
            relay: Some(RelayConfig::public()),
            nat: Some(NatConfig::default()),
            local_discovery: crate::local_discovery::available()
                .then(LocalDiscoveryConfig::default),
            mdns: Some(MdnsConfig::default()),
            ..Self::lan_only(identity, device_name, peers)
        }
    }

    /// Like [`NodeConfig::new`] with everything that reaches beyond the
    /// typed peer addresses switched off.
    pub fn lan_only(identity: Identity, device_name: impl Into<String>, peers: Vec<Peer>) -> Self {
        Self {
            identity,
            device_name: device_name.into(),
            peers,
            listen_port: Some(DEFAULT_PORT),
            ipv6: true,
            folders: Vec::new(),
            discovery: None,
            relay: None,
            nat: None,
            local_discovery: None,
            mdns: None,
            discoverable: false,
            tuning: Tuning::default(),
        }
    }
}

/// How a connection came about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Direct { addr: String, incoming: bool },
    Relay { relay: String, incoming: bool },
}

/// What a node reports, in plain words through [`NodeEvent::message`].
#[derive(Debug, Clone, PartialEq)]
pub enum NodeEvent {
    Listening {
        port: u16,
    },
    Dialing {
        peer: DeviceId,
        addr: String,
    },
    DialFailed {
        peer: DeviceId,
        reason: String,
        retry_in_secs: u64,
    },
    Connected {
        peer: DeviceId,
        name: String,
        route: Route,
    },
    Disconnected {
        peer: DeviceId,
        reason: String,
    },
    /// A device greeted us, saying how it lists this one (the application's
    /// word; empty: it says nothing). Sent before `Connected`, and before
    /// `PendingDevice` for a device outside the peer table.
    Greeted {
        peer: DeviceId,
        role: String,
    },
    /// A device that is not in the peer table connected and greeted us. The
    /// connection was closed after the greeting: it got a greeting without
    /// our device name, and nothing else. Adding it to the peer table (for
    /// example after asking the person) lets its next attempt in.
    PendingDevice {
        device: DeviceId,
        /// The name it gave itself in its greeting (empty when it sent none
        /// or the greeting failed).
        name: String,
        /// Where it connected from (`ip:port`, or the relay's URL).
        address: String,
    },
    /// What one discovery server answered when asked for a peer.
    LookedUp {
        peer: DeviceId,
        server: String,
        /// Empty: the server does not know the device.
        addresses: Vec<String>,
    },
    DiscoveryAnnounced {
        server: String,
        addresses: Vec<String>,
    },
    DiscoveryFailed {
        server: String,
        reason: String,
    },
    RelayJoined {
        relay: String,
    },
    RelayLost {
        reason: String,
    },
    /// The router forwards our port (`address` is the public address when known).
    PortMapped {
        protocol: String,
        address: String,
    },
    PortMapFailed {
        reason: String,
    },
    /// A device of the peer table was found on the local network.
    FoundLocally {
        peer: DeviceId,
        how: String,
        addresses: Vec<String>,
    },
    /// The system refuses (`denied`) or again allows this app the local
    /// network for a way of finding devices (`how`, as in `FoundLocally`).
    LocalAccess {
        how: String,
        denied: bool,
    },
    /// A direct connection replaced a relayed one.
    Upgraded {
        peer: DeviceId,
    },
    Error(String),
}

impl NodeEvent {
    pub fn message(&self) -> String {
        match self {
            Self::Listening { port } => format!("Listening on port {port}"),
            Self::Dialing { peer, addr } => {
                format!("Connecting to {} at {addr}", peer.short_text())
            }
            Self::DialFailed {
                peer,
                reason,
                retry_in_secs,
            } => format!(
                "Could not reach {}: {reason}; trying again in {retry_in_secs} s",
                peer.short_text()
            ),
            Self::Connected { name, route, .. } => match route {
                Route::Direct { .. } => format!("Connected to {name}"),
                Route::Relay { .. } => format!("Connected to {name} through a relay"),
            },
            Self::Disconnected { peer, reason } => {
                format!("Disconnected from {}: {reason}", peer.short_text())
            }
            Self::PendingDevice { device, name, .. } if name.is_empty() => {
                format!("Device {} wants to connect", device.short_text())
            }
            Self::PendingDevice { device, name, .. } => {
                format!("Device {name} ({}) wants to connect", device.short_text())
            }
            Self::LookedUp {
                peer,
                server,
                addresses,
            } if addresses.is_empty() => {
                format!("{server} does not know {}", peer.short_text())
            }
            Self::LookedUp {
                peer,
                server,
                addresses,
            } => format!(
                "{server} knows {} address(es) of {}",
                addresses.len(),
                peer.short_text()
            ),
            Self::DiscoveryAnnounced { server, .. } => format!("Announced this device to {server}"),
            Self::DiscoveryFailed { server, reason } => {
                format!("Discovery server {server}: {reason}")
            }
            Self::RelayJoined { relay } => format!("Reachable through relay {relay}"),
            Self::RelayLost { reason } => format!("Lost the relay: {reason}"),
            Self::PortMapped { protocol, address } => {
                format!("The router forwards our port ({protocol}): {address}")
            }
            Self::PortMapFailed { reason } => format!("No port forwarding: {reason}"),
            Self::FoundLocally { peer, how, .. } => {
                format!("Found {} on the local network ({how})", peer.short_text())
            }
            Self::LocalAccess { how, denied: true } => {
                format!("Local network access is off for this app ({how})")
            }
            Self::LocalAccess { how, denied: false } => {
                format!("Local network access is allowed ({how})")
            }
            Self::Greeted { peer, role } if role.is_empty() => {
                format!("{} greeted this device", peer.short_text())
            }
            Self::Greeted { peer, role } => {
                format!("{} lists this device as: {role}", peer.short_text())
            }
            Self::Upgraded { peer } => format!(
                "Connection to {} moved from a relay to a direct path",
                peer.short_text()
            ),
            Self::Error(text) => format!("Error: {text}"),
        }
    }
}

/// One live connection, after the greeting and the cluster configuration.
/// Handed to [`ConnectionHandler::handle`] on the connection's own thread.
pub struct PeerConnection {
    pub(crate) link: Link,
    pub(crate) peer: Peer,
    pub(crate) route: Route,
    pub(crate) remote_name: String,
    pub(crate) remote: proto::ClusterConfig,
    pub(crate) cancel: CancelToken,
    /// The node this connection belongs to; `None` for a one-shot run.
    pub(crate) shared: Option<Arc<Shared>>,
    pub(crate) seen_generation: u64,
}

impl fmt::Debug for PeerConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerConnection")
            .field("peer", &self.peer.device_id)
            .field("route", &self.route)
            .finish_non_exhaustive()
    }
}

impl PeerConnection {
    pub fn peer(&self) -> &Peer {
        &self.peer
    }

    pub fn route(&self) -> &Route {
        &self.route
    }

    /// The name the peer gave itself in its greeting.
    pub fn remote_name(&self) -> &str {
        &self.remote_name
    }

    /// The peer's cluster configuration: the folders it offers, with its
    /// index ID and highest sequence for each.
    pub fn remote_cluster_config(&self) -> &proto::ClusterConfig {
        &self.remote
    }

    /// True once the node is stopping or this connection was replaced.
    pub fn is_stopping(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn send(&mut self, message: &Message) -> Result<()> {
        self.link.send(message)
    }

    /// Sends our cluster configuration again when the folders changed since
    /// the last one (the node, or the handler, bumps a generation counter).
    pub(crate) fn refresh_cluster_config(&mut self) -> Result<()> {
        let Some(shared) = self.shared.clone() else {
            return Ok(());
        };
        let generation = shared.effective_generation();
        if generation != self.seen_generation {
            self.seen_generation = generation;
            let cc = crate::node_conn::cluster_config(&shared, &self.peer);
            self.link.send(&Message::ClusterConfig(cc))?;
        }
        Ok(())
    }

    /// The next message, or `None` when `wait` passes with nothing. Pings
    /// are sent and the silence timeout is enforced here. A `Close` from the
    /// peer, a stop, and a dead connection all come back as errors.
    pub fn recv(&mut self, wait: Duration) -> Result<Option<Message>> {
        self.refresh_cluster_config()?;
        match self.link.recv(wait)? {
            Some(Message::Close(c)) => Err(Error::Closed(crate::session::close_reason(&c))),
            other => Ok(other),
        }
    }
}

/// What a node does with a live connection. Runs on its own thread; return
/// when done (the connection is then closed politely). Errors are reported
/// as `Disconnected` and the node reconnects.
pub trait ConnectionHandler: Send + Sync + fmt::Debug {
    fn handle(&self, connection: &mut PeerConnection) -> Result<()>;

    /// The folders to announce to `peer`, as the handler wants them
    /// (with the right index IDs and sequences). `None` means: use the
    /// node's own [`SharedFolder`] list.
    fn folders_for(&self, _peer: DeviceId) -> Option<Vec<proto::Folder>> {
        None
    }

    /// Changes whenever the handler's folders changed; live connections then
    /// send a new cluster configuration.
    fn generation(&self) -> u64 {
        0
    }
}

/// Keeps the connection open and ignores what arrives: a node that only
/// shows who is connected.
#[derive(Debug, Default)]
pub struct IdleHandler;

impl ConnectionHandler for IdleHandler {
    fn handle(&self, connection: &mut PeerConnection) -> Result<()> {
        loop {
            connection.recv(Duration::from_millis(200))?;
        }
    }
}

pub(crate) struct Active {
    pub id: u64,
    pub by_us: bool,
    pub relayed: bool,
    pub cancel: CancelToken,
}

/// State shared by all threads of a node.
pub(crate) struct Shared {
    pub identity: Identity,
    pub device_name: String,
    pub peers: Mutex<Vec<Peer>>,
    pub folders: Mutex<Vec<SharedFolder>>,
    pub generation: AtomicU64,
    pub tuning: Tuning,
    pub ipv6: bool,
    pub discovery: Option<DiscoveryConfig>,
    pub discovery_transport: Option<Arc<dyn DiscoveryTransport>>,
    pub relay: Option<RelayConfig>,
    pub relay_transport: Option<Arc<dyn RelayTransport>>,
    pub nat: Option<NatConfig>,
    pub local_discovery: Option<LocalDiscoveryConfig>,
    pub mdns: Option<MdnsConfig>,
    pub discoverable: bool,
    pub handler: Arc<dyn ConnectionHandler>,
    pub cancel: CancelToken,
    pub events: Sender<NodeEvent>,
    pub registry: Mutex<HashMap<DeviceId, Active>>,
    pub next_id: AtomicU64,
    pub relay_url: Mutex<Option<String>>,
    pub listen_port: Mutex<Option<u16>>,
    /// The public address the router gave us, when it did.
    pub mapped: Mutex<Option<std::net::SocketAddr>>,
    /// Addresses found on the local network, with their expiry.
    pub hints: Mutex<HashMap<DeviceId, Vec<(String, Instant)>>>,
    /// Bumped whenever hints arrive: sleeping dialers look again at once.
    pub hint_epoch: AtomicU64,
    /// When a sighting of an offline device last woke its dialer.
    pub last_wake: Mutex<HashMap<DeviceId, Instant>>,
    pub dialers: Mutex<HashSet<DeviceId>>,
    pub pending: AtomicUsize,
    pub threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Shared {
    pub fn emit(&self, event: NodeEvent) {
        // The receiver is gone when the owner dropped it: nothing to tell.
        let _ = self.events.send(event);
    }

    pub fn peer(&self, id: DeviceId) -> Option<Peer> {
        self.peers
            .lock()
            .ok()?
            .iter()
            .find(|p| p.device_id == id)
            .cloned()
    }

    pub fn peer_list(&self) -> Vec<Peer> {
        self.peers.lock().map_or_else(|_| Vec::new(), |p| p.clone())
    }

    /// True while the peer table is not empty.
    pub fn has_peers(&self) -> bool {
        self.peers.lock().is_ok_and(|p| !p.is_empty())
    }

    /// True while the node is discoverable or has peers. Everything that
    /// reaches the network beyond a typed address waits for this.
    pub fn reaching_out(&self) -> bool {
        self.discoverable || self.has_peers()
    }

    pub fn folder_list(&self) -> Vec<SharedFolder> {
        self.folders
            .lock()
            .map_or_else(|_| Vec::new(), |f| f.clone())
    }

    pub fn bump_generation(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn effective_generation(&self) -> u64 {
        self.generation
            .load(Ordering::SeqCst)
            .wrapping_add(self.handler.generation())
    }

    pub fn stopping(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Records addresses heard on the local network. Only devices that are
    /// in the peer table are accepted: a device that advertises itself is
    /// never admitted because of it.
    pub fn add_hints(&self, device: DeviceId, addresses: &[String], ttl: Duration, how: &str) {
        if addresses.is_empty() || self.peer(device).is_none() {
            return;
        }
        let expires = Instant::now() + ttl;
        let fresh = if let Ok(mut hints) = self.hints.lock() {
            let list = hints.entry(device).or_default();
            list.retain(|(_, until)| *until > Instant::now());
            let mut fresh = false;
            for a in addresses {
                if let Some(slot) = list.iter_mut().find(|(x, _)| x == a) {
                    slot.1 = expires;
                } else {
                    list.push((a.clone(), expires));
                    fresh = true;
                }
            }
            fresh
        } else {
            false
        };
        // A sighting of a device that is offline wakes its dialer even when
        // the address is the one already known: the device may just have
        // come back (a screen that unlocked), and the dialer may be asleep
        // in a long backoff. At most one such wake in `RESIGHT_WAKE`.
        if !fresh && self.connection_kind(device).is_none() && self.wake_allowed(device) {
            self.hint_epoch.fetch_add(1, Ordering::SeqCst);
        }
        if fresh {
            self.hint_epoch.fetch_add(1, Ordering::SeqCst);
            self.emit(NodeEvent::FoundLocally {
                peer: device,
                how: how.to_string(),
                addresses: addresses.to_vec(),
            });
        }
    }

    fn wake_allowed(&self, device: DeviceId) -> bool {
        let Ok(mut wakes) = self.last_wake.lock() else {
            return false;
        };
        let now = Instant::now();
        match wakes.get(&device) {
            Some(at) if now.duration_since(*at) < RESIGHT_WAKE => false,
            _ => {
                wakes.insert(device, now);
                true
            }
        }
    }

    pub fn hints_for(&self, device: DeviceId) -> Vec<String> {
        let now = Instant::now();
        self.hints.lock().map_or_else(
            |_| Vec::new(),
            |mut h| {
                let list = h.entry(device).or_default();
                list.retain(|(_, until)| *until > now);
                list.iter().map(|(a, _)| a.clone()).collect()
            },
        )
    }

    pub fn spawn(self: &Arc<Self>, name: &str, work: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let shared = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name(format!("bep-{name}"))
            .spawn(move || work(&shared));
        match spawned {
            Ok(handle) => {
                if let Ok(mut threads) = self.threads.lock() {
                    threads.retain(|t| !t.is_finished());
                    threads.push(handle);
                }
            }
            Err(e) => self.emit(NodeEvent::Error(format!("could not start a thread: {e}"))),
        }
    }

    /// Registers a connection to `peer`. When one exists already: a direct
    /// connection beats a relayed one (that is how a relayed connection is
    /// upgraded); between two of the same kind, the connection dialled by the
    /// device with the lower ID wins, so two devices that dial each other at
    /// the same moment agree on which to keep; with equal standing the newer
    /// one replaces the older (a stale connection). Returns the new
    /// connection's number, or `None` when it lost or when the peer was
    /// removed while this connection was being set up (checked under the
    /// registry lock, so `Node::remove_peer` either sees this connection and
    /// closes it, or this check sees the peer gone).
    pub fn register(
        &self,
        peer: DeviceId,
        by_us: bool,
        relayed: bool,
        cancel: &CancelToken,
    ) -> Option<u64> {
        let mine_is_lower = self.identity.device_id() < peer;
        let preferred = |dialled_by_us: bool| dialled_by_us == mine_is_lower;
        let mut registry = self.registry.lock().ok()?;
        self.peer(peer)?;
        let mut upgraded = false;
        if let Some(old) = registry.get(&peer) {
            if old.relayed != relayed {
                if relayed {
                    return None;
                }
                upgraded = true;
            } else if preferred(old.by_us) && !preferred(by_us) {
                return None;
            }
            old.cancel.cancel();
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        registry.insert(
            peer,
            Active {
                id,
                by_us,
                relayed,
                cancel: cancel.clone(),
            },
        );
        drop(registry);
        if upgraded {
            self.emit(NodeEvent::Upgraded { peer });
        }
        Some(id)
    }

    /// Removes connection `id` of `peer` from the registry. False when it
    /// was no longer the registered one: a newer connection replaced it (a
    /// relayed one upgraded to a direct path), so the peer is still
    /// connected and its end is not a disconnect.
    pub fn unregister(&self, peer: DeviceId, id: u64) -> bool {
        let Ok(mut registry) = self.registry.lock() else {
            return true;
        };
        if registry.get(&peer).is_some_and(|a| a.id == id) {
            registry.remove(&peer);
            true
        } else {
            false
        }
    }

    pub fn is_connected(&self, peer: DeviceId) -> bool {
        self.registry.lock().is_ok_and(|r| r.contains_key(&peer))
    }

    /// `Some(relayed)` for a live connection.
    pub fn connection_kind(&self, peer: DeviceId) -> Option<bool> {
        self.registry.lock().ok()?.get(&peer).map(|a| a.relayed)
    }
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Shared")
    }
}

/// A running node. Dropping it stops it.
pub struct Node {
    shared: Arc<Shared>,
    events: Receiver<NodeEvent>,
}

impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Node({})", self.shared.identity.device_id())
    }
}

impl Node {
    /// Starts the listener (when `listen_port` is set; a port already in use
    /// is an error here), one dialer per peer, and the discovery, relay,
    /// port mapping and local discovery threads when those are switched on
    /// (they wait while the peer table is empty and the node is not
    /// discoverable). Returns at once.
    pub fn start(config: NodeConfig, handler: Arc<dyn ConnectionHandler>) -> Result<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let me = config.identity.device_id();
        if config.peers.iter().any(|p| p.device_id == me) {
            return Err(Error::Config(
                "the peer list contains this device itself".into(),
            ));
        }
        let shared = Arc::new(Shared {
            discovery_transport: config
                .discovery
                .as_ref()
                .map(crate::node_net::discovery_transport),
            relay_transport: config.relay.as_ref().map(crate::node_net::relay_transport),
            identity: config.identity,
            device_name: config.device_name,
            peers: Mutex::new(config.peers),
            folders: Mutex::new(config.folders),
            generation: AtomicU64::new(0),
            tuning: config.tuning,
            ipv6: config.ipv6,
            discovery: config.discovery,
            relay: config.relay,
            nat: config.nat,
            local_discovery: config.local_discovery,
            mdns: config.mdns,
            discoverable: config.discoverable,
            handler,
            cancel: CancelToken::new(),
            events: tx,
            registry: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            relay_url: Mutex::new(None),
            listen_port: Mutex::new(None),
            mapped: Mutex::new(None),
            hints: Mutex::new(HashMap::new()),
            hint_epoch: AtomicU64::new(0),
            last_wake: Mutex::new(HashMap::new()),
            dialers: Mutex::new(HashSet::new()),
            pending: AtomicUsize::new(0),
            threads: Mutex::new(Vec::new()),
        });
        if let Some(port) = config.listen_port {
            crate::node_net::start_listener(&shared, port)?;
        }
        crate::node_net::start_dialers(&shared);
        crate::node_net::start_discovery(&shared);
        crate::node_net::start_relay(&shared);
        crate::node_net::start_nat(&shared);
        crate::node_local::start(&shared);
        Ok(Self { shared, events: rx })
    }

    /// Adds a peer to the running node (or replaces its addresses and name);
    /// its dialer starts at once. The peer is also accepted when it dials us.
    pub fn add_peer(&self, peer: Peer) -> Result<()> {
        if peer.device_id == self.shared.identity.device_id() {
            return Err(Error::Config("that is this device itself".into()));
        }
        if let Ok(mut peers) = self.shared.peers.lock() {
            match peers.iter_mut().find(|p| p.device_id == peer.device_id) {
                Some(slot) => *slot = peer,
                None => peers.push(peer),
            }
        }
        self.shared.bump_generation();
        crate::node_net::ensure_dialers(&self.shared);
        Ok(())
    }

    /// Removes a peer: its dialer ends and a live connection is closed.
    pub fn remove_peer(&self, device: DeviceId) {
        if let Ok(mut peers) = self.shared.peers.lock() {
            peers.retain(|p| p.device_id != device);
        }
        if let Ok(registry) = self.shared.registry.lock()
            && let Some(active) = registry.get(&device)
        {
            active.cancel.cancel();
        }
        if let Ok(mut hints) = self.shared.hints.lock() {
            hints.remove(&device);
        }
        self.shared.bump_generation();
    }

    /// The peer table as it is now.
    pub fn peers(&self) -> Vec<Peer> {
        self.shared.peer_list()
    }

    /// Replaces the folder list; live connections send a new cluster
    /// configuration at once. (A handler that supplies its own folders bumps
    /// its generation instead.)
    pub fn set_folders(&self, folders: Vec<SharedFolder>) {
        if let Ok(mut list) = self.shared.folders.lock() {
            *list = folders;
        }
        self.shared.bump_generation();
    }

    /// Adds a folder, or replaces the one with the same ID.
    pub fn add_folder(&self, folder: SharedFolder) {
        if let Ok(mut list) = self.shared.folders.lock() {
            match list.iter_mut().find(|f| f.id == folder.id) {
                Some(slot) => *slot = folder,
                None => list.push(folder),
            }
        }
        self.shared.bump_generation();
    }

    pub fn remove_folder(&self, id: &str) {
        if let Ok(mut list) = self.shared.folders.lock() {
            list.retain(|f| f.id != id);
        }
        self.shared.bump_generation();
    }

    /// The public address the router forwards to us, when port mapping
    /// worked.
    pub fn mapped_address(&self) -> Option<std::net::SocketAddr> {
        self.shared.mapped.lock().ok().and_then(|m| *m)
    }

    /// This device's ID.
    pub fn device_id(&self) -> DeviceId {
        self.shared.identity.device_id()
    }

    /// The events, in order. Poll with `try_recv` / `recv_timeout`.
    pub fn events(&self) -> &Receiver<NodeEvent> {
        &self.events
    }

    /// The port actually listened on, when listening.
    pub fn listen_port(&self) -> Option<u16> {
        self.shared.listen_port.lock().ok().and_then(|p| *p)
    }

    /// Peers with a live connection right now.
    pub fn connected_peers(&self) -> Vec<DeviceId> {
        self.shared
            .registry
            .lock()
            .map_or_else(|_| Vec::new(), |r| r.keys().copied().collect())
    }

    /// The relay address through which this node is reachable, when joined.
    pub fn relay_address(&self) -> Option<String> {
        self.shared.relay_url.lock().ok().and_then(|u| u.clone())
    }

    /// Stops every thread and waits for them.
    pub fn stop(&self) {
        self.shared.cancel.cancel();
        if let Ok(registry) = self.shared.registry.lock() {
            for active in registry.values() {
                active.cancel.cancel();
            }
        }
        let handles = self
            .shared
            .threads
            .lock()
            .map_or_else(|_| Vec::new(), |mut t| std::mem::take(&mut *t));
        for handle in handles {
            let _ = handle.join();
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Runs a node on the calling thread until `cancel` is set, passing every
/// event to `events`. The blocking form of [`Node::start`].
pub fn run_sync_node(
    config: NodeConfig,
    handler: Arc<dyn ConnectionHandler>,
    cancel: &CancelToken,
    events: &mut dyn FnMut(NodeEvent),
) -> Result<()> {
    let node = Node::start(config, handler)?;
    while !cancel.is_cancelled() {
        match node.events().recv_timeout(Duration::from_millis(100)) {
            Ok(event) => events(event),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    node.stop();
    while let Ok(event) = node.events().try_recv() {
        events(event);
    }
    Ok(())
}
