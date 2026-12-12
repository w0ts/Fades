//! The rules of local network discovery through the system's own DNS-SD
//! service (iOS, macOS): what is advertised (the TXT record), what a browse,
//! resolve and address lookup answered, which system operations are due or
//! done, and when access is refused. Pure, so it is tested on every
//! platform; the calls into the system are in `bonjour_dnssd`.
//!
//! The advertisement matches `fades_bep::mdns` exactly (service type
//! `_fades-bep._tcp`, the short device ID as instance name, `id=<device ID>`
//! in TXT), so an iPad and a desktop running `mdns-sd` find each other.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::CStr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

use fades_bep::DeviceId;
use fades_bep::mdns::{Found, TXT_ID, TXT_NAME, clean_announced_name, device_of};

/// `fades_bep::mdns::SERVICE_TYPE` in the form DNS-SD takes it.
pub(crate) const REGTYPE: &CStr = c"_fades-bep._tcp";
/// How long one resolve or address lookup may run before it is stopped.
pub(crate) const LOOKUP_WINDOW: Duration = Duration::from_secs(5);
/// How often a device still being advertised is looked up again, well within
/// the node's hint lifetime (10 minutes) so its address does not expire.
pub(crate) const REFRESH: Duration = Duration::from_secs(180);
/// Wait before opening the connection to the system again after it broke.
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub(crate) const RETRY: Duration = Duration::from_secs(5);
/// While access is refused, how often everything is started again, in case
/// the person switched it on meanwhile.
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub(crate) const DENIED_RETRY: Duration = Duration::from_secs(30);

const NO_ERROR: i32 = 0;
/// `kDNSServiceErr_PolicyDenied`: local network access is off for the app.
const POLICY_DENIED: i32 = -65570;
const AF_INET: u8 = 2;
const AF_INET6: u8 = 30;

/// The TXT record: `id=<full device ID>` and `name=<device name>` strings,
/// each length-prefixed (the name only when there is one).
pub(crate) fn txt_record(device: DeviceId, name: &str) -> Vec<u8> {
    let mut entries = vec![format!("{TXT_ID}={device}")];
    if let Some(name) = clean_announced_name(Some(name)) {
        entries.push(format!("{TXT_NAME}={name}"));
    }
    let mut out = Vec::new();
    for entry in entries {
        let len = u8::try_from(entry.len()).unwrap_or(u8::MAX);
        out.push(len);
        out.extend(entry.bytes().take(usize::from(len)));
    }
    out
}

/// The value of `key` in a TXT record; `None` when missing or not text.
pub(crate) fn txt_value<'a>(txt: &'a [u8], key: &str) -> Option<&'a str> {
    let mut rest = txt;
    while let Some((&len, tail)) = rest.split_first() {
        let len = usize::from(len).min(tail.len());
        let (entry, next) = tail.split_at(len);
        rest = next;
        let entry = std::str::from_utf8(entry).ok();
        if let Some((k, v)) = entry.and_then(|e| e.split_once('='))
            && k.eq_ignore_ascii_case(key)
        {
            return Some(v);
        }
    }
    None
}

/// The bytes a `struct sockaddr` of this family takes (Apple layout:
/// length, family, then the rest); `None` for other families.
pub(crate) fn sockaddr_len(family: u8) -> Option<usize> {
    match family {
        AF_INET => Some(16),
        AF_INET6 => Some(28),
        _ => None,
    }
}

/// The address in a `struct sockaddr_in` / `sockaddr_in6` (Apple layout).
pub(crate) fn ip_of_sockaddr(bytes: &[u8]) -> Option<IpAddr> {
    match *bytes.get(1)? {
        AF_INET => {
            let b: [u8; 4] = bytes.get(4..8)?.try_into().ok()?;
            Some(IpAddr::V4(Ipv4Addr::from(b)))
        }
        AF_INET6 => {
            let b: [u8; 16] = bytes.get(8..24)?.try_into().ok()?;
            Some(IpAddr::V6(Ipv6Addr::from(b)))
        }
        _ => None,
    }
}

/// What an error code of the system means for us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Fine,
    /// Local network access is off for the app.
    Denied,
    /// Anything else: the operation is gone.
    Failed,
}

pub(crate) fn outcome(code: i32) -> Outcome {
    match code {
        NO_ERROR => Outcome::Fine,
        POLICY_DENIED => Outcome::Denied,
        _ => Outcome::Failed,
    }
}

