//! Why a device can or cannot be reached, folded from the node's events and
//! told in plain words, source by source: the discovery servers (what they
//! answered, their errors), this network (mDNS, broadcast), relays, port
//! forwarding, and what this device announced. Pure: the page only draws
//! the lines.

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use fades_bep::{DeviceId, NodeEvent};

use super::settings::{Feature, Network};
use crate::i18n::tr;
use crate::wifi_sync::rules::ago;

/// Something heard, when, and whether it went well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub at: SystemTime,
    pub ok: bool,
    pub text: String,
}

impl Stamp {
    fn new(at: SystemTime, ok: bool, text: impl Into<String>) -> Self {
        Self {
            at,
            ok,
            text: text.into(),
        }
    }
}

/// The ways a device is heard on this network, as the node names them.
const LOCAL_WAYS: [(&str, Feature, &str); 2] = [
    ("mDNS", Feature::Mdns, "This network (mDNS)"),
    (
        "broadcast",
        Feature::LocalDiscovery,
        "This network (broadcast)",
    ),
];

/// Said for a way of finding devices on this network while the system
/// refuses the app the local network (iOS local network privacy).
const LOCAL_ACCESS_OFF: &str = "Local network access is off for Fades: switch it on in Settings > Privacy & Security > Local Network.";

/// What the node said about reaching and being reached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Reach {
    /// The addresses the last successful announcement carried.
    pub announced: Option<(SystemTime, Vec<String>)>,
    /// Per discovery server: the last announcement's or lookup's outcome.
    pub servers: BTreeMap<String, Stamp>,
    /// Per device, per server: what the last lookup answered.
    pub lookups: BTreeMap<DeviceId, BTreeMap<String, Stamp>>,
    /// Per device, per way (mDNS, broadcast): when it was heard, where.
    pub local: BTreeMap<DeviceId, BTreeMap<String, Stamp>>,
    /// The ways (mDNS) the system refuses the local network now.
    pub local_denied: BTreeSet<String>,
    pub relay: Option<Stamp>,
    pub port_map: Option<Stamp>,
    pub last_error: Option<Stamp>,
}

/// The host part of a server URL, which is what a person recognises.
fn host_of(server: &str) -> &str {
    let rest = server.split_once("://").map_or(server, |(_, r)| r);
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..end];
    authority.strip_suffix(":443").unwrap_or(authority)
}

impl Reach {
    /// Takes one node event.
    pub fn take(&mut self, event: &NodeEvent, now: SystemTime) {
        match event {
            NodeEvent::DiscoveryAnnounced { server, addresses } => {
                self.announced = Some((now, addresses.clone()));
                let text = format!("{} {}", tr("announced"), addresses.join(", "));
                self.servers
                    .insert(host_of(server).to_owned(), Stamp::new(now, true, text));
            }
            NodeEvent::DiscoveryFailed { server, reason } => {
                self.servers
                    .insert(host_of(server).to_owned(), Stamp::new(now, false, reason));
            }
            NodeEvent::LookedUp {
                peer,
                server,
                addresses,
            } => {
                let stamp = Stamp::new(now, !addresses.is_empty(), addresses.join(", "));
                self.lookups
                    .entry(*peer)
                    .or_default()
                    .insert(host_of(server).to_owned(), stamp);
            }
            NodeEvent::FoundLocally {
                peer,
                how,
                addresses,
            } => {
                let stamp = Stamp::new(now, true, addresses.join(", "));
                self.local
                    .entry(*peer)
                    .or_default()
                    .insert(how.clone(), stamp);
            }
            NodeEvent::LocalAccess { how, denied: true } => {
                self.local_denied.insert(how.clone());
            }
            NodeEvent::LocalAccess { how, denied: false } => {
                self.local_denied.remove(how);
            }
            NodeEvent::RelayJoined { relay } => {
                self.relay = Some(Stamp::new(now, true, host_of(relay)));
            }
            NodeEvent::RelayLost { reason } => self.relay = Some(Stamp::new(now, false, reason)),
            NodeEvent::PortMapped { protocol, address } => {
                self.port_map = Some(Stamp::new(now, true, format!("{address} ({protocol})")));
            }
            NodeEvent::PortMapFailed { reason } => {
                self.port_map = Some(Stamp::new(now, false, reason));
            }
            NodeEvent::Error(text) => self.last_error = Some(Stamp::new(now, false, text)),
            _ => {}
        }
    }

