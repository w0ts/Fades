//! Device-to-device nodes on loopback: listening, dialling, duplicates,
//! reconnects, and (with in-process fakes) discovery and relays. Nothing
//! here leaves the machine.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{fast, wait_until};
use crate::config::CancelToken;
use crate::discovery::{self, DiscoveryServer, HttpReply};
use crate::frame::Message;
use crate::proto;
use crate::relay::{self, RelayMessage, RelayStream};
use crate::{
    ConnectionHandler, DeviceId, DiscoveryConfig, DiscoveryTransport, Error, HttpsTransport,
    Identity, Node, NodeConfig, NodeEvent, Peer, PeerConnection, RelayConfig, RelayServer,
    RelayTransport, Result, Route, SharedFolder,
};

// ---- a handler that records ----------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub(crate) peer: DeviceId,
    pub(crate) folders: Vec<String>,
    pub(crate) route: Route,
}

#[derive(Debug, Default)]
pub(crate) struct Recorder {
    pub(crate) seen: Mutex<Vec<Seen>>,
    pub(crate) received: Mutex<Vec<Message>>,
    pub(crate) drop_first: bool,
    pub(crate) send_index: bool,
}

impl Recorder {
    pub(crate) fn arc() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl ConnectionHandler for Recorder {
    fn handle(&self, c: &mut PeerConnection) -> Result<()> {
        let n = {
            let mut seen = self.seen.lock().unwrap();
            seen.push(Seen {
                peer: c.peer().device_id,
                folders: c
                    .remote_cluster_config()
                    .folders
                    .iter()
                    .map(|f| f.id.clone())
                    .collect(),
                route: c.route().clone(),
            });
            seen.len()
        };
        if self.send_index {
            c.send(&Message::Index(proto::Index {
                folder: "f".into(),
                files: Vec::new(),
                last_sequence: 7,
            }))?;
        }
        if self.drop_first && n == 1 {
            std::thread::sleep(Duration::from_millis(100));
            return Err(Error::Protocol("test drop".into()));
        }
        loop {
            if let Some(m) = c.recv(Duration::from_millis(100))? {
                self.received.lock().unwrap().push(m);
            }
        }
    }
}

pub(crate) fn config(identity: Identity, peers: Vec<Peer>) -> NodeConfig {
    let mut c = NodeConfig::lan_only(identity, "test", peers);
    c.listen_port = Some(0);
    c.folders = vec![SharedFolder::new("f", "Folder F")];
    c.tuning = fast();
    c
}

pub(crate) fn start(c: NodeConfig, handler: &Arc<Recorder>) -> Node {
    Node::start(c, handler.clone()).unwrap()
}

pub(crate) fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Collects events until `pred` matches one (5 s limit).
pub(crate) fn wait_event(node: &Node, log: &mut Vec<NodeEvent>, pred: impl Fn(&NodeEvent) -> bool) {
    if log.iter().any(&pred) {
        return;
    }
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        if let Ok(e) = node.events().recv_timeout(Duration::from_millis(50)) {
            let hit = pred(&e);
            log.push(e);
            if hit {
                return;
            }
        }
    }
    panic!("event never came; saw {log:?}");
}