/// An instance the browse reported, as the system named it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Service {
    pub interface: u32,
    pub name: String,
    pub regtype: String,
    pub domain: String,
}

/// An address lookup to start: where a resolved device listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lookup {
    pub interface: u32,
    pub host: String,
    pub device: DeviceId,
    pub port: u16,
    pub name: Option<String>,
}

#[derive(Debug)]
struct Asking {
    device: DeviceId,
    port: u16,
    name: Option<String>,
    addresses: Vec<IpAddr>,
    fresh: bool,
    started: Instant,
}

/// The state of one connection to the system, keyed by the system's handle
/// of each operation (`H`). Nothing here calls the system: the caller does
/// what [`Book::due`], [`Book::lookups`] and [`Book::finished`] ask and tells
/// what the system answered.
#[derive(Debug)]
pub(crate) struct Book<H> {
    /// Instances being advertised, and when each was last resolved.
    seen: BTreeMap<Service, Option<Instant>>,
    resolving: BTreeMap<H, Instant>,
    asking: BTreeMap<H, Asking>,
    to_look_up: Vec<Lookup>,
    done: Vec<H>,
    found: VecDeque<Found>,
    denied: bool,
    broken: bool,
}

impl<H> Default for Book<H> {
    fn default() -> Self {
        Self {
            seen: BTreeMap::new(),
            resolving: BTreeMap::new(),
            asking: BTreeMap::new(),
            to_look_up: Vec::new(),
            done: Vec::new(),
            found: VecDeque::new(),
            denied: false,
            broken: false,
        }
    }
}

impl<H: Ord + Copy> Book<H> {
    /// The advertisement or the browse answered `code` (they run as long
    /// as the connection does, so a failure breaks it).
    pub fn top_level(&mut self, code: i32) {
        match outcome(code) {
            Outcome::Fine => self.denied = false,
            Outcome::Denied => self.denied = true,
            Outcome::Failed => self.broken = true,
        }
    }

    /// The browse saw an instance come (`added`) or go.
    pub fn browsed(&mut self, added: bool, service: Service) {
        self.denied = false;
        if added {
            self.seen.entry(service).or_insert(None);
        } else {
            self.seen.remove(&service);
        }
    }

    /// The instances to resolve now: new ones, and those not resolved for
    /// [`REFRESH`]. Each is marked as resolved now.
    pub fn due(&mut self, now: Instant) -> Vec<Service> {
        let mut due = Vec::new();
        for (service, last) in &mut self.seen {
            if last.is_none_or(|at| now.saturating_duration_since(at) >= REFRESH) {
                *last = Some(now);
                due.push(service.clone());
            }
        }
        due
    }

    pub fn resolving(&mut self, op: H, now: Instant) {
        self.resolving.insert(op, now);
    }

    /// A resolve answered: its operation is done; a valid TXT id asks for
    /// the host's addresses.
    pub fn resolved(&mut self, op: H, code: i32, lookup: Option<(u32, String, u16, &[u8])>) {
        // A resolve may answer more than once before it is stopped: only
        // the first counts, and the operation is stopped once.
        if self.resolving.remove(&op).is_none() {
            return;
        }
        self.done.push(op);
        self.start_failed(code);
        let Some((interface, host, port, txt)) = lookup.filter(|_| code == NO_ERROR) else {
            return;
        };
        if let Some(device) = device_of(txt_value(txt, TXT_ID)) {
            self.to_look_up.push(Lookup {
                interface,
                host,
                device,
                port,
                name: clean_announced_name(txt_value(txt, TXT_NAME)),
            });
        }
    }

    /// Starting an operation, or an operation, failed with `code`: only a
    /// refusal counts here (a broken connection shows when it is read).
    pub fn start_failed(&mut self, code: i32) {
        if outcome(code) == Outcome::Denied {
            self.denied = true;
        }
    }

    /// The address lookups to start now.
    pub fn lookups(&mut self) -> Vec<Lookup> {
        std::mem::take(&mut self.to_look_up)
    }

    pub fn asking(&mut self, op: H, lookup: &Lookup, now: Instant) {
        self.asking.insert(
            op,
            Asking {
                device: lookup.device,
                port: lookup.port,
                name: lookup.name.clone(),
                addresses: Vec::new(),
                fresh: false,
                started: now,
            },
        );
    }

