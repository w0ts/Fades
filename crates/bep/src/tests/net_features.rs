//! Port mapping, relay pool, local discovery (broadcast and mDNS), runtime
//! changes and relay-to-direct upgrade. Everything runs against in-process
//! fakes or loopback sockets; no multicast, no router, no public server.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::net_tests::{
    FakeDiscovery, FakeRelayTransport, Recorder, config, discovery_config, fake_relay, local,
    relay_config, start, wait_connected, wait_event,
};
use super::wait_until;
use crate::frame::Message;
use crate::local_discovery::{self, Announce, LocalDiscoveryConfig, LocalTransport};
use crate::mdns::{Advert, Found, MdnsConfig, MdnsSession, MdnsTransport};
use crate::nat::{Gateway, GatewayFinder, Mapping, NatConfig};
use crate::nat_pmp::{NatPmp, Pcp};
use crate::nat_upnp::Upnp;
use crate::relay_pool::{PoolTransport, RelayPool, RelayProber};
use crate::{
    DeviceId, Identity, NodeConfig, NodeEvent, Peer, RelayConfig, RelayServer, Result, Route,
    SharedFolder,
};

const T: Duration = Duration::from_secs(2);

// ---- the three router protocols against fake routers on loopback ---------------------

fn fake_pmp_router() -> (SocketAddr, Arc<Mutex<Vec<Vec<u8>>>>) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    std::thread::spawn(move || {
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = [0u8; 100];
        while let Ok((n, from)) = socket.recv_from(&mut buf) {
            let req = buf[..n].to_vec();
            seen.lock().unwrap().push(req.clone());
            let reply: Vec<u8> = if req.len() == 2 {
                let mut r = vec![0, 128, 0, 0, 0, 0, 0, 1];
                r.extend([203, 0, 113, 7]);
                r
            } else if req.len() == 12 {
                let mut r = vec![0, 130, 0, 0, 0, 0, 0, 1];
                r.extend(&req[4..6]); // internal
                let ext = if req[6] == 0 && req[7] == 0 {
                    [0, 0]
                } else {
                    [0x9c, 0x40]
                };
                r.extend(ext);
                r.extend(&req[8..12]); // lifetime
                r
            } else if req.len() == 60 {
                let mut r = vec![0u8; 60];
                r[0] = 2;
                r[1] = 0x81;
                r[4..8].copy_from_slice(&req[4..8]);
                r[24..36].copy_from_slice(&req[24..36]);
                r[36] = 6;
                r[40..42].copy_from_slice(&req[40..42]);
                r[42..44].copy_from_slice(&40000u16.to_be_bytes());
                r[44..60].copy_from_slice(&Ipv4Addr::new(203, 0, 113, 8).to_ipv6_mapped().octets());
                r
            } else {
                continue;
            };
            let _ = socket.send_to(&reply, from);
        }
    });
    (addr, log)
}

#[test]
fn nat_pmp_maps_renews_and_removes_a_port() {
    let (router, log) = fake_pmp_router();
    let gw = NatPmp::new(router, T);
    let m = gw.map(22000, Duration::from_secs(3600)).unwrap();
    assert_eq!(m.external_port, 40000);
    assert_eq!(m.external_ip, Some("203.0.113.7".parse().unwrap()));
    assert_eq!(m.lease, Duration::from_secs(3600));
    assert_eq!(m.announced().unwrap().to_string(), "203.0.113.7:40000");
    gw.unmap(&m).unwrap();
    let last = log.lock().unwrap().last().unwrap().clone();
    assert_eq!(last.len(), 12);
    assert_eq!(&last[8..12], &[0, 0, 0, 0], "lifetime 0 deletes");
}