/// Waits until each node has exactly the other connected; on a timeout the
/// panic carries every event seen, which is what a failure needs.
pub(crate) fn wait_connected(a: &Node, b: &Node, log: &mut Vec<NodeEvent>) {
    let end = Instant::now() + Duration::from_secs(8);
    while a.connected_peers().len() != 1 || b.connected_peers().len() != 1 {
        assert!(Instant::now() < end, "never connected; a saw {log:?}");
        log.extend(std::iter::from_fn(|| a.events().try_recv().ok()));
        log.extend(std::iter::from_fn(|| b.events().try_recv().ok()));
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(crate) fn local(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

// ---- direct connections ----------------------------------------------------------

#[test]
fn lan_only_contacts_nothing_but_typed_addresses() {
    let c = NodeConfig::lan_only(Identity::generate().unwrap(), "x", Vec::new());
    assert!(c.discovery.is_none());
    assert!(c.relay.is_none());
    assert!(c.nat.is_none());
    assert!(c.local_discovery.is_none());
    assert!(c.mdns.is_none());
    assert_eq!(c.listen_port, Some(22000));
}

#[test]
fn the_constructor_turns_the_internet_features_on() {
    let c = NodeConfig::new(Identity::generate().unwrap(), "x", Vec::new());
    assert!(c.discovery.is_some());
    assert!(c.relay.as_ref().is_some_and(|r| r.pool.is_some()));
    assert!(c.nat.is_some());
    assert!(c.mdns.is_some());
    assert_eq!(c.local_discovery.is_some(), cfg!(not(target_os = "ios")));
}

#[test]
fn a_node_dials_another_and_both_see_the_cluster_config() {
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let (ha, hb) = (
        Recorder::arc(),
        Arc::new(Recorder {
            send_index: true,
            ..Recorder::default()
        }),
    );
    let a = start(config(ida, vec![Peer::new(b_id, "b")]), &ha);
    let port = a.listen_port().unwrap();
    let mut cb = config(
        idb,
        vec![Peer::new(a_id, "a").with_addresses(vec![local(port)])],
    );
    cb.listen_port = None;
    let b = start(cb, &hb);
    wait_until(|| a.connected_peers() == vec![b_id] && b.connected_peers() == vec![a_id]);
    wait_until(|| ha.count() == 1 && hb.count() == 1);
    assert_eq!(ha.seen.lock().unwrap()[0].folders, vec!["f"]);
    assert!(matches!(
        hb.seen.lock().unwrap()[0].route,
        Route::Direct {
            incoming: false,
            ..
        }
    ));
    assert!(matches!(
        ha.seen.lock().unwrap()[0].route,
        Route::Direct { incoming: true, .. }
    ));
    wait_until(|| ha.received.lock().unwrap().len() == 1);
    assert!(
        matches!(ha.received.lock().unwrap()[0], Message::Index(ref i) if i.last_sequence == 7)
    );
    a.stop();
    b.stop();
    assert_eq!(a.connected_peers().len(), 0);
}

#[test]
fn a_device_outside_the_table_is_rejected() {
    let ha = Recorder::arc();
    let ida = Identity::generate().unwrap();
    let a_id = ida.device_id();
    let a = start(config(ida, Vec::new()), &ha);
    let port = a.listen_port().unwrap();
    let intruder = Identity::generate().unwrap();
    let intruder_id = intruder.device_id();
    let mut cb = config(
        intruder,
        vec![Peer::new(a_id, "a").with_addresses(vec![local(port)])],
    );
    cb.listen_port = None;
    let hb = Recorder::arc();
    let _b = start(cb, &hb);
    let mut log = Vec::new();
    wait_event(
        &a,
        &mut log,
        |e| matches!(e, NodeEvent::PendingDevice { device, name, .. } if *device == intruder_id && name == "test"),
    );
    assert_eq!(ha.count(), 0);
}

#[test]
fn a_dialer_refuses_a_device_with_the_wrong_id() {
    let ha = Recorder::arc();
    let a = start(config(Identity::generate().unwrap(), Vec::new()), &ha);
    let port = a.listen_port().unwrap();
    let wrong = Identity::generate().unwrap().device_id();
    let mut cb = config(
        Identity::generate().unwrap(),
        vec![Peer::new(wrong, "a").with_addresses(vec![local(port)])],
    );
    cb.listen_port = None;
    let hb = Recorder::arc();
    let b = start(cb, &hb);
    let mut log = Vec::new();
    wait_event(
        &b,
        &mut log,
        |e| matches!(e, NodeEvent::DialFailed { reason, .. } if reason.contains("not the expected")),
    );
    assert_eq!(hb.count(), 0);
}

#[test]
fn two_nodes_dialling_each_other_keep_one_connection() {
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    // Each listens where the system says (a port picked beforehand could be
    // taken by a test running beside); a learns b's once b runs, and then
    // both dial.
    let mut ca = config(ida, vec![Peer::new(b_id, "b")]);
    ca.listen_port = Some(0);
    let (ha, hb) = (Recorder::arc(), Recorder::arc());
    let a = start(ca, &ha);
    let mut cb = config(
        idb,
        vec![Peer::new(a_id, "a").with_addresses(vec![local(a.listen_port().unwrap())])],
    );
    cb.listen_port = Some(0);
    let b = start(cb, &hb);
    a.add_peer(Peer::new(b_id, "b").with_addresses(vec![local(b.listen_port().unwrap())]))
        .unwrap();
    wait_until(|| a.connected_peers().len() == 1 && b.connected_peers().len() == 1);
    // Let any losing connection finish, then the pair must be stable.
    std::thread::sleep(Duration::from_millis(1200));
    let early_a: Vec<_> = std::iter::from_fn(|| a.events().try_recv().ok()).collect();
    let early_b: Vec<_> = std::iter::from_fn(|| b.events().try_recv().ok()).collect();
    std::thread::sleep(Duration::from_millis(800));
    let late: Vec<_> = std::iter::from_fn(|| a.events().try_recv().ok()).collect();
    assert!(
        !late.iter().any(|e| matches!(
            e,
            NodeEvent::Disconnected { .. } | NodeEvent::Connected { .. }
        )),
        "unstable: {late:?}"
    );
    assert_eq!(
        (a.connected_peers().len(), b.connected_peers().len()),
        (1, 1)
    );
    // The kept connection is the one dialled by the lower device ID, seen
    // from both ends. A node does not dial a peer it is connected to already:
    // on a loaded machine the higher ID's dial can land before the lower one
    // dials at all, and then that one connection is the one kept.
    let lower_is_a = a_id < b_id;
    let dialled = |events: &[NodeEvent], peer: DeviceId| {
        events
            .iter()
            .any(|e| matches!(e, NodeEvent::Dialing { peer: p, .. } if *p == peer))
    };
    let lower_dialled = if lower_is_a {
        dialled(&early_a, b_id)
    } else {
        dialled(&early_b, a_id)
    };
    let dialler_is_a = lower_is_a == lower_dialled;
    // (Handler threads may start in another order than the connections were
    // registered, so look for the kept connection among all that ran.)
    // A handler thread can start late on a loaded machine: wait for it, and
    // say what ran if it never does.
    let incoming = |s: &Seen| matches!(s.route, Route::Direct { incoming: true, .. });
    let kept_on_a = || {
        let seen = ha.seen.lock().unwrap();
        seen.iter()
            .any(|s| incoming(s) != dialler_is_a && s.peer == b_id)
    };
    let kept_on_b = || {
        let seen = hb.seen.lock().unwrap();
        seen.iter().any(|s| incoming(s) == dialler_is_a)
    };
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !(kept_on_a() && kept_on_b()) && std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        kept_on_a() && kept_on_b(),
        "kept connection not the expected one (lower is a: {lower_is_a}, the lower dialled: {lower_dialled}); a saw {:?}, b saw {:?}",
        ha.seen.lock().unwrap(),
        hb.seen.lock().unwrap()
    );
}

#[test]
fn a_dropped_connection_is_dialled_again() {
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let ha = Recorder::arc();
    let a = start(config(ida, vec![Peer::new(b_id, "b")]), &ha);
    let port = a.listen_port().unwrap();
    let mut cb = config(
        idb,
        vec![Peer::new(a_id, "a").with_addresses(vec![local(port)])],
    );
    cb.listen_port = None;
    let hb = Arc::new(Recorder {
        drop_first: true,
        ..Recorder::default()
    });
    let _b = start(cb, &hb);
    wait_until(|| hb.count() == 2);
    wait_until(|| a.connected_peers() == vec![b_id]);
}

#[test]
fn a_port_in_use_is_a_clear_error() {
    let taken = TcpListener::bind("0.0.0.0:0").unwrap();
    let mut c = config(Identity::generate().unwrap(), Vec::new());
    c.listen_port = Some(taken.local_addr().unwrap().port());
    let err = Node::start(c, Recorder::arc()).unwrap_err();
    assert!(err.to_string().contains("port"), "{err}");
}

#[test]
fn a_peer_list_with_ourselves_is_refused() {
    let id = Identity::generate().unwrap();
    let me = id.device_id();
    assert!(Node::start(config(id, vec![Peer::new(me, "me")]), Recorder::arc()).is_err());
}

#[test]
fn stopping_returns_promptly_with_live_connections() {
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let ha = Recorder::arc();
    let a = start(config(ida, vec![Peer::new(b_id, "b")]), &ha);
    let port = a.listen_port().unwrap();
    let mut cb = config(
        idb,
        vec![Peer::new(a_id, "a").with_addresses(vec![local(port)])],
    );
    cb.listen_port = None;
    let b = start(cb, &Recorder::arc());
    wait_until(|| b.connected_peers().len() == 1);
    let started = Instant::now();
    b.stop();
    a.stop();
    assert!(started.elapsed() < Duration::from_secs(3));
}

// ---- discovery with a fake server --------------------------------------------------

#[derive(Debug, Default)]
pub(crate) struct FakeDiscovery {
    pub(crate) table: Mutex<HashMap<DeviceId, Vec<String>>>,
    pub(crate) announces: AtomicU64,
    pub(crate) lookups: AtomicU64,
    pub(crate) throttle: AtomicBool,
}

impl DiscoveryTransport for FakeDiscovery {
    fn announce(&self, _s: &DiscoveryServer, identity: &Identity, body: &str) -> Result<HttpReply> {
        self.announces.fetch_add(1, Ordering::SeqCst);
        if self.throttle.load(Ordering::SeqCst) {
            return Ok(HttpReply {
                status: 429,
                retry_after: Some(30),
                ..HttpReply::default()
            });
        }
        let addresses = discovery::parse_addresses(body.as_bytes())?
            .into_iter()
            .map(|a| a.replace("tcp://:", "tcp://127.0.0.1:"))
            .collect();
        self.table
            .lock()
            .unwrap()
            .insert(identity.device_id(), addresses);
        Ok(HttpReply {
            status: 204,
            reannounce_after: Some(1800),
            ..HttpReply::default()
        })
    }

    fn lookup(&self, _s: &DiscoveryServer, _i: &Identity, device: DeviceId) -> Result<HttpReply> {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        Ok(match self.table.lock().unwrap().get(&device) {
            Some(list) => HttpReply {
                status: 200,
                body: discovery::announce_body(list).into_bytes(),
                ..HttpReply::default()
            },
            None => HttpReply {
                status: 404,
                ..HttpReply::default()
            },
        })
    }
}

pub(crate) fn discovery_config(fake: &Arc<FakeDiscovery>) -> DiscoveryConfig {
    let mut d = DiscoveryConfig::with_servers(vec![
        DiscoveryServer::parse("https://fake.invalid/v2/").unwrap(),
    ]);
    d.transport = Some(fake.clone());
    d
}

#[test]
fn a_peer_without_an_address_is_found_through_discovery() {
    let fake = Arc::new(FakeDiscovery::default());
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let mut ca = config(ida, vec![Peer::new(b_id, "b")]);
    ca.discovery = Some(discovery_config(&fake));
    let mut cb = config(idb, vec![Peer::new(a_id, "a")]);
    cb.listen_port = None;
    cb.discovery = Some(discovery_config(&fake));
    let (ha, hb) = (Recorder::arc(), Recorder::arc());
    let a = start(ca, &ha);
    let b = start(cb, &hb);
    wait_until(|| b.connected_peers() == vec![a_id]);
    assert!(fake.announces.load(Ordering::SeqCst) >= 1);
    assert!(fake.lookups.load(Ordering::SeqCst) >= 1);
    assert!(a.connected_peers().len() <= 1);
}

#[test]
fn without_the_switch_a_peer_without_an_address_is_not_reachable() {
    let ida = Identity::generate().unwrap();
    let other = Identity::generate().unwrap().device_id();
    let mut c = config(ida, vec![Peer::new(other, "x")]);
    c.listen_port = None;
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(
        &n,
        &mut log,
        |e| matches!(e, NodeEvent::DialFailed { reason, .. } if reason.contains("no address known")),
    );
}

#[test]
fn a_throttled_announcement_is_reported_not_fatal() {
    let fake = Arc::new(FakeDiscovery::default());
    fake.throttle.store(true, Ordering::SeqCst);
    let other = Identity::generate().unwrap().device_id();
    let mut c = config(Identity::generate().unwrap(), vec![Peer::new(other, "x")]);
    c.discovery = Some(discovery_config(&fake));
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(
        &n,
        &mut log,
        |e| matches!(e, NodeEvent::DiscoveryFailed { reason, .. } if reason.contains("too often")),
    );
}

#[test]
fn an_announcement_carries_nothing_but_addresses() {
    let body = discovery::announce_body(&["tcp://:22000".to_string()]);
    assert_eq!(body, r#"{"addresses":["tcp://:22000"]}"#);
    assert_eq!(discovery::parse_addresses(b"{}").unwrap().len(), 0);
    let null = discovery::parse_addresses(br#"{"addresses":null}"#).unwrap();
    assert_eq!(null.len(), 0);
    assert!(discovery::parse_addresses(br#"{"addresses":[1]}"#).is_err());
    assert!(discovery::parse_addresses(b"nope").is_err());
}

#[test]
fn discovery_server_urls_parse() {
    let s = DiscoveryServer::parse("https://d.example:8443/v2/?noannounce").unwrap();
    assert_eq!(
        (
            s.host.as_str(),
            s.port,
            s.path.as_str(),
            s.pin,
            s.announce,
            s.lookup
        ),
        ("d.example", 8443, "/v2/", None, false, true)
    );
    let s = DiscoveryServer::parse("https://d.example/v2/?nolookup").unwrap();
    assert!(s.announce && !s.lookup);
    let id = Identity::generate().unwrap().device_id();
    assert_eq!(
        DiscoveryServer::parse(&format!("https://d.example/?id={id}"))
            .unwrap()
            .pin,
        Some(id)
    );
    assert!(DiscoveryServer::parse("http://d.example/").is_err());
    assert!(DiscoveryServer::parse("https://d.example/?id=bogus").is_err());
    let public = DiscoveryConfig::public().servers;
    assert_eq!(public.len(), 3);
    assert_eq!(
        public.iter().filter(|s| s.lookup).count(),
        1,
        "one lookup server"
    );
    assert_eq!(
        public.iter().filter(|s| s.announce).count(),
        2,
        "one announce server per family"
    );
    assert!(public.iter().all(|s| s.pin.is_none()));
}

// ---- the real HTTPS transport against a loopback server -----------------------------

/// Serves exactly one request over TLS and tells which device announced.
fn https_server(identity: Identity) -> (u16, std::thread::JoinHandle<(String, DeviceId)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let (mut s, client) =
            crate::tls::accept_with(&identity, tcp, Duration::from_secs(5), &[], &|| false)
                .unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = s.read(&mut buf).unwrap();
            assert!(n > 0);
            raw.extend_from_slice(&buf[..n]);
        }
        // Read the body too: closing with it unread would reset the connection.
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let text = String::from_utf8_lossy(&raw[..split]).into_owned();
        let wanted = text
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length: "))
            .map_or(0, |n| n.trim().parse::<usize>().unwrap());
        while raw.len() < split + wanted {
            let n = s.read(&mut buf).unwrap();
            raw.extend_from_slice(&buf[..n]);
        }
        let head = String::from_utf8_lossy(&raw).into_owned();
        let reply: &[u8] = if head.starts_with("POST") {
            b"HTTP/1.1 204 No Content\r\nReannounce-After: 900\r\nConnection: close\r\n\r\n"
        } else {
            b"HTTP/1.1 200 OK\r\nContent-Length: 38\r\nConnection: close\r\n\r\n{\"addresses\":[\"tcp://10.0.0.9:22000\"]}"
        };
        s.write_all(reply).unwrap();
        s.flush().unwrap();
        (head, client)
    });
    (port, handle)
}

fn local_server(port: u16, pin: Option<DeviceId>) -> DiscoveryServer {
    DiscoveryServer {
        host: "127.0.0.1".into(),
        port,
        path: "/v2/".into(),
        pin,
        announce: true,
        lookup: true,
    }
}

#[test]
fn the_real_transport_announces_with_our_certificate_to_a_pinned_server() {
    let server_id = Identity::generate().unwrap();
    let pin = server_id.device_id();
    let (port, handle) = https_server(server_id);
    let me = Identity::generate().unwrap();
    let again = discovery::announce_once(
        &HttpsTransport::default(),
        &local_server(port, Some(pin)),
        &me,
        &["tcp://:22000".to_string()],
    )
    .unwrap();
    assert_eq!(again, Duration::from_mins(15));
    let (head, client) = handle.join().unwrap();
    assert!(head.starts_with("POST /v2/ HTTP/1.1"), "{head}");
    assert!(head.contains("Content-Length: 30"), "{head}");
    assert_eq!(
        client,
        me.device_id(),
        "the certificate is the proof of the device ID"
    );
}

#[test]
fn the_real_transport_looks_a_device_up() {
    let server_id = Identity::generate().unwrap();
    let pin = server_id.device_id();
    let (port, handle) = https_server(server_id);
    let wanted = Identity::generate().unwrap().device_id();
    let me = Identity::generate().unwrap();
    let found = discovery::lookup(
        &HttpsTransport::default(),
        &local_server(port, Some(pin)),
        &me,
        wanted,
    )
    .unwrap();
    assert_eq!(found, vec!["tcp://10.0.0.9:22000".to_string()]);
    let (head, _) = handle.join().unwrap();
    assert!(
        head.starts_with(&format!("GET /v2/?device={wanted} HTTP/1.1")),
        "{head}"
    );
}

#[test]
fn the_real_transport_refuses_a_server_with_another_id() {
    let (port, handle) = https_server(Identity::generate().unwrap());
    let wrong = Identity::generate().unwrap().device_id();
    let me = Identity::generate().unwrap();
    let err = discovery::announce_once(
        &HttpsTransport::default(),
        &local_server(port, Some(wrong)),
        &me,
        &[],
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            Error::WrongDevice { .. } | Error::Tls(_) | Error::Io(_)
        ),
        "{err}"
    );
    let _ = handle.join();
}

// ---- relay with a fake relay server ---------------------------------------------------

type Writer = Arc<Mutex<TcpStream>>;

#[derive(Default)]
struct RelayState {
    permanent: HashMap<[u8; 32], Writer>,
    sessions: HashMap<Vec<u8>, Vec<TcpStream>>,
    counter: u64,
}

pub(crate) struct FakeRelay {
    pub(crate) port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for FakeRelay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn send_to(writer: &Writer, m: &RelayMessage) {
    let mut w = writer.lock().unwrap();
    let _ = w.write_all(&m.encode());
}

pub(crate) fn fake_relay() -> FakeRelay {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let state = Arc::new(Mutex::new(RelayState::default()));
    let flag = stop.clone();
    std::thread::spawn(move || {
        while !flag.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((tcp, _)) => {
                    let (state, flag) = (state.clone(), flag.clone());
                    std::thread::spawn(move || relay_connection(tcp, &state, &flag, port));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    FakeRelay { port, stop }
}

fn connect_request(
    state: &Arc<Mutex<RelayState>>,
    id: &[u8; 32],
    target: &[u8],
    writer: &Writer,
    port: u16,
) {
    let mut st = state.lock().unwrap();
    st.counter += 1;
    let mut key = vec![0u8; 32];
    key[..8].copy_from_slice(&st.counter.to_be_bytes());
    let target_writer = <[u8; 32]>::try_from(target)
        .ok()
        .and_then(|t| st.permanent.get(&t).cloned());
    drop(st);
    let Some(target_writer) = target_writer else {
        let gone = RelayMessage::Response {
            code: 1,
            message: "not found".into(),
        };
        send_to(writer, &gone);
        return;
    };
    let invite = |from: &[u8], server_socket| RelayMessage::SessionInvitation {
        from: from.to_vec(),
        key: key.clone(),
        address: vec![0, 0, 0, 0],
        port,
        server_socket,
    };
    send_to(&target_writer, &invite(id, true));
    send_to(writer, &invite(target, false));
}

fn relay_connection(
    mut tcp: TcpStream,
    state: &Arc<Mutex<RelayState>>,
    stop: &Arc<AtomicBool>,
    port: u16,
) {
    tcp.set_nonblocking(false).unwrap();
    // A generous limit for the first bytes (a loaded machine can delay them);
    // the message loops below shorten it.
    tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let cancel = CancelToken::new();
    let mut kind = [0u8; 1];
    if tcp.read_exact(&mut kind).is_err() {
        return;
    }
    if kind[0] == b'S' {
        let Ok(Some(RelayMessage::JoinSessionRequest { key })) =
            relay::read_message(&mut tcp, Duration::from_secs(5), &cancel)
        else {
            return;
        };
        let _ = tcp.write_all(
            &RelayMessage::Response {
                code: 0,
                message: String::new(),
            }
            .encode(),
        );
        tcp.set_read_timeout(None).unwrap();
        let pair = {
            let mut st = state.lock().unwrap();
            let waiting = st.sessions.entry(key).or_default();
            waiting.push(tcp.try_clone().unwrap());
            if waiting.len() == 2 {
                Some((
                    waiting[0].try_clone().unwrap(),
                    waiting[1].try_clone().unwrap(),
                ))
            } else {
                None
            }
        };
        if let Some((a, b)) = pair {
            for (mut from, mut to) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from, &mut to);
                    let _ = to.shutdown(std::net::Shutdown::Both);
                });
            }
        }
        return;
    }
    let mut id = [0u8; 32];
    if tcp.read_exact(&mut id).is_err() {
        return;
    }
    tcp.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let writer: Writer = Arc::new(Mutex::new(tcp.try_clone().unwrap()));
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match relay::read_message(&mut tcp, Duration::from_millis(200), &cancel) {
            Ok(Some(RelayMessage::JoinRelayRequest)) => {
                state.lock().unwrap().permanent.insert(id, writer.clone());
                send_to(
                    &writer,
                    &RelayMessage::Response {
                        code: 0,
                        message: String::new(),
                    },
                );
            }
            Ok(Some(RelayMessage::Ping)) => send_to(&writer, &RelayMessage::Pong),
            Ok(Some(RelayMessage::ConnectRequest { id: target })) => {
                connect_request(state, &id, &target, &writer, port);
                return;
            }
            Ok(_) => {}
            Err(_) => {
                state
                    .lock()
                    .unwrap()
                    .permanent
                    .retain(|_, w| !Arc::ptr_eq(w, &writer));
                return;
            }
        }
    }
}

/// Plain TCP to the fake relay; a one-byte preamble (and our device ID for
/// the protocol connection) stands in for what TLS and the certificate do
/// for a real relay.
#[derive(Debug)]
pub(crate) struct FakeRelayTransport {
    pub(crate) port: u16,
}

impl RelayTransport for FakeRelayTransport {
    fn protocol_connection(
        &self,
        _r: &RelayServer,
        identity: &Identity,
    ) -> Result<Box<dyn RelayStream>> {
        let mut tcp = TcpStream::connect(("127.0.0.1", self.port))?;
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(Duration::from_millis(100)))?;
        let mut hello = vec![b'P'];
        hello.extend_from_slice(identity.device_id().as_bytes());
        tcp.write_all(&hello)?;
        Ok(Box::new(tcp))
    }

    fn session_connection(&self, _host: &str, _port: u16) -> Result<TcpStream> {
        let mut tcp = TcpStream::connect(("127.0.0.1", self.port))?;
        tcp.set_nodelay(true)?;
        tcp.write_all(b"S")?;
        Ok(tcp)
    }
}

