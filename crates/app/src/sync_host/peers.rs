//! What the screen shows of each device, folded from the node's and the
//! engine's events: connected or not and how (on this network, over the
//! internet, through a relay), when it was last seen, the name it gives
//! itself, whether the library is up to date with it.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::time::SystemTime;

use fades_bep::engine::SyncEvent;
use fades_bep::{DeviceId, NodeEvent, Route};

/// How a device is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    Offline,
    /// A direct connection inside this network.
    Local,
    /// A direct connection over the internet.
    Direct,
    /// Through a relay.
    Relay,
}

/// One device, as the screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceState {
    pub link: Link,
    /// When it was last connected (now, while it is).
    pub last_seen: Option<SystemTime>,
    /// The name the device gives itself.
    pub announced: String,
    /// The library holds everything the device offered.
    pub up_to_date: bool,
    /// When it last became up to date.
    pub synced_at: Option<SystemTime>,
    /// The last reason a connection failed or ended.
    pub problem: Option<String>,
    /// The device's address on this network while it is connected directly
    /// (what Link sends its discovery to).
    pub lan_ip: Option<IpAddr>,
}

impl Default for DeviceState {
    fn default() -> Self {
        Self {
            link: Link::Offline,
            last_seen: None,
            announced: String::new(),
            up_to_date: false,
            synced_at: None,
            problem: None,
            lan_ip: None,
        }
    }
}

/// Whether `addr` (`ip:port`) is inside this network: private, loopback or
/// link-local addresses, IPv4 or IPv6.
pub(crate) fn is_local(addr: &str) -> bool {
    match ip_of(addr) {
        Some(IpAddr::V4(v4)) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        Some(IpAddr::V6(v6)) => {
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
        None => false,
    }
}

/// The IP in a connection address (`ip:port`, `tcp://ip:port` or a bare IP).
fn ip_of(addr: &str) -> Option<IpAddr> {
    addr.trim_start_matches("tcp://")
        .parse::<SocketAddr>()
        .map(|a| a.ip())
        .or_else(|_| addr.parse::<IpAddr>())
        .ok()
}

fn link_of(route: &Route) -> Link {
    match route {
        Route::Relay { .. } => Link::Relay,
        Route::Direct { addr, .. } if is_local(addr) => Link::Local,
        Route::Direct { .. } => Link::Direct,
    }
}

/// Every device the node has told about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Peers {
    map: BTreeMap<DeviceId, DeviceState>,
}

impl Peers {
    /// The peers as an earlier run left them: when each was last seen
    /// (`path`: a JSON map of device ID to seconds since 1970). A missing or
    /// unreadable file gives none.
    pub fn load_seen(path: &std::path::Path) -> Self {
        let seen: BTreeMap<String, u64> = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut peers = Self::default();
        for (id, secs) in seen {
            if let Ok(id) = DeviceId::parse(&id) {
                let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
                peers.map.entry(id).or_default().last_seen = Some(at);
            }
        }
        peers
    }

    /// Keeps when each peer was last seen for the next run; a failure is
    /// logged, not shown (the next write tries again).
    pub fn save_seen(&self, path: &std::path::Path) {
        let seen: BTreeMap<String, u64> = self
            .map
            .iter()
            .filter_map(|(id, d)| {
                let secs = d.last_seen?.duration_since(std::time::UNIX_EPOCH).ok()?;
                Some((id.to_string(), secs.as_secs()))
            })
            .collect();
        let written = serde_json::to_vec(&seen)
            .map_err(|e| e.to_string())
            .and_then(|b| std::fs::write(path, b).map_err(|e| e.to_string()));
        if let Err(e) = written {
            log::warn!("fades sync: last seen not saved: {e}");
        }
    }

    pub fn get(&self, id: DeviceId) -> DeviceState {
        self.map.get(&id).cloned().unwrap_or_default()
    }

    /// The name device `id` gave itself when it last connected, if any.
    pub fn announced(&self, id: DeviceId) -> Option<&str> {
        self.map
            .get(&id)
            .map(|d| d.announced.as_str())
            .filter(|n| !n.is_empty())
    }

    /// Takes a node event; `true` when a device connected (a round is due).
    pub fn node_event(&mut self, event: &NodeEvent, now: SystemTime) -> bool {
        match event {
            NodeEvent::Connected { peer, name, route } => {
                let d = self.map.entry(*peer).or_default();
                d.link = link_of(route);
                d.lan_ip = match route {
                    Route::Direct { addr, .. } if d.link == Link::Local => ip_of(addr),
                    _ => None,
                };
                d.last_seen = Some(now);
                name.clone_into(&mut d.announced);
                d.problem = None;
                d.up_to_date = false;
                true
            }
            NodeEvent::Upgraded { peer } => {
                let d = self.map.entry(*peer).or_default();
                if d.link == Link::Relay {
                    d.link = Link::Direct;
                }
                false
            }
            NodeEvent::Disconnected { peer, reason } => {
                let d = self.map.entry(*peer).or_default();
                d.link = Link::Offline;
                d.lan_ip = None;
                d.last_seen = Some(now);
                d.problem = Some(reason.clone());
                false
            }
            NodeEvent::DialFailed { peer, reason, .. } => {
                let d = self.map.entry(*peer).or_default();
                if d.link == Link::Offline {
                    d.problem = Some(reason.clone());
                }
                false
            }
            _ => false,
        }
    }

    /// Takes an engine event about `folder`.
    pub fn sync_event(&mut self, event: &SyncEvent, folder: &str, now: SystemTime) {
        if let SyncEvent::UpToDate { folder: f, peer } = event
            && f == folder
        {
            let d = self.map.entry(*peer).or_default();
            d.up_to_date = true;
            d.synced_at = Some(now);
        }
    }