    /// Why device `peer` is or is not found, one line per source.
    pub fn device_lines(
        &self,
        peer: DeviceId,
        network: &Network,
        ios: bool,
        now: SystemTime,
    ) -> Vec<String> {
        let since = |at: SystemTime| ago(now.duration_since(at).unwrap_or_default());
        let mut lines = Vec::new();
        if network.runs(Feature::Discovery) {
            match self.lookups.get(&peer).filter(|m| !m.is_empty()) {
                None => lines.push(tr("Global discovery: not asked yet.").to_owned()),
                Some(answers) => {
                    for (server, s) in answers {
                        let said = if s.ok {
                            format!("{} {}", tr("knows it at"), s.text)
                        } else {
                            tr("does not know it: it has not announced itself (is Fades open on it, with Fades Sync on and Discoverable on?)").to_owned()
                        };
                        lines.push(format!(
                            "{} {server}: {said} ({})",
                            tr("Global discovery,"),
                            since(s.at)
                        ));
                    }
                }
            }
            for (server, s) in self.servers.iter().filter(|(_, s)| !s.ok) {
                lines.push(format!(
                    "{} {server}: {} ({})",
                    tr("Global discovery,"),
                    s.text,
                    since(s.at)
                ));
            }
        } else {
            lines.push(tr("Global discovery: off.").to_owned());
        }
        for (how, feature, title) in LOCAL_WAYS {
            if feature == Feature::LocalDiscovery && ios {
                continue;
            }
            let said = if !network.runs(feature) {
                tr("off.").to_owned()
            } else if self.local_denied.contains(how) {
                tr(LOCAL_ACCESS_OFF).to_owned()
            } else if let Some(s) = self.local.get(&peer).and_then(|m| m.get(how)) {
                format!("{} {} ({})", tr("heard at"), s.text, since(s.at))
            } else {
                tr("not heard.").to_owned()
            };
            lines.push(format!("{}: {said}", tr(title)));
        }
        lines.push(self.relay_line(network, now));
        lines
    }

    fn relay_line(&self, network: &Network, now: SystemTime) -> String {
        let since = |at: SystemTime| ago(now.duration_since(at).unwrap_or_default());
        let said = if network.runs(Feature::Relay) {
            match &self.relay {
                Some(s) if s.ok => {
                    format!("{} {} ({})", tr("this device holds"), s.text, since(s.at))
                }
                Some(s) => format!("{} ({})", s.text, since(s.at)),
                None => tr("none joined yet.").to_owned(),
            }
        } else {
            tr("off.").to_owned()
        };
        format!("{}: {said}", tr("Relays"))
    }