pub(crate) fn relay_config(port: u16, listen: bool) -> RelayConfig {
    let mut r = RelayConfig::new(vec![
        RelayServer::parse(&format!("relay://127.0.0.1:{port}/")).unwrap(),
    ]);
    r.listen = listen;
    r.transport = Some(Arc::new(FakeRelayTransport { port }));
    r
}

#[test]
fn two_devices_with_no_direct_path_connect_through_a_relay() {
    let relay = fake_relay();
    let fake = Arc::new(FakeDiscovery::default());
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    // A cannot be dialled: it does not listen. It holds a relay and says so.
    let mut ca = config(ida, vec![Peer::new(b_id, "b")]);
    ca.listen_port = None;
    ca.discovery = Some(discovery_config(&fake));
    ca.relay = Some(relay_config(relay.port, true));
    let mut cb = config(idb, vec![Peer::new(a_id, "a")]);
    cb.listen_port = None;
    cb.discovery = Some(discovery_config(&fake));
    cb.relay = Some(relay_config(relay.port, false));
    let (ha, hb) = (Recorder::arc(), Recorder::arc());
    let a = start(ca, &ha);
    let mut log = Vec::new();
    wait_event(&a, &mut log, |e| matches!(e, NodeEvent::RelayJoined { .. }));
    assert!(a.relay_address().unwrap().starts_with("relay://127.0.0.1:"));
    let b = start(cb, &hb);
    wait_connected(&a, &b, &mut log);
    wait_until(|| ha.count() == 1 && hb.count() == 1);
    assert!(matches!(
        hb.seen.lock().unwrap()[0].route,
        Route::Relay {
            incoming: false,
            ..
        }
    ));
    assert!(matches!(
        ha.seen.lock().unwrap()[0].route,
        Route::Relay { incoming: true, .. }
    ));
    assert_eq!(ha.seen.lock().unwrap()[0].folders, vec!["f"]);
    assert_eq!(ha.seen.lock().unwrap()[0].peer, b_id);
}

#[test]
fn relays_are_not_used_when_the_switch_is_off() {
    let relay = fake_relay();
    let ida = Identity::generate().unwrap();
    let other = Identity::generate().unwrap().device_id();
    let url = format!("relay://127.0.0.1:{}/", relay.port);
    let mut c = config(ida, vec![Peer::new(other, "x").with_addresses(vec![url])]);
    c.listen_port = None;
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(
        &n,
        &mut log,
        |e| matches!(e, NodeEvent::DialFailed { reason, .. } if reason.contains("no address known")),
    );
}

#[test]
fn a_relay_that_does_not_know_the_device_is_a_plain_failure() {
    let relay = fake_relay();
    let ida = Identity::generate().unwrap();
    let nobody = Identity::generate().unwrap().device_id();
    let url = format!("relay://127.0.0.1:{}/", relay.port);
    let mut c = config(ida, vec![Peer::new(nobody, "x").with_addresses(vec![url])]);
    c.listen_port = None;
    c.relay = Some(relay_config(relay.port, false));
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(
        &n,
        &mut log,
        |e| matches!(e, NodeEvent::DialFailed { reason, .. } if reason.contains("not found")),
    );
}
