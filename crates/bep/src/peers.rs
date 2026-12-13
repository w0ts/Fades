//! The table of devices this node talks to: who they are and where to try.

use crate::device_id::DeviceId;
use crate::relay::RelayServer;

/// The address word that means "look it up through discovery".
pub const DYNAMIC: &str = "dynamic";

/// A device of the user's own that this node syncs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub device_id: DeviceId,
    /// Shown in the interface; the peer's own name arrives in its greeting.
    pub name: String,
    /// Static addresses to try: `host`, `host:port`, `tcp://host:port`, or
    /// `relay://host:port/?id=...`. Empty or `"dynamic"` means: ask
    /// discovery (when it is switched on). Only the `host:port` forms are
    /// dialled when discovery is off.
    pub addresses: Vec<String>,
    /// How this node lists the peer, told in the greeting (the
    /// application's word; empty: nothing is said).
    pub role: String,
}

impl Peer {
    /// A peer found through discovery only.
    pub fn new(device_id: DeviceId, name: impl Into<String>) -> Self {
        Self {
            device_id,
            name: name.into(),
            addresses: Vec::new(),
            role: String::new(),
        }
    }

    /// The peer with the word its greeting tells about how it is listed.
    #[must_use]
    pub fn with_role(mut self, role: impl Into<String>) -> Self {
        self.role = role.into();
        self
    }

    #[must_use]
    pub fn with_addresses(mut self, addresses: Vec<String>) -> Self {
        self.addresses = addresses;
        self
    }

    /// True when discovery should be asked for this peer's addresses.
    pub(crate) fn wants_lookup(&self) -> bool {
        self.addresses.is_empty() || self.addresses.iter().any(|a| a == DYNAMIC)
    }
}

/// How near an address is: 0 the local network, 1 the internet, 2 a relay.
/// Candidates are tried in this order (LAN before WAN before relay).
pub(crate) fn rank_of_host(host: &str) -> u8 {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        let near = match ip {
            std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback()
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
            }
        };
        return u8::from(!near);
    }
    u8::from(!bare.to_ascii_lowercase().ends_with(".local"))
}

/// A place to try, in the order they are tried: LAN, then internet, then relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Candidate {
    Direct(String),
    Relay(RelayServer),
}

/// Sorts address strings into candidates, direct first, no duplicates.
/// Forms the crate cannot use (`quic://`, unreadable text) are dropped.
pub(crate) fn candidates(addresses: &[String]) -> Vec<Candidate> {
    let mut direct = Vec::new();
    let mut relayed = Vec::new();
    for raw in addresses {
        let text = raw.trim();
        if text == DYNAMIC || text.is_empty() {
            continue;
        }
        if text.starts_with("relay://") {
            if let Ok(relay) = RelayServer::parse(text) {
                let c = Candidate::Relay(relay);
                if !relayed.contains(&c) {
                    relayed.push(c);
                }
            }
            continue;
        }
        let bare = ["tcp://", "tcp4://", "tcp6://"]
            .iter()
            .find_map(|p| text.strip_prefix(p))
            .unwrap_or(text);
        if bare.contains("://") {
            continue;
        }
        let c = Candidate::Direct(crate::session::with_port(bare));
        if !direct.contains(&c) {
            direct.push(c);
        }
    }
    // Stable: addresses of the same standing keep the order they came in.
    direct.sort_by_key(|c| match c {
        Candidate::Direct(addr) => {
            rank_of_host(addr.rsplit_once(':').map_or(addr.as_str(), |(h, _)| h))
        }
        Candidate::Relay(_) => 2,
    });
    direct.extend(relayed);
    direct
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_sorted_and_cleaned() {
        let list: Vec<String> = [
            "relay://r.example:22067/",
            "tcp://10.0.0.5:22000",
            "nas.local",
            "quic://x:1",
            "dynamic",
            "10.0.0.5:22000",
            "junk://",
        ]
        .map(String::from)
        .to_vec();
        let found = candidates(&list);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0], Candidate::Direct("10.0.0.5:22000".into()));
        assert_eq!(found[1], Candidate::Direct("nas.local:22000".into()));
        assert!(matches!(found[2], Candidate::Relay(_)));
    }

    #[test]
    fn lan_comes_before_internet_before_relay() {
        let list: Vec<String> = [
            "relay://r.example:22067/",
            "tcp://203.0.113.5:22000",
            "tcp://[2001:db8::1]:22000",
            "tcp://192.168.1.9:22000",
            "tcp://[fd00::9]:22000",
        ]
        .map(String::from)
        .to_vec();
        let found = candidates(&list);
        let kinds: Vec<String> = found
            .iter()
            .map(|c| match c {
                Candidate::Direct(a) => a.clone(),
                Candidate::Relay(_) => "relay".into(),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "192.168.1.9:22000",
                "[fd00::9]:22000",
                "203.0.113.5:22000",
                "[2001:db8::1]:22000",
                "relay"
            ]
        );
    }

    #[test]
    fn lookup_is_wanted_without_addresses_or_with_dynamic() {
        let id = crate::Identity::generate().unwrap().device_id();
        assert!(Peer::new(id, "a").wants_lookup());
        assert!(
            Peer::new(id, "a")
                .with_addresses(vec!["dynamic".into()])
                .wants_lookup()
        );
        assert!(
            !Peer::new(id, "a")
                .with_addresses(vec!["h:1".into()])
                .wants_lookup()
        );
    }
}