    /// How many devices are connected now (tests).
    #[cfg(test)]
    pub fn connected(&self) -> usize {
        self.map
            .values()
            .filter(|d| d.link != Link::Offline)
            .count()
    }

    /// The LAN addresses of the devices connected directly on this network,
    /// sorted: where Link looks for other Fades apps when multicast is not
    /// available. A relayed or internet connection gives none.
    pub fn link_ips(&self) -> Vec<IpAddr> {
        let mut ips: Vec<IpAddr> = self
            .map
            .values()
            .filter(|d| d.link == Link::Local)
            .filter_map(|d| d.lan_ip)
            .collect();
        ips.sort();
        ips.dedup();
        ips
    }

    /// Keeps "last seen" current while connected.
    pub fn touch(&mut self, now: SystemTime) {
        for d in self.map.values_mut().filter(|d| d.link != Link::Offline) {
            d.last_seen = Some(now);
        }
    }

    /// The node stopped: nobody is connected.
    pub fn all_offline(&mut self) {
        for d in self.map.values_mut() {
            d.link = Link::Offline;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    #[test]
    fn local_addresses_are_told_apart() {
        for local in [
            "192.168.1.4:22000",
            "10.0.0.2:1",
            "127.0.0.1:5",
            "[fe80::1]:22000",
            "[fd00::2]:9",
            "tcp://172.16.3.1:22000",
        ] {
            assert!(is_local(local), "{local}");
        }
        for public in ["8.8.8.8:22000", "[2001:db8::1]:22000", "nonsense"] {
            assert!(!is_local(public), "{public}");
        }
    }

    #[test]
    fn a_connection_shows_its_route_and_its_end_is_remembered() {
        let mut p = Peers::default();
        let t = SystemTime::UNIX_EPOCH;
        let route = Route::Relay {
            relay: "relay://x".into(),
            incoming: false,
        };
        let ev = NodeEvent::Connected {
            peer: id(1),
            name: "Studio Mac".into(),
            route,
        };
        assert!(p.node_event(&ev, t));
        assert_eq!(p.get(id(1)).link, Link::Relay);
        assert_eq!(p.get(id(1)).announced, "Studio Mac");
        assert_eq!(p.announced(id(1)), Some("Studio Mac"));
        assert_eq!(p.announced(id(2)), None, "never heard");
        p.node_event(&NodeEvent::Upgraded { peer: id(1) }, t);
        assert_eq!(p.get(id(1)).link, Link::Direct);
        assert_eq!(p.connected(), 1);
        p.sync_event(
            &SyncEvent::UpToDate {
                folder: "fades-library".into(),
                peer: id(1),
            },
            "fades-library",
            t,
        );
        assert!(p.get(id(1)).up_to_date);
        assert_eq!(p.get(id(1)).synced_at, Some(t));
        let later = t + std::time::Duration::from_secs(9);
        p.node_event(
            &NodeEvent::Disconnected {
                peer: id(1),
                reason: "closed".into(),
            },
            later,
        );
        let d = p.get(id(1));
        assert_eq!((d.link, d.last_seen), (Link::Offline, Some(later)));
        assert_eq!(d.problem.as_deref(), Some("closed"));
        assert_eq!(p.connected(), 0);
    }

    #[test]
    fn only_direct_connections_on_this_network_give_link_addresses() {
        let mut p = Peers::default();
        let t = SystemTime::UNIX_EPOCH;
        let connect = |p: &mut Peers, n: u8, route: Route| {
            p.node_event(
                &NodeEvent::Connected {
                    peer: id(n),
                    name: String::new(),
                    route,
                },
                t,
            );
        };
        let direct = |addr: &str| Route::Direct {
            addr: format!("tcp://{addr}"),
            incoming: false,
        };
        connect(&mut p, 1, direct("192.168.0.9:22000"));
        connect(&mut p, 2, direct("8.8.8.8:22000"));
        connect(
            &mut p,
            3,
            Route::Relay {
                relay: "relay://x".into(),
                incoming: false,
            },
        );
        connect(&mut p, 4, direct("10.0.0.4:22000"));
        let ips =
            |p: &Peers| -> Vec<String> { p.link_ips().iter().map(ToString::to_string).collect() };
        assert_eq!(ips(&p), ["10.0.0.4", "192.168.0.9"]);
        p.node_event(
            &NodeEvent::Disconnected {
                peer: id(4),
                reason: "closed".into(),
            },
            t,
        );
        assert_eq!(ips(&p), ["192.168.0.9"]);
    }

    #[test]
    fn a_direct_lan_connection_is_local() {
        let mut p = Peers::default();
        let route = Route::Direct {
            addr: "192.168.0.9:22000".into(),
            incoming: true,
        };
        p.node_event(
            &NodeEvent::Connected {
                peer: id(2),
                name: String::new(),
                route,
            },
            SystemTime::UNIX_EPOCH,
        );
        assert_eq!(p.get(id(2)).link, Link::Local);
        assert_eq!(p.link_ips(), ["192.168.0.9".parse::<IpAddr>().unwrap()]);
        assert_eq!(
            p.get(id(3)).link,
            Link::Offline,
            "unknown devices are offline"
        );
    }

    #[test]
    fn when_a_device_was_last_seen_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("fades-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("last-seen.json");
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_001);
        let mut p = Peers::default();
        p.map.entry(id(1)).or_default().last_seen = Some(at);
        p.save_seen(&path);
        let back = Peers::load_seen(&path);
        assert_eq!(back.get(id(1)).last_seen, Some(at));
        assert_eq!(back.get(id(2)).last_seen, None);
        assert_eq!(Peers::load_seen(&dir.join("none.json")), Peers::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
