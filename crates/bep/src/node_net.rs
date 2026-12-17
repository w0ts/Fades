//! The threads of a node: listener, one dialer per peer, the discovery
//! announcer, the relay holder, the port mapper. They live until the node's
//! stop flag is set. Everything that reaches the network beyond a typed peer
//! address waits while the peer table is empty and the node is not
//! discoverable.

use std::net::{Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};

use crate::config::CancelToken;
use crate::device_id::DeviceId;
use crate::discovery::{self, DiscoveryConfig, DiscoveryTransport};
use crate::discovery_http::HttpsTransport;
use crate::node::{NodeEvent, Route, Shared};
use crate::peers::{Candidate, Peer, candidates};
use crate::relay::{self, Invitation, RelayConfig, RelayServer, RelayTransport, TlsRelayTransport};
use crate::tls::{self, Io};
use crate::{Error, Result, node_conn, session};

/// Connections still in their handshake that may exist at once.
const MAX_PENDING: usize = 64;
/// How long a mapped port is assumed valid when the router gives no lease.
/// The longest pause between dials to a device that was heard on this network.
const LAN_BACKOFF_MAX: Duration = Duration::from_secs(5);
const HINT_TTL: Duration = Duration::from_secs(600);

pub(crate) fn discovery_transport(config: &DiscoveryConfig) -> Arc<dyn DiscoveryTransport> {
    config
        .transport
        .clone()
        .unwrap_or_else(|| Arc::new(HttpsTransport::default()))
}

pub(crate) fn relay_transport(config: &RelayConfig) -> Arc<dyn RelayTransport> {
    config
        .transport
        .clone()
        .unwrap_or_else(|| Arc::new(TlsRelayTransport::default()))
}

pub(crate) fn sleep_unless_stopped(cancel: &CancelToken, total: Duration) -> bool {
    let end = Instant::now() + total;
    while Instant::now() < end {
        if cancel.is_cancelled() {
            return false;
        }
        std::thread::sleep(
            Duration::from_millis(25).min(end.saturating_duration_since(Instant::now())),
        );
    }
    !cancel.is_cancelled()
}

/// Sleeps for a peer's dialer: ends early (false) when the node stops, the
/// peer is removed, or new local addresses arrived (`true` returned for the
/// last case after the early end, so the caller dials again at once).
fn sleep_for_peer(shared: &Shared, peer: DeviceId, total: Duration) -> bool {
    let epoch = shared.hint_epoch.load(Ordering::SeqCst);
    let end = Instant::now() + total;
    while Instant::now() < end {
        if shared.stopping() || shared.peer(peer).is_none() {
            return false;
        }
        if shared.hint_epoch.load(Ordering::SeqCst) != epoch {
            return true;
        }
        std::thread::sleep(
            Duration::from_millis(25).min(end.saturating_duration_since(Instant::now())),
        );
    }
    true
}

/// Waits until the peer table has a peer or the node is discoverable (or
/// the node stops). False on stop.
pub(crate) fn wait_for_peers(shared: &Shared) -> bool {
    while !shared.reaching_out() {
        if !sleep_unless_stopped(&shared.cancel, Duration::from_millis(50)) {
            return false;
        }
    }
    !shared.stopping()
}

// ---- listening -------------------------------------------------------------

/// One dual-stack socket when the system has IPv6 and it is wanted, else
/// IPv4 only.
fn bind_listener(port: u16, ipv6: bool) -> std::io::Result<TcpListener> {
    if ipv6 {
        // Some systems let a dual-stack socket and an IPv4-only socket share
        // a port: look for an IPv4 listener first.
        if port != 0 {
            drop(TcpListener::bind(("0.0.0.0", port))?);
        }
        let dual = (|| {
            let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
            socket.set_only_v6(false)?;
            socket.set_reuse_address(true)?;
            socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
            socket.listen(128)?;
            Ok::<_, std::io::Error>(TcpListener::from(socket))
        })();
        if let Ok(listener) = dual {
            return Ok(listener);
        }
    }
    TcpListener::bind(("0.0.0.0", port))
}