#[test]
fn pcp_maps_and_removes_a_port() {
    let (router, log) = fake_pmp_router();
    let gw = Pcp::new(router, T);
    let m = gw.map(22000, Duration::from_mins(30)).unwrap();
    assert_eq!((m.external_port, m.protocol), (40000, "PCP"));
    assert_eq!(m.external_ip, Some("203.0.113.8".parse().unwrap()));
    gw.unmap(&m).unwrap();
    let last = log.lock().unwrap().last().unwrap().clone();
    assert_eq!(&last[4..8], &[0, 0, 0, 0]);
}

#[test]
fn a_silent_router_is_a_timeout_not_a_hang() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let gw = NatPmp::new(socket.local_addr().unwrap(), Duration::from_millis(300));
    let started = Instant::now();
    assert!(gw.map(22000, Duration::from_secs(60)).is_err());
    assert!(started.elapsed() < Duration::from_secs(3));
}

/// A router that speaks just enough `UPnP`: the description and three actions.
fn fake_upnp_router() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let actions = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&actions);
    std::thread::spawn(move || {
        listener.set_nonblocking(false).unwrap();
        for stream in listener.incoming().take(12) {
            let Ok(mut tcp) = stream else { break };
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = tcp.read(&mut buf) {
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let want = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if body.len() >= want {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&raw).to_string();
            let reply = if text.starts_with("GET /desc.xml") {
                "<root><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ctl</controlURL></service></root>".to_string()
            } else if text.contains("#GetExternalIPAddress") {
                seen.lock().unwrap().push("ip".into());
                "<r><NewExternalIPAddress>203.0.113.9</NewExternalIPAddress></r>".into()
            } else if text.contains("#AddPortMapping") {
                assert!(text.contains("<NewInternalPort>22000</NewInternalPort>"));
                assert!(text.contains("<NewLeaseDuration>600</NewLeaseDuration>"));
                seen.lock().unwrap().push("add".into());
                "<r/>".into()
            } else if text.contains("#DeletePortMapping") {
                seen.lock().unwrap().push("delete".into());
                "<r/>".into()
            } else {
                "<r/>".into()
            };
            let _ = write!(
                tcp,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    (format!("http://127.0.0.1:{port}/desc.xml"), actions)
}

#[test]
fn upnp_maps_and_removes_a_port_through_soap() {
    let (location, actions) = fake_upnp_router();
    let gw = Upnp::new(location, T);
    let m = gw.map(22000, Duration::from_secs(600)).unwrap();
    assert_eq!(m.external_port, 22000);
    assert_eq!(m.external_ip, Some("203.0.113.9".parse().unwrap()));
    gw.unmap(&m).unwrap();
    assert_eq!(*actions.lock().unwrap(), ["ip", "add", "delete"]);
}

// ---- a node and a fake gateway -------------------------------------------------------

#[derive(Debug, Default)]
struct FakeGateway {
    maps: AtomicUsize,
    unmaps: AtomicUsize,
    fail: AtomicBool,
}

impl Gateway for FakeGateway {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn map(&self, internal_port: u16, _lease: Duration) -> Result<Mapping> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(crate::Error::Config("no router here".into()));
        }
        self.maps.fetch_add(1, Ordering::SeqCst);
        Ok(Mapping {
            internal_port,
            external_port: 40001,
            external_ip: Some("203.0.113.5".parse().unwrap()),
            lease: Duration::from_millis(400),
            protocol: "fake",
        })
    }
    fn unmap(&self, _m: &Mapping) -> Result<()> {
        self.unmaps.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Debug)]
struct FakeFinder {
    gateway: Arc<FakeGateway>,
    finds: AtomicUsize,
}

impl GatewayFinder for FakeFinder {
    fn find(&self) -> Vec<Arc<dyn Gateway>> {
        self.finds.fetch_add(1, Ordering::SeqCst);
        vec![self.gateway.clone()]
    }
}

fn fake_nat() -> (NatConfig, Arc<FakeFinder>) {
    let finder = Arc::new(FakeFinder {
        gateway: Arc::new(FakeGateway::default()),
        finds: AtomicUsize::new(0),
    });
    let config = NatConfig {
        finder: Some(finder.clone()),
        ..NatConfig::default()
    };
    (config, finder)
}

fn other_device() -> DeviceId {
    Identity::generate().unwrap().device_id()
}

#[test]
fn the_mapped_port_is_announced_renewed_and_removed_at_stop() {
    let (nat, finder) = fake_nat();
    let disco = Arc::new(FakeDiscovery::default());
    let ida = Identity::generate().unwrap();
    let a_id = ida.device_id();
    let mut c = config(ida, vec![Peer::new(other_device(), "x")]);
    c.nat = Some(nat);
    c.discovery = Some(discovery_config(&disco));
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(&n, &mut log, |e| matches!(e, NodeEvent::PortMapped { .. }));
    assert_eq!(n.mapped_address().unwrap().to_string(), "203.0.113.5:40001");
    wait_until(|| {
        disco
            .table
            .lock()
            .unwrap()
            .get(&a_id)
            .is_some_and(|l| l.iter().any(|a| a == "tcp://203.0.113.5:40001"))
    });
    // The lease is 400 ms: renewal at half of it, at least once more.
    wait_until(|| finder.gateway.maps.load(Ordering::SeqCst) >= 2);
    n.stop();
    assert_eq!(finder.gateway.unmaps.load(Ordering::SeqCst), 1);
}

#[test]
fn a_router_that_refuses_is_reported_once_and_does_no_harm() {
    let (nat, finder) = fake_nat();
    finder.gateway.fail.store(true, Ordering::SeqCst);
    let mut c = config(
        Identity::generate().unwrap(),
        vec![Peer::new(other_device(), "x")],
    );
    c.nat = Some(nat);
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(&n, &mut log, |e| {
        matches!(e, NodeEvent::PortMapFailed { .. })
    });
    assert!(n.mapped_address().is_none());
    assert!(n.listen_port().is_some());
}

// ---- fakes for local discovery and the relay pool ---------------------------------------

#[derive(Debug, Default)]
struct FakeLocal {
    sent: AtomicUsize,
    inbox: Mutex<VecDeque<(Vec<u8>, IpAddr)>>,
}

impl LocalTransport for FakeLocal {
    fn send(&self, _packet: &[u8]) -> Result<()> {
        self.sent.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn recv(&self, wait: Duration) -> Result<Option<(Vec<u8>, IpAddr)>> {
        if let Some(item) = self.inbox.lock().unwrap().pop_front() {
            return Ok(Some(item));
        }
        std::thread::sleep(wait.min(Duration::from_millis(20)));
        Ok(None)
    }
}

#[derive(Debug, Default)]
struct FakeMdns {
    starts: AtomicUsize,
    found: Mutex<VecDeque<Found>>,
    denied: AtomicBool,
}

struct FakeSession(Arc<FakeMdns>);

impl MdnsSession for FakeSession {
    fn next(&mut self, wait: Duration) -> Option<Found> {
        if let Some(f) = self.0.found.lock().unwrap().pop_front() {
            return Some(f);
        }
        std::thread::sleep(wait.min(Duration::from_millis(20)));
        None
    }
    fn denied(&self) -> bool {
        self.0.denied.load(Ordering::SeqCst)
    }
}

#[derive(Debug)]
struct MdnsHandle(Arc<FakeMdns>);

impl MdnsTransport for MdnsHandle {
    fn start(&self, advert: &Advert) -> Result<Box<dyn MdnsSession>> {
        assert!(advert.port != 0);
        self.0.starts.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FakeSession(Arc::clone(&self.0))))
    }
}

fn announce_packet(device: DeviceId, port: u16) -> Vec<u8> {
    local_discovery::encode(&Announce {
        id: device.as_bytes().to_vec(),
        addresses: vec![format!("tcp://:{port}")],
        instance_id: 77,
    })
}

fn local_with(fake: &Arc<FakeLocal>) -> LocalDiscoveryConfig {
    LocalDiscoveryConfig {
        interval: Duration::from_millis(200),
        transport: Some(fake.clone()),
    }
}

#[test]
fn a_node_with_no_peers_contacts_nothing_at_all() {
    let (nat, finder) = fake_nat();
    let disco = Arc::new(FakeDiscovery::default());
    let local_fake = Arc::new(FakeLocal::default());
    let mdns_fake = Arc::new(FakeMdns::default());
    let mut c = NodeConfig::new(Identity::generate().unwrap(), "lonely", Vec::new());
    c.listen_port = Some(0);
    c.tuning = super::fast();
    c.nat = Some(nat);
    c.discovery = Some(discovery_config(&disco));
    c.local_discovery = Some(local_with(&local_fake));
    c.mdns = Some(MdnsConfig {
        transport: Some(Arc::new(MdnsHandle(mdns_fake.clone()))),
    });
    c.relay = Some(RelayConfig {
        pool: Some(RelayPool {
            transport: Some(Arc::new(NeverPool)),
            ..RelayPool::public()
        }),
        ..RelayConfig::new(Vec::new())
    });
    let n = start(c, &Recorder::arc());
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(finder.finds.load(Ordering::SeqCst), 0);
    assert_eq!(disco.announces.load(Ordering::SeqCst), 0);
    assert_eq!(disco.lookups.load(Ordering::SeqCst), 0);
    assert_eq!(local_fake.sent.load(Ordering::SeqCst), 0);
    assert_eq!(mdns_fake.starts.load(Ordering::SeqCst), 0);
    n.stop();
}

#[derive(Debug)]
struct NeverPool;
impl PoolTransport for NeverPool {
    fn fetch(&self, _url: &str) -> Result<Vec<u8>> {
        panic!("the pool must not be asked when there are no peers");
    }
}

#[test]
fn a_peer_heard_on_the_broadcast_is_dialled_and_an_unknown_one_is_ignored() {
    let (idb, ida) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let (hb, ha) = (Recorder::arc(), Recorder::arc());
    let b = start(config(idb, vec![Peer::new(a_id, "a")]), &hb);
    let stranger = other_device();
    let fake = Arc::new(FakeLocal::default());
    {
        let mut inbox = fake.inbox.lock().unwrap();
        inbox.push_back((announce_packet(stranger, 1), "127.0.0.1".parse().unwrap()));
        inbox.push_back((
            announce_packet(b_id, b.listen_port().unwrap()),
            "127.0.0.1".parse().unwrap(),
        ));
    }
    let mut c = config(ida, vec![Peer::new(b_id, "b")]);
    c.local_discovery = Some(local_with(&fake));
    let a = start(c, &ha);
    let mut log = Vec::new();
    wait_connected(&a, &b, &mut log);
    log.extend(std::iter::from_fn(|| a.events().try_recv().ok()));
    assert!(log.iter().any(|e| matches!(e, NodeEvent::FoundLocally { peer, how, .. } if *peer == b_id && how == "broadcast")));
    assert!(
        !log.iter()
            .any(|e| matches!(e, NodeEvent::FoundLocally { peer, .. } if *peer == stranger))
    );
    assert!(fake.sent.load(Ordering::SeqCst) >= 1, "we announce too");
}

#[test]
fn a_peer_found_by_mdns_is_dialled_and_an_unknown_one_is_ignored() {
    let (idb, ida) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let (hb, ha) = (Recorder::arc(), Recorder::arc());
    let b = start(config(idb, vec![Peer::new(a_id, "a")]), &hb);
    let fake = Arc::new(FakeMdns::default());
    let loopback: IpAddr = "127.0.0.1".parse().unwrap();
    {
        let mut found = fake.found.lock().unwrap();
        found.push_back(Found {
            device: other_device(),
            addresses: vec![loopback],
            port: 1,
            name: None,
        });
        found.push_back(Found {
            device: b_id,
            addresses: vec![loopback],
            port: b.listen_port().unwrap(),
            name: None,
        });
    }
    let mut c = config(ida, vec![Peer::new(b_id, "b")]);
    c.mdns = Some(MdnsConfig {
        transport: Some(Arc::new(MdnsHandle(fake.clone()))),
    });
    let a = start(c, &ha);
    let mut log = Vec::new();
    wait_connected(&a, &b, &mut log);
    log.extend(std::iter::from_fn(|| a.events().try_recv().ok()));
    assert!(
        log.iter()
            .any(|e| matches!(e, NodeEvent::FoundLocally { how, .. } if how == "mDNS"))
    );
    assert_eq!(
        log.iter()
            .filter(|e| matches!(e, NodeEvent::FoundLocally { .. }))
            .count(),
        1,
        "only the device of the peer table"
    );
    assert_eq!(fake.starts.load(Ordering::SeqCst), 1);
}

#[test]
fn a_new_sighting_of_the_same_address_wakes_a_dialer_asleep_in_its_backoff() {
    let (idb, ida) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let port = super::net_tests::free_port();
    let loopback: IpAddr = "127.0.0.1".parse().unwrap();
    let found = || Found {
        device: b_id,
        addresses: vec![loopback],
        port,
        name: None,
    };
    let fake = Arc::new(FakeMdns::default());
    fake.found.lock().unwrap().push_back(found());
    let mut c = config(ida, vec![Peer::new(b_id, "b")]);
    c.tuning.backoff_start = Duration::from_secs(4);
    c.tuning.backoff_max = Duration::from_secs(30);
    c.mdns = Some(MdnsConfig {
        transport: Some(Arc::new(MdnsHandle(fake.clone()))),
    });
    let a = start(c, &Recorder::arc());
    // Nobody listens on `port` yet: the dial fails and the dialer sleeps.
    std::thread::sleep(Duration::from_millis(600));
    let mut cb = config(idb, vec![Peer::new(a_id, "a")]);
    cb.listen_port = Some(port);
    let b = start(cb, &Recorder::arc());
    let at = Instant::now();
    fake.found.lock().unwrap().push_back(found());
    let mut log = Vec::new();
    wait_connected(&a, &b, &mut log);
    assert!(
        at.elapsed() < Duration::from_secs(3),
        "the same address heard again must not wait out the 4 s pause: {:?}",
        at.elapsed()
    );
}

#[test]
fn a_refused_local_network_is_told_once_and_its_return_too() {
    let fake = Arc::new(FakeMdns::default());
    fake.denied.store(true, Ordering::SeqCst);
    let mut c = config(
        Identity::generate().unwrap(),
        vec![Peer::new(other_device(), "b")],
    );
    c.mdns = Some(MdnsConfig {
        transport: Some(Arc::new(MdnsHandle(fake.clone()))),
    });
    let n = start(c, &Recorder::arc());
    let denied =
        |e: &NodeEvent| matches!(e, NodeEvent::LocalAccess { how, denied: true } if how == "mDNS");
    let mut log = Vec::new();
    wait_event(&n, &mut log, denied);
    std::thread::sleep(Duration::from_millis(300));
    log.extend(std::iter::from_fn(|| n.events().try_recv().ok()));
    assert_eq!(log.iter().filter(|e| denied(e)).count(), 1, "told once");
    fake.denied.store(false, Ordering::SeqCst);
    wait_event(&n, &mut log, |e| {
        matches!(e, NodeEvent::LocalAccess { denied: false, .. })
    });
    n.stop();
}

#[derive(Debug)]
struct PoolDoc(String);
impl PoolTransport for PoolDoc {
    fn fetch(&self, _url: &str) -> Result<Vec<u8>> {
        Ok(self.0.clone().into_bytes())
    }
}

#[derive(Debug)]
struct AllFast;
impl RelayProber for AllFast {
    fn latency(&self, _s: &RelayServer, _t: Duration) -> Option<Duration> {
        Some(Duration::from_millis(1))
    }
}

#[test]
fn a_relay_from_the_pool_is_joined_when_there_are_peers() {
    let relay = fake_relay();
    let doc = format!(
        r#"{{"relays":[{{"url":"relay://127.0.0.1:{}/"}}]}}"#,
        relay.port
    );
    let mut r = RelayConfig {
        pool: Some(RelayPool {
            transport: Some(Arc::new(PoolDoc(doc))),
            prober: Some(Arc::new(AllFast)),
            ..RelayPool::public()
        }),
        ..RelayConfig::new(Vec::new())
    };
    r.transport = Some(Arc::new(FakeRelayTransport { port: relay.port }));
    let mut c = config(
        Identity::generate().unwrap(),
        vec![Peer::new(other_device(), "x")],
    );
    c.relay = Some(r);
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(&n, &mut log, |e| matches!(e, NodeEvent::RelayJoined { .. }));
    assert!(n.relay_address().unwrap().starts_with("relay://127.0.0.1:"));
}

// ---- runtime changes ----------------------------------------------------------------------

#[test]
fn peers_can_be_added_and_removed_while_the_node_runs() {
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let (ha, hb) = (Recorder::arc(), Recorder::arc());
    // a listens where the system says (a port picked beforehand could be
    // taken by a test running beside), and b dials it there.
    let mut ca = config(ida, Vec::new());
    ca.listen_port = Some(0);
    let a = start(ca, &ha);
    let b = start(
        config(
            idb,
            vec![Peer::new(a_id, "a").with_addresses(vec![local(a.listen_port().unwrap())])],
        ),
        &hb,
    );
    assert_eq!(a.connected_peers().len(), 0);
    assert!(a.add_peer(Peer::new(a_id, "self")).is_err());
    a.add_peer(Peer::new(b_id, "b").with_addresses(vec![local(b.listen_port().unwrap())]))
        .unwrap();
    wait_until(|| a.connected_peers() == vec![b_id] && b.connected_peers() == vec![a_id]);
    assert_eq!(a.peers().len(), 1);
    a.remove_peer(b_id);
    wait_until(|| a.connected_peers().is_empty());
    assert_eq!(a.peers().len(), 0);
    // Not dialled again, and a connection from it is refused now.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(a.connected_peers().len(), 0);
    let mut log = Vec::new();
    wait_event(
        &a,
        &mut log,
        |e| matches!(e, NodeEvent::PendingDevice { device, .. } if *device == b_id),
    );
}

#[test]
fn a_folder_added_to_a_live_node_reaches_the_peer_without_a_restart() {
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let a_id = ida.device_id();
    let (ha, hb) = (Recorder::arc(), Recorder::arc());
    let mut cb = config(idb, vec![Peer::new(a_id, "a")]);
    cb.folders = Vec::new();
    let b = start(cb, &hb);
    let b_id = b_identity(&b);
    let mut ca = config(
        ida,
        vec![Peer::new(b_id, "b").with_addresses(vec![local(b.listen_port().unwrap())])],
    );
    ca.folders = Vec::new();
    let a = start(ca, &ha);
    wait_until(|| a.connected_peers().len() == 1 && b.connected_peers().len() == 1);
    let mut only_b = SharedFolder::new("music", "Music");
    only_b.devices = vec![b_id];
    a.add_folder(only_b);
    wait_until(|| {
        hb.received.lock().unwrap().iter().any(|m| {
            matches!(m, Message::ClusterConfig(cc) if cc.folders.iter().any(|f| f.id == "music"))
        })
    });
    // A folder offered to another device only is not announced to B.
    let mut hidden = SharedFolder::new("hidden", "Hidden");
    hidden.devices = vec![other_device()];
    a.add_folder(hidden);
    std::thread::sleep(Duration::from_millis(400));
    let all_ids: Vec<String> = hb
        .received
        .lock()
        .unwrap()
        .iter()
        .filter_map(|m| match m {
            Message::ClusterConfig(cc) => {
                Some(cc.folders.iter().map(|f| f.id.clone()).collect::<Vec<_>>())
            }
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!all_ids.iter().any(|i| i == "hidden"), "{all_ids:?}");
    a.remove_folder("music");
    wait_until(|| {
        let got = hb.received.lock().unwrap();
        let last = got.iter().rev().find_map(|m| match m {
            Message::ClusterConfig(cc) => Some(cc.clone()),
            _ => None,
        });
        last.is_some_and(|cc| !cc.folders.iter().any(|f| f.id == "music"))
    });
}

fn b_identity(node: &crate::Node) -> DeviceId {
    node.device_id()
}

// ---- IPv6 and the relay upgrade ------------------------------------------------------------

#[test]
fn the_listener_takes_ipv6_and_ipv4() {
    // Where the system has no IPv6 loopback the node listens on IPv4 only.
    if TcpListener::bind("[::1]:0").is_err() {
        return;
    }
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let a_id = ida.device_id();
    let b = start(config(idb, vec![Peer::new(a_id, "a")]), &Recorder::arc());
    let port = b.listen_port().unwrap();
    // A plain TCP connect works on both families (the TLS handshake then fails
    // for lack of a client, which is fine here).
    assert!(TcpStream::connect(("::1", port)).is_ok());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
    // And a real node reaches it over IPv6.
    let b_id = b_identity(&b);
    let mut ca = config(
        ida,
        vec![Peer::new(b_id, "b").with_addresses(vec![format!("[::1]:{port}")])],
    );
    ca.listen_port = None;
    let a = start(ca, &Recorder::arc());
    wait_until(|| a.connected_peers() == vec![b_id]);
}

#[test]
fn a_relayed_connection_moves_to_a_direct_path_when_one_appears() {
    let relay = fake_relay();
    let disco = Arc::new(FakeDiscovery::default());
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    // B listens and holds a relay; A first knows only the relay address.
    let mut cb = config(idb, vec![Peer::new(a_id, "a")]);
    cb.discovery = Some(discovery_config(&disco));
    cb.relay = Some(relay_config(relay.port, true));
    let (ha, hb) = (Recorder::arc(), Recorder::arc());
    let b = start(cb, &hb);
    let mut log = Vec::new();
    wait_event(&b, &mut log, |e| matches!(e, NodeEvent::RelayJoined { .. }));
    let relay_url = b.relay_address().unwrap();
    let mut ca = config(
        ida,
        vec![Peer::new(b_id, "b").with_addresses(vec![relay_url.clone()])],
    );
    ca.listen_port = None;
    ca.relay = Some(relay_config(relay.port, false));
    let a = start(ca, &ha);
    wait_connected(&a, &b, &mut log);
    wait_until(|| {
        matches!(
            ha.seen.lock().unwrap().last().map(|s| s.route.clone()),
            Some(Route::Relay { .. })
        )
    });
    // Now a direct address is learned: the dialler upgrades on its own.
    a.add_peer(
        Peer::new(b_id, "b").with_addresses(vec![relay_url, local(b.listen_port().unwrap())]),
    )
    .unwrap();
    wait_event(&a, &mut log, |e| matches!(e, NodeEvent::Upgraded { .. }));
    wait_until(|| {
        matches!(
            ha.seen.lock().unwrap().last().map(|s| s.route.clone()),
            Some(Route::Direct { .. })
        )
    });
    assert_eq!(a.connected_peers(), vec![b_id]);
    // A relayed connection never replaces a direct one.
    std::thread::sleep(Duration::from_millis(800));
    assert!(matches!(
        ha.seen.lock().unwrap().last().unwrap().route,
        Route::Direct { .. }
    ));
}
