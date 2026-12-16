use std::collections::HashMap;
use std::fmt;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};

use crate::core::{Core, Effect};
use crate::host_micros;
use crate::measure::{Measurement, Step};
use crate::plan::plan_sends;
use crate::report::{Failures, OnChange, Once, Step as At, hint, news, short, short_list};
use crate::wire::{self, Kind, NodeId};

pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 76, 78, 75);
pub const GROUP_V6: Ipv6Addr = Ipv6Addr::new(0xff12, 0, 0, 0, 0, 0, 0, 0x8080);
pub const PORT: u16 = 20808;
/// The unicast port Fades listens on and sends known peers to, where
/// multicast is not available: peers learn it from the sync connection.
pub const UNICAST_PORT: u16 = 20809;
const PERIOD: i64 = 250_000;
const MIN_GAP: i64 = 50_000;
const RESCAN: i64 = 5_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Addr {
    pub(crate) ip: IpAddr,
    pub(crate) scope: u32,
    /// The length of the interface's subnet prefix.
    pub(crate) prefix: u8,
}

impl Addr {
    fn group(self, port: u16) -> SocketAddr {
        match self.ip {
            IpAddr::V4(_) => SocketAddr::V4(SocketAddrV4::new(GROUP, port)),
            IpAddr::V6(_) => SocketAddr::V6(SocketAddrV6::new(GROUP_V6, port, 0, self.scope)),
        }
    }

    fn reach(self, to: SocketAddr) -> SocketAddr {
        match to {
            SocketAddr::V6(a) => {
                SocketAddr::V6(SocketAddrV6::new(*a.ip(), a.port(), 0, self.scope))
            }
            v4 @ SocketAddr::V4(_) => v4,
        }
    }
}

#[derive(Debug)]
struct Gateway {
    addr: Addr,
    unicast: UdpSocket,
    /// None where the system refuses multicast: discovery then runs on the
    /// known peers alone.
    multicast: Option<UdpSocket>,
    group_port: u16,
    measure: UdpSocket,
    last_send: i64,
    next_send: i64,
    measurements: Vec<Measurement>,
    failed: Failures,
}

/// A socket setup step that failed, with the step's name for the log.
#[derive(Debug)]
struct OpenError {
    step: &'static str,
    err: std::io::Error,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.step, self.err)
    }
}

impl From<std::io::Error> for OpenError {
    fn from(err: std::io::Error) -> Self {
        Self {
            step: "set up a socket",
            err,
        }
    }
}

fn at_step(step: &'static str) -> impl FnOnce(std::io::Error) -> OpenError {
    move |err| OpenError { step, err }
}

fn nonblocking(s: Socket) -> std::io::Result<UdpSocket> {
    let s: UdpSocket = s.into();
    s.set_nonblocking(true)?;
    Ok(s)
}

impl Gateway {
    fn open(addr: Addr, options: Options) -> Result<Self, OpenError> {
        let (unicast, multicast, measure) = match addr.ip {
            IpAddr::V4(a) => open_v4(a, options)?,
            IpAddr::V6(a) => open_v6(a, addr.scope, options)?,
        };
        if multicast.is_none() {
            log::info!(
                "link: multicast off on {}; unicast to known peers only",
                addr.ip
            );
        }
        Ok(Self {
            addr,
            unicast,
            multicast,
            group_port: options.group_port,
            measure,
            last_send: i64::MIN / 2,
            next_send: 0,
            measurements: Vec::new(),
            failed: Once::new(),
        })
    }

    fn measure_endpoint(&self) -> Option<SocketAddr> {
        self.measure.local_addr().ok()
    }

    fn send_state(&mut self, kind: Kind, core: &Core, to: SocketAddr, now: i64) {
        let m = wire::discovery(kind, core.node, Some(&core.state(self.measure_endpoint())));
        if m.len() < wire::MAX_MESSAGE {
            let to = self.addr.reach(to);
            let r = self.unicast.send_to(&m, to);
            self.note(("send", Some(to)), &r.map(|_| ()));
        }
        self.last_send = now;
    }

    fn send_group(&mut self, core: &Core, now: i64) {
        if self.multicast.is_some() {
            self.send_state(Kind::Alive, core, self.addr.group(self.group_port), now);
        }
    }

    fn byebye(&mut self, core: &Core, peers: &[SocketAddr]) {
        let m = wire::discovery(Kind::ByeBye, core.node, None);
        if self.multicast.is_some() {
            let _ = self.unicast.send_to(&m, self.addr.group(self.group_port));
        }
        for p in peers {
            let _ = self.unicast.send_to(&m, self.addr.reach(*p));
        }
    }

