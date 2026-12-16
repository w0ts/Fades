//! Fades Sync without cellular data (the default on a phone): the node runs
//! only while the device has a Wi-Fi or wired network. A phone's cellular
//! interfaces are `pdp_ip*`; Wi-Fi and wired ones are `en*`.

use std::net::IpAddr;
use std::time::{Duration, Instant};

/// How often the interfaces are read again.
const RECHECK: Duration = Duration::from_secs(3);

/// Whether one of `interfaces` (name, address) is a Wi-Fi or wired network
/// with an address that reaches beyond the link.
pub fn on_wifi<'a>(interfaces: impl IntoIterator<Item = (&'a str, IpAddr)>) -> bool {
    interfaces.into_iter().any(|(name, ip)| {
        name.starts_with("en")
            && !ip.is_loopback()
            && !ip.is_unspecified()
            && match ip {
                IpAddr::V4(v4) => !v4.is_link_local(),
                IpAddr::V6(v6) => !v6.is_unicast_link_local(),
            }
    })
}

/// Whether Sync may use the network now: cellular allowed, or a Wi-Fi or
/// wired network there.
pub fn may_sync(cellular_allowed: bool, wifi: bool) -> bool {
    cellular_allowed || wifi
}

/// The device's interfaces, read at most every [`RECHECK`].
#[derive(Debug, Default)]
pub struct WifiWatch {
    last: Option<(Instant, bool)>,
    /// Sync waits for a Wi-Fi or wired network (cellular data is off).
    pub waiting: bool,
}

impl WifiWatch {
    /// Whether a Wi-Fi or wired network is there (read again when due).
    pub fn on_wifi(&mut self, now: Instant) -> bool {
        if let Some((at, wifi)) = self.last
            && now.saturating_duration_since(at) < RECHECK
        {
            return wifi;
        }
        let wifi = match if_addrs::get_if_addrs() {
            Ok(found) => on_wifi(found.iter().map(|i| (i.name.as_str(), i.ip()))),
            Err(e) => {
                log::warn!("fades sync: the network interfaces could not be read: {e}");
                // Unknown: the network is not held back.
                true
            }
        };
        self.last = Some((now, wifi));
        wifi
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn wifi_is_an_en_interface_with_a_routable_address() {
        assert!(on_wifi([
            ("lo0", ip("127.0.0.1")),
            ("en0", ip("192.168.1.20"))
        ]));
        assert!(on_wifi([("en0", ip("2a02:a03f::1"))]));
    }

    #[test]
    fn cellular_alone_or_a_link_local_address_is_no_wifi() {
        assert!(!on_wifi([
            ("pdp_ip0", ip("10.20.30.40")),
            ("lo0", ip("127.0.0.1"))
        ]));
        assert!(!on_wifi([
            ("en0", ip("169.254.3.4")),
            ("en0", ip("fe80::1"))
        ]));
        assert!(!on_wifi([]));
    }

    #[test]
    fn without_wifi_sync_waits_unless_cellular_is_allowed() {
        assert!(may_sync(false, true));
        assert!(!may_sync(false, false));
        assert!(may_sync(true, false));
    }
}