    /// This device: what it announced, each server's last word, relay, port
    /// forwarding, the last error.
    pub fn this_device_lines(&self, network: &Network, now: SystemTime) -> Vec<String> {
        let since = |at: SystemTime| ago(now.duration_since(at).unwrap_or_default());
        let mut lines = Vec::new();
        match &self.announced {
            Some((at, list)) => lines.push(format!(
                "{} {} ({})",
                tr("Announced addresses:"),
                list.join(", "),
                since(*at)
            )),
            None if network.runs(Feature::Discovery) => {
                lines.push(tr("Announced addresses: none yet.").to_owned());
            }
            None => lines.push(tr("Global discovery is off: nothing is announced.").to_owned()),
        }
        for (server, s) in &self.servers {
            lines.push(format!("{server}: {} ({})", s.text, since(s.at)));
        }
        lines.push(self.relay_line(network, now));
        let mapped = if network.runs(Feature::Nat) {
            match &self.port_map {
                Some(s) => format!("{} ({})", s.text, since(s.at)),
                None => tr("not tried yet.").to_owned(),
            }
        } else {
            tr("off.").to_owned()
        };
        lines.push(format!("{}: {mapped}", tr("Port forwarding")));
        for (how, feature, title) in LOCAL_WAYS {
            if network.runs(feature) && self.local_denied.contains(how) {
                lines.push(format!("{}: {}", tr(title), tr(LOCAL_ACCESS_OFF)));
            }
        }
        if let Some(s) = &self.last_error {
            lines.push(format!(
                "{} {} ({})",
                tr("Last error:"),
                s.text,
                since(s.at)
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::sync_host::settings::SyncSettings;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    const SERVER: &str = "https://discovery.example.net:443/v2/";

    #[test]
    fn server_urls_show_as_hosts() {
        assert_eq!(host_of(SERVER), "discovery.example.net");
        assert_eq!(host_of("relay://1.2.3.4:22067/?id=X"), "1.2.3.4:22067");
        assert_eq!(host_of("plain"), "plain");
    }

    #[test]
    fn a_device_nobody_knows_says_so_source_by_source() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let all = SyncSettings::default().network(false);
        let mut r = Reach::default();
        let lines = r.device_lines(id(2), &all, false, now);
        assert_eq!(lines[0], "Global discovery: not asked yet.");
        assert!(lines.iter().any(|l| l == "This network (mDNS): not heard."));
        assert!(lines.iter().any(|l| l == "Relays: none joined yet."));
        r.take(
            &NodeEvent::LookedUp {
                peer: id(2),
                server: SERVER.into(),
                addresses: Vec::new(),
            },
            now,
        );
        r.take(
            &NodeEvent::DiscoveryFailed {
                server: "https://other.example.net:443/v2/".into(),
                reason: "timed out".into(),
            },
            now,
        );
        let lines = r.device_lines(id(2), &all, false, now);
        assert!(
            lines[0].starts_with("Global discovery, discovery.example.net: does not know it"),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l == "Global discovery, other.example.net: timed out (just now)"),
            "{lines:?}"
        );
        let ios = r.device_lines(id(2), &all, true, now);
        assert!(!ios.iter().any(|l| l.contains("broadcast")), "not on iOS");
    }

    #[test]
    fn what_was_heard_and_what_is_off_are_told() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let mut r = Reach::default();
        r.take(
            &NodeEvent::FoundLocally {
                peer: id(2),
                how: "mDNS".into(),
                addresses: vec!["tcp://192.168.1.4:22000".into()],
            },
            now - Duration::from_secs(120),
        );
        r.take(
            &NodeEvent::LookedUp {
                peer: id(2),
                server: SERVER.into(),
                addresses: vec!["tcp://8.8.8.8:22000".into()],
            },
            now,
        );
        r.take(
            &NodeEvent::RelayJoined {
                relay: "relay://5.6.7.8:22067/?id=X".into(),
            },
            now,
        );
        let lines = r.device_lines(id(2), &SyncSettings::default().network(false), false, now);
        assert!(lines.contains(&"Global discovery, discovery.example.net: knows it at tcp://8.8.8.8:22000 (just now)".to_owned()), "{lines:?}");
        assert!(
            lines.contains(
                &"This network (mDNS): heard at tcp://192.168.1.4:22000 (2 min ago)".to_owned()
            ),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"Relays: this device holds 5.6.7.8:22067 (just now)".to_owned()),
            "{lines:?}"
        );
        let off = SyncSettings::default()
            .with_feature(Feature::Discovery, false)
            .with_feature(Feature::Relay, false)
            .network(false);
        let lines = r.device_lines(id(2), &off, false, now);
        assert_eq!(lines[0], "Global discovery: off.");
        assert!(lines.contains(&"Relays: off.".to_owned()));
    }

    #[test]
    fn a_refused_local_network_says_where_to_switch_it_on() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let all = SyncSettings::default().network(true);
        let off = "This network (mDNS): Local network access is off for Fades: switch it on in Settings > Privacy & Security > Local Network.";
        let mut r = Reach::default();
        let access = |denied| NodeEvent::LocalAccess {
            how: "mDNS".into(),
            denied,
        };
        r.take(&access(true), now);
        assert!(
            r.device_lines(id(2), &all, true, now)
                .contains(&off.to_owned())
        );
        assert!(r.this_device_lines(&all, now).contains(&off.to_owned()));
        let no_mdns = SyncSettings::default()
            .with_feature(Feature::Mdns, false)
            .network(true);
        assert!(
            r.device_lines(id(2), &no_mdns, true, now)
                .contains(&"This network (mDNS): off.".to_owned()),
            "switched off says off"
        );
        r.take(&access(false), now);
        assert!(
            r.device_lines(id(2), &all, true, now)
                .contains(&"This network (mDNS): not heard.".to_owned())
        );
        assert!(!r.this_device_lines(&all, now).iter().any(|l| l == off));
    }

    #[test]
    fn this_device_shows_what_it_announced_and_the_last_error() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let all = SyncSettings::default().network(false);
        let mut r = Reach::default();
        assert_eq!(
            r.this_device_lines(&all, now)[0],
            "Announced addresses: none yet."
        );
        r.take(
            &NodeEvent::DiscoveryAnnounced {
                server: SERVER.into(),
                addresses: vec!["tcp://:22000".into()],
            },
            now,
        );
        r.take(
            &NodeEvent::PortMapFailed {
                reason: "no router answered".into(),
            },
            now,
        );
        r.take(&NodeEvent::Error("mDNS: no interface".into()), now);
        let lines = r.this_device_lines(&all, now);
        assert_eq!(lines[0], "Announced addresses: tcp://:22000 (just now)");
        assert!(
            lines.contains(&"discovery.example.net: announced tcp://:22000 (just now)".to_owned())
        );
        assert!(lines.contains(&"Port forwarding: no router answered (just now)".to_owned()));
        assert!(
            lines
                .last()
                .is_some_and(|l| l.starts_with("Last error: mDNS"))
        );
    }
}