pub(crate) fn start_listener(shared: &Arc<Shared>, port: u16) -> Result<()> {
    let listener = bind_listener(port, shared.ipv6).map_err(|e| {
        Error::Config(format!(
            "cannot listen on port {port} ({e}): is another sync program using it? Choose another port"
        ))
    })?;
    listener.set_nonblocking(true)?;
    let actual = listener.local_addr()?.port();
    if let Ok(mut slot) = shared.listen_port.lock() {
        *slot = Some(actual);
    }
    shared.emit(NodeEvent::Listening { port: actual });
    shared.spawn("listen", move |shared| {
        while !shared.stopping() {
            match listener.accept() {
                Ok((tcp, addr)) => {
                    if shared.pending.load(Ordering::SeqCst) >= MAX_PENDING {
                        continue;
                    }
                    shared.pending.fetch_add(1, Ordering::SeqCst);
                    let addr = SocketAddr::new(addr.ip().to_canonical(), addr.port());
                    shared.spawn("incoming", move |shared| serve_incoming(shared, tcp, addr));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => {
                    shared.emit(NodeEvent::Error(format!("accepting a connection: {e}")));
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
    });
    Ok(())
}

fn serve_incoming(shared: &Arc<Shared>, tcp: TcpStream, addr: SocketAddr) {
    let secured = tcp
        .set_nonblocking(false)
        .map_err(Error::Io)
        .and_then(|()| {
            tls::accept(
                &shared.identity,
                tcp,
                shared.tuning.handshake_timeout,
                &|| shared.stopping(),
            )
        });
    shared.pending.fetch_sub(1, Ordering::SeqCst);
    let (io, id) = match secured {
        Ok(found) => found,
        Err(e) => {
            if !shared.stopping() {
                shared.emit(NodeEvent::Error(format!(
                    "incoming connection from {addr}: {e}"
                )));
            }
            return;
        }
    };
    let Some(peer) = shared.peer(id) else {
        node_conn::refuse_unknown(shared, io, id, addr.to_string());
        return;
    };
    let route = Route::Direct {
        addr: addr.to_string(),
        incoming: true,
    };
    let _ = node_conn::run(shared, io, &peer, route, false);
}

// ---- dialing ---------------------------------------------------------------

pub(crate) fn start_dialers(shared: &Arc<Shared>) {
    ensure_dialers(shared);
}

/// Starts a dialer for every peer that has none yet.
pub(crate) fn ensure_dialers(shared: &Arc<Shared>) {
    for peer in shared.peer_list() {
        let fresh = shared
            .dialers
            .lock()
            .is_ok_and(|mut d| d.insert(peer.device_id));
        if fresh {
            let id = peer.device_id;
            shared.spawn("dial", move |shared| {
                dial_loop(shared, id);
                if let Ok(mut d) = shared.dialers.lock() {
                    d.remove(&id);
                }
            });
        }
    }
}

fn dial_loop(shared: &Arc<Shared>, id: DeviceId) {
    let start = shared.tuning.backoff_start;
    let mut pause = start;
    let mut last_upgrade = Instant::now();
    let mut was_connected = false;
    while !shared.stopping() {
        let Some(peer) = shared.peer(id) else {
            return;
        };
        if let Some(relayed) = shared.connection_kind(id) {
            was_connected = true;
            if relayed && last_upgrade.elapsed() >= shared.tuning.upgrade_interval {
                last_upgrade = Instant::now();
                // A direct path may exist now; a failure here is silent.
                let _ = dial_once(shared, &peer, true);
            }
            sleep_for_peer(shared, id, Duration::from_millis(100));
            continue;
        }
        if was_connected {
            // A connection that ended: a short pause before dialling again.
            was_connected = false;
            if !sleep_for_peer(shared, id, start) {
                return;
            }
            continue;
        }
        last_upgrade = Instant::now();
        match dial_once(shared, &peer, false) {
            Ok(()) => pause = start,
            Err(Error::Cancelled) => return,
            Err(e) => {
                shared.emit(NodeEvent::DialFailed {
                    peer: id,
                    reason: e.to_string(),
                    retry_in_secs: pause.as_secs(),
                });
                if !sleep_for_peer(shared, id, pause) {
                    return;
                }
                // A device heard on this network is close: do not back off
                // for minutes, a short drop would read as "not connected".
                let cap = if shared.hints_for(id).is_empty() {
                    shared.tuning.backoff_max
                } else {
                    shared.tuning.backoff_max.min(LAN_BACKOFF_MAX)
                };
                pause = (pause * 2).min(cap);
            }
        }
    }
}

/// The addresses to try for a peer, nearest first: heard on the local
/// network, typed, then what global discovery knows.
fn addresses_for(shared: &Shared, peer: &Peer, direct_only: bool) -> Vec<Candidate> {
    let mut all = shared.hints_for(peer.device_id);
    all.extend(peer.addresses.clone());
    if peer.wants_lookup() {
        all.extend(lookup_addresses(shared, peer.device_id));
    }
    let mut found = candidates(&all);
    if shared.relay.is_none() || direct_only {
        found.retain(|c| matches!(c, Candidate::Direct(_)));
    }
    found
}

fn lookup_addresses(shared: &Shared, device: DeviceId) -> Vec<String> {
    let (Some(config), Some(transport)) = (&shared.discovery, &shared.discovery_transport) else {
        return Vec::new();
    };
    if !config.lookup {
        return Vec::new();
    }
    let mut found = Vec::new();
    for server in config.servers.iter().filter(|s| s.lookup) {
        match discovery::lookup(transport.as_ref(), server, &shared.identity, device) {
            Ok(list) => {
                shared.emit(NodeEvent::LookedUp {
                    peer: device,
                    server: server.to_string(),
                    addresses: list.clone(),
                });
                found.extend(list);
            }
            Err(e) => shared.emit(NodeEvent::DiscoveryFailed {
                server: server.to_string(),
                reason: e.to_string(),
            }),
        }
    }
    found
}

fn tls_by_role(
    shared: &Shared,
    tcp: TcpStream,
    server_socket: bool,
    expected: DeviceId,
) -> Result<Box<dyn Io>> {
    if server_socket {
        let (io, found) = tls::accept(
            &shared.identity,
            tcp,
            shared.tuning.handshake_timeout,
            &|| shared.stopping(),
        )?;
        if found == expected {
            Ok(io)
        } else {
            Err(Error::WrongDevice { expected, found })
        }
    } else {
        tls::connect(
            &shared.identity,
            expected,
            tcp,
            shared.tuning.handshake_timeout,
        )
    }
}

fn dial_relay(
    shared: &Shared,
    server: &RelayServer,
    peer: DeviceId,
) -> Result<(Box<dyn Io>, Route)> {
    let transport = shared
        .relay_transport
        .as_ref()
        .ok_or_else(|| Error::Config("relays are not switched on".into()))?;
    let invitation = relay::request_session(
        transport.as_ref(),
        server,
        &shared.identity,
        peer,
        &shared.cancel,
    )?;
    let tcp = relay::join_session(transport.as_ref(), server, &invitation, &shared.cancel)?;
    let io = tls_by_role(shared, tcp, invitation.server_socket, peer)?;
    Ok((
        io,
        Route::Relay {
            relay: server.url(),
            incoming: false,
        },
    ))
}

fn dial_direct(shared: &Shared, peer: &Peer, addr: &str) -> Result<(Box<dyn Io>, Route)> {
    let tcp = session::connect_tcp(addr, shared.tuning.connect_timeout)?;
    let io = tls::connect(
        &shared.identity,
        peer.device_id,
        tcp,
        shared.tuning.handshake_timeout,
    )?;
    Ok((
        io,
        Route::Direct {
            addr: addr.to_string(),
            incoming: false,
        },
    ))
}

/// The start of the reason given when a peer has no address at all.
pub const NO_ADDRESS: &str = "no address known for this device yet";

/// Why a peer has no address, from what is switched on: the discovery
/// servers did not know it, it was not heard on this network.
fn no_address_reason(shared: &Shared) -> String {
    let lookup = shared.discovery.as_ref().is_some_and(|d| d.lookup);
    let local = shared.mdns.is_some() || shared.local_discovery.is_some();
    let why = match (lookup, local) {
        (true, true) => "the discovery servers do not know it and it was not heard on this network",
        (true, false) => "the discovery servers do not know it",
        (false, true) => "global discovery is off and it was not heard on this network",
        (false, false) => "global discovery and local discovery are off",
    };
    format!("{NO_ADDRESS}: {why}")
}

/// One round over the candidates. `Ok` once a connection was set up (it then
/// runs on a thread of its own) or one exists already. With `direct_only`
/// (the upgrade attempt) nothing is reported on failure.
fn dial_once(shared: &Arc<Shared>, peer: &Peer, direct_only: bool) -> Result<()> {
    let found = addresses_for(shared, peer, direct_only);
    if found.is_empty() {
        return Err(Error::Config(no_address_reason(shared)));
    }
    let mut last = None;
    for candidate in found {
        if shared.stopping() {
            return Err(Error::Cancelled);
        }
        if shared.peer(peer.device_id).is_none() {
            return Err(Error::Cancelled);
        }
        if !direct_only && shared.is_connected(peer.device_id) {
            return Ok(());
        }
        let attempt = match &candidate {
            Candidate::Direct(addr) => {
                if !direct_only {
                    shared.emit(NodeEvent::Dialing {
                        peer: peer.device_id,
                        addr: addr.clone(),
                    });
                }
                dial_direct(shared, peer, addr)
            }
            Candidate::Relay(server) => {
                shared.emit(NodeEvent::Dialing {
                    peer: peer.device_id,
                    addr: server.url(),
                });
                dial_relay(shared, server, peer.device_id)
            }
        };
        match attempt {
            Ok((io, route)) => {
                return match node_conn::establish(shared, io, peer, route, true) {
                    Ok(Some(est)) => {
                        shared.spawn("conn", move |shared| {
                            let _ = node_conn::serve(shared, est);
                        });
                        Ok(())
                    }
                    Ok(None) => Ok(()),
                    Err(Error::Cancelled) => Err(Error::Cancelled),
                    Err(e) => Err(e),
                };
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| Error::Config("no address worked".into())))
}

// ---- discovery announcements ---------------------------------------------------

pub(crate) fn start_discovery(shared: &Arc<Shared>) {
    let wanted = shared
        .discovery
        .as_ref()
        .is_some_and(|d| d.announce && d.servers.iter().any(|s| s.announce));
    if wanted {
        shared.spawn("announce", announce_loop);
    }
}

pub(crate) fn our_addresses(shared: &Shared) -> Vec<String> {
    let mut list = Vec::new();
    if let Some(port) = shared.listen_port.lock().ok().and_then(|p| *p) {
        // An empty host: the server fills in the address it saw us on.
        list.push(format!("tcp://:{port}"));
    }
    if let Some(addr) = shared.mapped.lock().ok().and_then(|m| *m) {
        let text = match addr {
            SocketAddr::V4(a) => format!("tcp://{a}"),
            SocketAddr::V6(a) => format!("tcp://{a}"),
        };
        list.push(text);
    }
    if let Some(url) = shared.relay_url.lock().ok().and_then(|u| u.clone()) {
        list.push(url);
    }
    list
}

fn announce_loop(shared: &Arc<Shared>) {
    let (Some(config), Some(transport)) = (&shared.discovery, &shared.discovery_transport) else {
        return;
    };
    if !wait_for_peers(shared) {
        return;
    }
    let mut announced: Vec<String> = Vec::new();
    let mut next = Instant::now();
    while !shared.stopping() {
        let addresses = our_addresses(shared);
        let due = Instant::now() >= next;
        if !addresses.is_empty() && shared.reaching_out() && (due || addresses != announced) {
            let mut soonest = discovery::DEFAULT_REANNOUNCE;
            let mut failed = false;
            for server in config.servers.iter().filter(|s| s.announce) {
                match discovery::announce_once(
                    transport.as_ref(),
                    server,
                    &shared.identity,
                    &addresses,
                ) {
                    Ok(again) => {
                        soonest = soonest.min(again);
                        shared.emit(NodeEvent::DiscoveryAnnounced {
                            server: server.to_string(),
                            addresses: addresses.clone(),
                        });
                    }
                    Err(e) => {
                        failed = true;
                        shared.emit(NodeEvent::DiscoveryFailed {
                            server: server.to_string(),
                            reason: e.to_string(),
                        });
                    }
                }
            }
            announced = addresses;
            next = Instant::now()
                + if failed {
                    discovery::DEFAULT_RETRY
                } else {
                    soonest
                };
        }
        sleep_unless_stopped(&shared.cancel, Duration::from_millis(100));
    }
}

// ---- relay ---------------------------------------------------------------------

pub(crate) fn start_relay(shared: &Arc<Shared>) {
    let wanted = shared
        .relay
        .as_ref()
        .is_some_and(|r| r.listen && (!r.servers.is_empty() || r.pool.is_some()));
    if wanted {
        shared.spawn("relay", relay_loop);
    }
}

/// The relays to hold: the typed ones, else the pool's fastest.
fn relay_servers(shared: &Shared, config: &RelayConfig) -> Vec<RelayServer> {
    if !config.servers.is_empty() {
        return config.servers.clone();
    }
    let Some(pool) = &config.pool else {
        return Vec::new();
    };
    match pool.pick() {
        Ok(list) => list,
        Err(e) => {
            shared.emit(NodeEvent::RelayLost {
                reason: format!("relay pool: {e}"),
            });
            Vec::new()
        }
    }
}

fn relay_loop(shared: &Arc<Shared>) {
    let (Some(config), Some(transport)) = (&shared.relay, &shared.relay_transport) else {
        return;
    };
    if !wait_for_peers(shared) {
        return;
    }
    let mut pause = shared.tuning.backoff_start;
    let mut which = 0usize;
    let mut servers = relay_servers(shared, config);
    while !shared.stopping() {
        if servers.is_empty() {
            if !sleep_unless_stopped(&shared.cancel, pause) {
                return;
            }
            pause = (pause * 2).min(shared.tuning.backoff_max);
            servers = relay_servers(shared, config);
            continue;
        }
        let server = servers[which % servers.len()].clone();
        which += 1;
        let result = relay::hold_relay(
            transport.as_ref(),
            &server,
            &shared.identity,
            &shared.cancel,
            &mut || {
                pause = shared.tuning.backoff_start;
                if let Ok(mut url) = shared.relay_url.lock() {
                    *url = Some(server.url());
                }
                shared.emit(NodeEvent::RelayJoined {
                    relay: server.url(),
                });
            },
            &mut |invitation| {
                let server = server.clone();
                shared.spawn("relay-session", move |shared| {
                    serve_invitation(shared, &server, &invitation);
                });
            },
        );
        if let Ok(mut url) = shared.relay_url.lock() {
            *url = None;
        }
        match result {
            Err(Error::Cancelled) => return,
            Err(e) => shared.emit(NodeEvent::RelayLost {
                reason: e.to_string(),
            }),
            Ok(()) => {}
        }
        if !sleep_unless_stopped(&shared.cancel, pause) {
            return;
        }
        pause = (pause * 2).min(shared.tuning.backoff_max);
        if which.is_multiple_of(servers.len()) && config.servers.is_empty() {
            // A full round of the pool's picks failed: ask the pool again.
            servers = relay_servers(shared, config);
        }
    }
}

fn serve_invitation(shared: &Arc<Shared>, server: &RelayServer, invitation: &Invitation) {
    let Some(transport) = shared.relay_transport.as_ref() else {
        return;
    };
    // The invitation's sender is the relay's word; the TLS handshake checks
    // it. A device outside the table is greeted and refused like a direct
    // one, so it can be asked about.
    let joined = relay::join_session(transport.as_ref(), server, invitation, &shared.cancel)
        .and_then(|tcp| tls_by_role(shared, tcp, invitation.server_socket, invitation.from));
    let Some(peer) = shared.peer(invitation.from) else {
        if let Ok(io) = joined {
            node_conn::refuse_unknown(shared, io, invitation.from, server.url());
        }
        return;
    };
    match joined {
        Ok(io) => {
            let route = Route::Relay {
                relay: server.url(),
                incoming: true,
            };
            let _ = node_conn::run(shared, io, &peer, route, false);
        }
        Err(Error::Cancelled) => {}
        Err(e) => shared.emit(NodeEvent::Error(format!("relayed connection: {e}"))),
    }
}

// ---- port mapping ----------------------------------------------------------------

pub(crate) fn start_nat(shared: &Arc<Shared>) {
    if shared.nat.is_some() {
        shared.spawn("nat", nat_loop);
    }
}

fn nat_loop(shared: &Arc<Shared>) {
    let Some(config) = shared.nat.clone() else {
        return;
    };
    if !wait_for_peers(shared) {
        return;
    }
    let Some(port) = shared.listen_port.lock().ok().and_then(|p| *p) else {
        return;
    };
    let finder = config.finder();
    let mut current: Option<(Arc<dyn crate::nat::Gateway>, crate::nat::Mapping)> = None;
    let mut next = Instant::now();
    let mut failed_before = false;
    while !shared.stopping() {
        if Instant::now() >= next {
            let gateways = match &current {
                Some((g, _)) => vec![Arc::clone(g)],
                None => finder.find(),
            };
            match crate::nat::map_first(&gateways, port, config.lease) {
                Ok((gateway, mapping)) => {
                    next = Instant::now() + (mapping.lease / 2).max(Duration::from_secs(1));
                    let announced = mapping.announced();
                    if let Ok(mut slot) = shared.mapped.lock() {
                        *slot = announced;
                    }
                    shared.emit(NodeEvent::PortMapped {
                        protocol: mapping.protocol.to_string(),
                        address: announced.map_or_else(
                            || format!("port {}", mapping.external_port),
                            |a| a.to_string(),
                        ),
                    });
                    failed_before = false;
                    current = Some((gateway, mapping));
                }
                Err(e) => {
                    current = None;
                    if let Ok(mut slot) = shared.mapped.lock() {
                        *slot = None;
                    }
                    if !failed_before {
                        shared.emit(NodeEvent::PortMapFailed {
                            reason: e.to_string(),
                        });
                    }
                    failed_before = true;
                    next = Instant::now() + Duration::from_secs(300).min(config.lease);
                }
            }
        }
        sleep_unless_stopped(&shared.cancel, Duration::from_millis(50));
    }
    if let Some((gateway, mapping)) = current {
        // Best effort: the lease runs out by itself if the router is gone.
        let _ = gateway.unmap(&mapping);
    }
}

pub(crate) const fn hint_ttl() -> Duration {
    HINT_TTL
}