    fn note(&mut self, at: At, r: &std::io::Result<()>) {
        note(&mut self.failed, self.addr, at, r);
    }
}

/// Logs a failure once per step, destination and kind of error on an
/// interface; one that works again may be reported again if it fails later.
fn note(failed: &mut Failures, addr: Addr, at: At, r: &std::io::Result<()>) {
    if news(failed, at, r)
        && let Err(e) = r
    {
        let (step, to) = at;
        let to = to.map_or_else(String::new, |a| format!(" to {a}"));
        let (ip, kind) = (addr.ip, e.kind());
        log::warn!("link: {step}{to} on {ip}: {e} ({kind:?}){}", hint(kind));
    }
}

type Sockets = (UdpSocket, Option<UdpSocket>, UdpSocket);

/// The interfaces Link talks on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interfaces {
    All,
    /// The loopback one alone: nothing leaves this machine.
    Loopback,
    /// None: no socket is opened and no packet sent.
    Nowhere,
}

/// How the sockets are set up: tests use their own ports and no multicast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The port of the unicast socket, tried first; a taken port falls back
    /// to one the system picks, and the log says so. 0: always the system's.
    pub unicast_port: u16,
    /// Try the multicast group at all.
    pub multicast: bool,
    /// The multicast group's port: Link's own, or a test's.
    pub group_port: u16,
    pub interfaces: Interfaces,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            unicast_port: UNICAST_PORT,
            multicast: true,
            group_port: PORT,
            interfaces: Interfaces::All,
        }
    }
}

/// Binds the unicast socket to the wanted port, or to any port when that
/// one is taken.
fn bind_unicast(
    socket: &Socket,
    at: impl Fn(u16) -> SocketAddr,
    port: u16,
) -> Result<(), OpenError> {
    if port != 0 {
        match socket.bind(&at(port).into()) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::AddrInUse => {
                log::warn!("link: unicast port {port} is taken ({e}); using another one");
            }
            Err(e) => return Err(at_step("bind the unicast socket")(e)),
        }
    }
    socket
        .bind(&at(0).into())
        .map_err(at_step("bind the unicast socket"))
}

fn open_v4(addr: Ipv4Addr, options: Options) -> Result<Sockets, OpenError> {
    let loopback = addr.is_loopback();
    let multicast = if options.multicast {
        open_multicast_v4(addr, loopback, options.group_port)
            .map_err(|e| log::info!("link: multicast unavailable on {addr} ({e}); unicast only"))
            .ok()
    } else {
        None
    };
    let unicast = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    if multicast.is_some() {
        unicast.set_multicast_loop_v4(loopback)?;
        unicast.set_multicast_if_v4(&addr)?;
    }
    bind_unicast(
        &unicast,
        |p| SocketAddr::V4(SocketAddrV4::new(addr, p)),
        options.unicast_port,
    )?;
    let measure = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    measure.bind(&SocketAddr::V4(SocketAddrV4::new(addr, 0)).into())?;
    Ok((nonblocking(unicast)?, multicast, nonblocking(measure)?))
}

fn open_multicast_v4(addr: Ipv4Addr, loopback: bool, port: u16) -> Result<UdpSocket, OpenError> {
    let multicast = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    multicast.set_reuse_address(true)?;
    #[cfg(unix)]
    multicast.set_reuse_port(true)?;
    multicast.set_broadcast(!loopback)?;
    multicast.set_multicast_loop_v4(loopback)?;
    multicast.set_multicast_if_v4(&addr)?;
    multicast
        .bind(&SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)).into())
        .map_err(at_step("bind the multicast port"))?;
    multicast
        .join_multicast_v4(&GROUP, &addr)
        .map_err(at_step("join the multicast group"))?;
    Ok(nonblocking(multicast)?)
}

fn open_v6(addr: Ipv6Addr, scope: u32, options: Options) -> Result<Sockets, OpenError> {
    let to = |port| SocketAddr::V6(SocketAddrV6::new(addr, port, 0, scope));
    let multicast = if options.multicast {
        open_multicast_v6(scope, options.group_port)
            .map_err(|e| log::info!("link: multicast unavailable on {addr} ({e}); unicast only"))
            .ok()
    } else {
        None
    };
    let unicast = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
    unicast.set_only_v6(true)?;
    if multicast.is_some() {
        unicast.set_multicast_loop_v6(false)?;
        unicast.set_multicast_if_v6(scope)?;
    }
    bind_unicast(&unicast, to, options.unicast_port)?;
    let measure = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
    measure.set_only_v6(true)?;
    measure.bind(&to(0).into())?;
    Ok((nonblocking(unicast)?, multicast, nonblocking(measure)?))
}