    /// An address lookup answered: an address came (`added`), went, or the
    /// lookup failed.
    pub fn address(&mut self, op: H, code: i32, added: bool, ip: Option<IpAddr>) {
        match outcome(code) {
            Outcome::Fine => {}
            Outcome::Denied => {
                self.denied = true;
                self.stop_asking(op);
                return;
            }
            Outcome::Failed => {
                self.stop_asking(op);
                return;
            }
        }
        let (Some(asking), Some(ip)) = (self.asking.get_mut(&op), ip) else {
            return;
        };
        if added && !asking.addresses.contains(&ip) {
            asking.addresses.push(ip);
            asking.fresh = true;
        }
    }

    fn stop_asking(&mut self, op: H) {
        if self.asking.remove(&op).is_some() {
            self.done.push(op);
        }
    }

    /// Hands out what the lookups found since the last call, and returns the
    /// operations to stop: those done, and those running past
    /// [`LOOKUP_WINDOW`].
    pub fn finished(&mut self, now: Instant) -> Vec<H> {
        for asking in self.asking.values_mut().filter(|a| a.fresh) {
            asking.fresh = false;
            self.found.push_back(Found {
                device: asking.device,
                addresses: asking.addresses.clone(),
                port: asking.port,
                name: asking.name.clone(),
            });
        }
        let old = |at: Instant| now.saturating_duration_since(at) >= LOOKUP_WINDOW;
        let mut stop = std::mem::take(&mut self.done);
        stop.extend(
            self.resolving
                .iter()
                .filter(|(_, at)| old(**at))
                .map(|(op, _)| *op),
        );
        stop.extend(
            self.asking
                .iter()
                .filter(|(_, a)| old(a.started))
                .map(|(op, _)| *op),
        );
        stop.sort_unstable();
        stop.dedup();
        for op in &stop {
            self.resolving.remove(op);
            self.asking.remove(op);
        }
        stop
    }

    pub fn next_found(&mut self) -> Option<Found> {
        self.found.pop_front()
    }

    pub fn denied(&self) -> bool {
        self.denied
    }

    /// The connection broke; the caller closes it and starts again.
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    pub fn broke(&mut self) {
        self.broken = true;
    }

    pub fn broken(&self) -> bool {
        self.broken
    }