fn open_multicast_v6(scope: u32, port: u16) -> Result<UdpSocket, OpenError> {
    let multicast = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
    multicast.set_only_v6(true)?;
    multicast.set_reuse_address(true)?;
    #[cfg(unix)]
    multicast.set_reuse_port(true)?;
    multicast.set_multicast_loop_v6(false)?;
    multicast.set_multicast_if_v6(scope)?;
    multicast
        .bind(&SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, port, 0, 0)).into())
        .map_err(at_step("bind the multicast port"))?;
    multicast
        .join_multicast_v6(&GROUP_V6, scope)
        .map_err(at_step("join the multicast group"))?;
    Ok(nonblocking(multicast)?)
}

#[derive(Debug, Clone)]
struct Found {
    name: String,
    ip: IpAddr,
    index: Option<u32>,
    prefix: u8,
}

/// Where the sockets go: every IPv4 address (VPN and tunnel interfaces
/// too, a peer may be on the other side of one), and the IPv6 link-local
/// address of each interface that has an IPv4 one.
fn gateways_of(found: &[Found]) -> Vec<Addr> {
    let v4_names: Vec<&str> = found
        .iter()
        .filter(|f| f.ip.is_ipv4())
        .map(|f| f.name.as_str())
        .collect();
    let mut v: Vec<Addr> = found
        .iter()
        .filter_map(|f| match f.ip {
            IpAddr::V4(_) => Some(Addr {
                ip: f.ip,
                scope: 0,
                prefix: f.prefix,
            }),
            IpAddr::V6(a) => (v4_names.contains(&f.name.as_str())
                && !a.is_loopback()
                && a.is_unicast_link_local())
            .then(|| Addr {
                ip: f.ip,
                scope: f.index.unwrap_or(0),
                prefix: f.prefix,
            }),
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

fn interfaces() -> Vec<Addr> {
    let found: Vec<Found> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .map(|i| Found {
            ip: i.ip(),
            index: i.index,
            prefix: match &i.addr {
                if_addrs::IfAddr::V4(a) => a.prefixlen,
                if_addrs::IfAddr::V6(a) => a.prefixlen,
            },
            name: i.name,
        })
        .collect();
    gateways_of(&found)
}

#[derive(Debug)]
pub struct Shared {
    pub core: Core,
    pub pending: Vec<Effect>,
    /// Peers to send discovery to directly, learned from outside (the sync
    /// connections, or `FADES_LINK_PEERS`).
    pub known: Vec<SocketAddr>,
    pub options: Options,
}

/// What a rescan found, for the log: only kept when it changes.
#[derive(Debug, Default)]
struct Watch {
    wanted: Option<OnChange<Vec<Addr>>>,
    failures: Option<Once<(Addr, &'static str)>>,
    heard: Option<OnChange<(Vec<NodeId>, NodeId, usize)>>,
    known: Option<OnChange<Vec<SocketAddr>>>,
    unreached: Option<OnChange<Vec<SocketAddr>>>,
}

impl Watch {
    /// Known peers that no interface reaches, reported when the set changes.
    fn unreached(&mut self, known: &[SocketAddr], plan: &[(Addr, SocketAddr)]) {
        let missing: Vec<SocketAddr> = known
            .iter()
            .filter(|p| !plan.iter().any(|(_, q)| q == *p))
            .copied()
            .collect();
        let seen = self.unreached.get_or_insert_with(OnChange::new);
        if seen.changed(missing.clone()) && !missing.is_empty() {
            log::warn!("link: no interface reaches {missing:?} (a VPN or another subnet)");
        }
    }
}

fn rescan(gateways: &mut HashMap<Addr, Gateway>, watch: &mut Watch, options: Options) {
    let mut wanted = interfaces();
    wanted.retain(|a| match options.interfaces {
        Interfaces::All => true,
        Interfaces::Loopback => a.ip.is_loopback(),
        Interfaces::Nowhere => false,
    });
    let seen = watch.wanted.get_or_insert_with(OnChange::new);
    if seen.changed(wanted.clone()) {
        let list: Vec<String> = wanted.iter().map(|a| a.ip.to_string()).collect();
        log::info!("link: interfaces {}", list.join(", "));
    }
    for a in gateways.keys().filter(|a| !wanted.contains(a)) {
        log::info!("link: interface {} gone, socket closed", a.ip);
    }
    gateways.retain(|a, _| wanted.contains(a));
    let failures = watch.failures.get_or_insert_with(Once::new);
    for a in wanted {
        if let std::collections::hash_map::Entry::Vacant(e) = gateways.entry(a) {
            match Gateway::open(a, options) {
                Ok(g) => {
                    log::info!(
                        "link: sockets open on {} (unicast {:?}, measure {:?}, multicast {})",
                        a.ip,
                        g.unicast.local_addr().ok(),
                        g.measure_endpoint(),
                        if g.multicast.is_some() {
                            "joined"
                        } else {
                            "off"
                        }
                    );
                    failures.clear(&(a, "open"));
                    e.insert(g);
                }
                Err(err) => {
                    if failures.first((a, "open")) {
                        log::warn!(
                            "link: cannot open {}: {err} ({:?}); retried every 5 s",
                            a.ip,
                            err.err.kind()
                        );
                    }
                }
            }
        }
    }
}

fn receive(g: &mut Gateway, core: &mut Core, effects: &mut Vec<Effect>, now: i64) {
    let mut buf = [0u8; wire::MAX_MESSAGE];
    for sock in g.multicast.iter().chain([&g.unicast]) {
        loop {
            match sock.recv_from(&mut buf) {
                Ok((n, src)) => {
                    g.failed.clear_all(("receive", None));
                    if let Some(msg) = wire::parse_discovery(&buf[..n]) {
                        effects.extend(core.on_discovery(g.addr.ip, src, &msg, now));
                    }
                }
                Err(e) => {
                    note(&mut g.failed, g.addr, ("receive", None), &Err(e));
                    break;
                }
            }
        }
    }
    loop {
        match g.measure.recv_from(&mut buf) {
            Ok((n, src)) => {
                let ghost = core.xform().host_to_ghost(now);
                if let Some(reply) = wire::pong(&buf[..n], core.session(), ghost) {
                    let _ = g.measure.send_to(&reply, src);
                } else if let Some(p) = wire::parse_pong(&buf[..n]) {
                    for m in &mut g.measurements {
                        let step = m.on_pong(&p, now);
                        finish(core, m, step, &g.measure, effects, now);
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(_) => break,
        }
    }
    for m in &mut g.measurements {
        if now >= m.deadline {
            let step = m.on_timeout(now);
            finish(core, m, step, &g.measure, effects, now);
        }
    }
    g.measurements.retain(|m| m.deadline != i64::MAX);
}

fn apply(
    gateways: &mut HashMap<Addr, Gateway>,
    core: &mut Core,
    effects: Vec<Effect>,
    now: i64,
) -> bool {
    let mut broadcast = false;
    for e in effects {
        match e {
            Effect::Broadcast => broadcast = true,
            Effect::Respond { gateway, to } => {
                if let Some(g) = gateways.values_mut().find(|g| g.addr.ip == gateway) {
                    g.send_state(Kind::Response, core, to, now);
                }
            }
            Effect::Measure {
                session,
                gateway,
                endpoint,
            } => {
                if let Some(g) = gateways.values_mut().find(|g| g.addr.ip == gateway) {
                    let endpoint = g.addr.reach(endpoint);
                    let (m, ping) = Measurement::start(session, endpoint, now);
                    let _ = g.measure.send_to(&ping, endpoint);
                    g.measurements.push(m);
                } else {
                    let more = core.on_measured(session, None, now);
                    broadcast |= more.contains(&Effect::Broadcast);
                }
            }
        }
    }
    broadcast
}

pub fn run(shared: &Arc<Mutex<Shared>>, running: &Arc<AtomicBool>) {
    let mut gateways: HashMap<Addr, Gateway> = HashMap::new();
    let mut next_scan = 0;
    let mut watch = Watch::default();
    log::info!("link: thread started");
    while running.load(Ordering::Relaxed) {
        let now = host_micros();
        let Ok(mut s) = shared.lock() else {
            return;
        };
        if now >= next_scan {
            next_scan = now + RESCAN;
            rescan(&mut gateways, &mut watch, s.options);
        }
        let mut effects = std::mem::take(&mut s.pending);
        effects.extend(s.core.prune(now));
        effects.extend(s.core.tick(now));
        for g in gateways.values_mut() {
            receive(g, &mut s.core, &mut effects, now);
        }
        log_heard(&mut watch, &s);
        let broadcast = apply(&mut gateways, &mut s.core, effects, now);
        send_round(&mut gateways, &s, &mut watch, broadcast, now);
        drop(s);
        std::thread::sleep(Duration::from_millis(2));
    }
    if let Ok(s) = shared.lock() {
        let addrs: Vec<Addr> = gateways.keys().copied().collect();
        let plan = plan_sends(&addrs, &s.known);
        for g in gateways.values_mut() {
            let to: Vec<SocketAddr> = plan
                .iter()
                .filter(|(a, _)| *a == g.addr)
                .map(|(_, p)| *p)
                .collect();
            g.byebye(&s.core, &to);
        }
    }
    log::info!("link: thread stopped");
}

fn log_heard(watch: &mut Watch, s: &Shared) {
    let (ids, session) = s.core.heard();
    let state = (ids.clone(), session, s.core.num_peers());
    if watch.heard.get_or_insert_with(OnChange::new).changed(state) {
        log::info!(
            "link: heard {} {}, session {}, {} in it",
            ids.len(),
            short_list(&ids),
            short(session),
            s.core.num_peers()
        );
    }
    if watch
        .known
        .get_or_insert_with(OnChange::new)
        .changed(s.known.clone())
    {
        log::info!("link: known peers {:?}", s.known);
    }
}

/// Once a period, or at once after a change: the state to the multicast
/// group and to each known peer on the interface that reaches it.
fn send_round(
    gateways: &mut HashMap<Addr, Gateway>,
    s: &Shared,
    watch: &mut Watch,
    broadcast: bool,
    now: i64,
) {
    for g in gateways.values_mut() {
        if broadcast {
            let gap = MIN_GAP - (now - g.last_send);
            g.next_send = if gap > 0 { now + gap } else { now };
        }
    }
    if gateways.values().all(|g| now < g.next_send) {
        return;
    }
    let addrs: Vec<Addr> = gateways.keys().copied().collect();
    let plan = plan_sends(&addrs, &s.known);
    watch.unreached(&s.known, &plan);
    for g in gateways.values_mut().filter(|g| now >= g.next_send) {
        g.send_group(&s.core, now);
        let me = g.addr;
        for (_, peer) in plan.iter().filter(|(a, _)| *a == me) {
            g.send_state(Kind::Alive, &s.core, *peer, now);
        }
        g.next_send = now + PERIOD;
    }
}

fn finish(
    core: &mut Core,
    m: &mut Measurement,
    step: Step,
    sock: &UdpSocket,
    effects: &mut Vec<Effect>,
    now: i64,
) {
    match step {
        Step::Ping(p) => {
            let _ = sock.send_to(&p, m.endpoint);
        }
        Step::Done(x) => {
            m.deadline = i64::MAX;
            match &x {
                Some(x) => log::info!(
                    "link: measured offset {} us rtt {} us to {}",
                    x.intercept,
                    m.min_rtt().map_or_else(|| "?".into(), |r| r.to_string()),
                    m.endpoint
                ),
                None => log::info!("link: measuring {} failed", m.endpoint),
            }
            effects.extend(core.on_measured(m.session, x, now));
        }
        Step::Wait => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, ip: &str, index: u32) -> Found {
        Found {
            name: name.into(),
            ip: ip.parse().unwrap(),
            index: Some(index),
            prefix: 24,
        }
    }

    #[test]
    fn every_ipv4_interface_and_its_link_local_ipv6_are_used() {
        let gateways = gateways_of(&[
            found("en0", "192.168.1.5", 4),
            found("en0", "fe80::1c2b:3a4f:fe5d:6e7f", 4),
            found("en0", "2001:db8::5", 4),
            found("lo0", "127.0.0.1", 1),
            found("lo0", "::1", 1),
            found("utun3", "fe80::aaaa", 9),
            found("utun4", "10.9.9.9", 10),
        ]);
        let ips: Vec<(String, u32)> = gateways
            .iter()
            .map(|a| (a.ip.to_string(), a.scope))
            .collect();
        assert_eq!(
            ips,
            [
                ("10.9.9.9".to_owned(), 0),
                ("127.0.0.1".to_owned(), 0),
                ("192.168.1.5".to_owned(), 0),
                ("fe80::1c2b:3a4f:fe5d:6e7f".to_owned(), 4),
            ]
        );
    }

    #[test]
    fn an_ipv6_gateway_sends_to_the_group_and_peers_on_its_interface() {
        let a = Addr {
            ip: "fe80::1".parse().unwrap(),
            scope: 7,
            prefix: 64,
        };
        assert_eq!(a.group(PORT).to_string(), "[ff12::8080%7]:20808");
        let peer: SocketAddr = "[fe80::2]:5000".parse().unwrap();
        assert_eq!(a.reach(peer).to_string(), "[fe80::2%7]:5000");
        let v4: SocketAddr = "10.0.0.2:5000".parse().unwrap();
        assert_eq!(a.reach(v4), v4);
    }
}