    /// The connection was closed: every operation went with it (none may be
    /// stopped again). What was found and whether access is refused stay.
    pub fn closed(&mut self) {
        self.seen.clear();
        self.resolving.clear();
        self.asking.clear();
        self.to_look_up.clear();
        self.done.clear();
        self.broken = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn service(name: &str) -> Service {
        Service {
            interface: 4,
            name: name.into(),
            regtype: "_fades-bep._tcp.".into(),
            domain: "local.".into(),
        }
    }

    #[test]
    fn the_advert_matches_the_desktop_one() {
        assert_eq!(
            format!("{}.local.", REGTYPE.to_str().unwrap_or_default()),
            fades_bep::mdns::SERVICE_TYPE,
            "same service as mdns-sd"
        );
        let txt = txt_record(id(7), "Mo's iPad");
        assert_eq!(
            usize::from(txt[0]) + 1 + usize::from(txt[usize::from(txt[0]) + 1]) + 1,
            txt.len()
        );
        assert_eq!(txt_value(&txt, TXT_ID), Some(id(7).to_string().as_str()));
        assert_eq!(txt_value(&txt, "name"), Some("Mo's iPad"));
        assert_eq!(txt_value(&txt_record(id(7), "  "), "name"), None, "no name");
        assert_eq!(
            device_of(txt_value(&txt, "ID")),
            Some(id(7)),
            "keys ignore case"
        );
    }

    #[test]
    fn txt_records_are_read_safely() {
        let mut txt = vec![3];
        txt.extend(b"a=b");
        txt.push(0);
        txt.push(5);
        txt.extend(b"id=xy");
        assert_eq!(txt_value(&txt, "id"), Some("xy"));
        assert_eq!(txt_value(&txt, "a"), Some("b"));
        assert_eq!(txt_value(&txt, "zz"), None);
        assert_eq!(txt_value(&[200, b'i'], "id"), None, "a short record");
        assert_eq!(txt_value(&[], "id"), None);
    }

    #[test]
    fn socket_addresses_are_read_in_the_apple_layout() {
        let mut v4 = vec![16, AF_INET, 0x55, 0xF0, 192, 168, 1, 9];
        v4.extend([0; 8]);
        assert_eq!(sockaddr_len(v4[1]), Some(v4.len()));
        assert_eq!(ip_of_sockaddr(&v4), "192.168.1.9".parse().ok());
        let mut v6 = vec![28, AF_INET6, 0, 0, 0, 0, 0, 0];
        let ip: Ipv6Addr = "fd00::5".parse().unwrap();
        v6.extend(ip.octets());
        v6.extend([0; 4]);
        assert_eq!(sockaddr_len(v6[1]), Some(v6.len()));
        assert_eq!(ip_of_sockaddr(&v6), Some(IpAddr::V6(ip)));
        assert_eq!(ip_of_sockaddr(&[16, AF_INET, 0]), None, "too short");
        assert_eq!(ip_of_sockaddr(&[16, 1, 0, 0]), None, "other family");
        assert_eq!(sockaddr_len(1), None);
    }

    #[test]
    fn refused_access_is_told_and_cleared_by_an_answer() {
        let mut b: Book<u32> = Book::default();
        assert!(!b.denied());
        b.top_level(-65570);
        assert!(b.denied() && !b.broken());
        b.top_level(0);
        assert!(!b.denied());
        b.top_level(-65570);
        b.browsed(true, service("x"));
        assert!(!b.denied(), "a browse answer means access is on");
        b.top_level(-65563);
        assert!(b.broken(), "the system service went away");
        b.closed();
        assert!(!b.broken());
    }

    #[test]
    fn a_browse_leads_to_a_resolve_then_a_lookup_then_a_device() {
        let t0 = Instant::now();
        let mut b: Book<u32> = Book::default();
        b.browsed(true, service("ABCDEFG"));
        b.browsed(true, service("ABCDEFG"));
        assert_eq!(b.due(t0), vec![service("ABCDEFG")], "once");
        assert_eq!(b.due(t0), Vec::<Service>::new());
        b.resolving(1, t0);
        let txt = txt_record(id(3), "Studio iPad");
        b.resolved(1, 0, Some((4, "ipad.local.".into(), 22000, &txt)));
        b.resolved(1, 0, Some((4, "ipad.local.".into(), 22000, &txt)));
        let lookups = b.lookups();
        assert_eq!(
            lookups,
            vec![Lookup {
                interface: 4,
                host: "ipad.local.".into(),
                device: id(3),
                port: 22000,
                name: Some("Studio iPad".into()),
            }]
        );
        b.asking(2, &lookups[0], t0);
        assert_eq!(b.finished(t0), vec![1], "the resolve is stopped");
        b.address(2, 0, true, "192.168.1.4".parse().ok());
        b.address(2, 0, true, "192.168.1.4".parse().ok());
        assert!(b.finished(t0).is_empty(), "the lookup runs on a while");
        let found = b.next_found().unwrap();
        assert_eq!(found.device, id(3));
        assert_eq!(found.name.as_deref(), Some("Studio iPad"));
        assert_eq!(found.as_addresses(), ["tcp://192.168.1.4:22000"]);
        assert!(b.next_found().is_none());
        b.address(2, 0, true, "fd00::4".parse().ok());
        b.finished(t0);
        assert_eq!(
            b.next_found().unwrap().addresses.len(),
            2,
            "a later address adds"
        );
        assert_eq!(b.finished(t0 + LOOKUP_WINDOW), vec![2], "then it stops");
        assert_eq!(b.due(t0 + REFRESH).len(), 1, "looked up again later");
        b.browsed(false, service("ABCDEFG"));
        assert!(b.due(t0 + REFRESH * 3).is_empty(), "gone");
    }

    #[test]
    fn records_without_a_device_or_with_errors_lead_nowhere() {
        let t0 = Instant::now();
        let mut b: Book<u32> = Book::default();
        b.resolving(1, t0);
        b.resolved(1, 0, Some((4, "h.local.".into(), 1, b"\x05id=no")));
        b.resolving(2, t0);
        b.resolved(2, -65570, None);
        assert_eq!(b.lookups(), Vec::<Lookup>::new());
        assert!(b.denied());
        let lookup = Lookup {
            interface: 0,
            host: "h.local.".into(),
            device: id(1),
            port: 1,
            name: None,
        };
        b.asking(3, &lookup, t0);
        b.address(3, -65537, false, None);
        let mut stopped = b.finished(t0);
        stopped.sort_unstable();
        assert_eq!(stopped, vec![1, 2, 3]);
        assert!(b.next_found().is_none());
        b.resolving(4, t0);
        assert_eq!(
            b.finished(t0 + LOOKUP_WINDOW),
            vec![4],
            "a silent resolve stops"
        );
    }
}
