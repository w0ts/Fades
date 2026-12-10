//! Bonjour discovery of `_fades-sync._tcp` on the local network.
//!
//! The desktop advertises its name, port and a short fingerprint prefix; the
//! tablet browses and offers what it finds. Discovery only finds an address:
//! the tablet still pairs with the QR code, which carries the full
//! fingerprint, so a lookalike on the network gets nowhere.

use std::collections::HashMap;
use std::net::Ipv4Addr;

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::identity::Fingerprint;
use crate::{Error, Result};

pub const SERVICE_TYPE: &str = "_fades-sync._tcp.local.";
/// Receivers of send and accept: devices with Receive on. Only these are
/// announced under this type, and only while Receive is on.
pub const SHARE_SERVICE_TYPE: &str = "_fades-share._tcp.local.";
/// How many hex digits of the fingerprint the TXT record carries.
const FP_PREFIX: usize = 16;

/// A desktop seen on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub addresses: Vec<Ipv4Addr>,
    pub port: u16,
    /// The start of the certificate fingerprint, for telling devices apart.
    pub fingerprint_prefix: String,
}

impl Found {
    /// The whole fingerprint, when the announcement carried one (a receiver
    /// of offers does).
    pub fn fingerprint(&self) -> Option<Fingerprint> {
        Fingerprint::from_hex(&self.fingerprint_prefix)
    }
}

fn mdns(e: &mdns_sd::Error) -> Error {
    Error::Io(std::io::Error::other(e.to_string()))
}

/// The TXT properties a desktop advertises. A receiver of offers carries the
/// whole fingerprint (a sender pins the certificate it must find there); a
/// computer only a prefix.
fn txt(fingerprint: &Fingerprint, whole: bool) -> HashMap<String, String> {
    let hex = fingerprint.to_hex();
    let shown = if whole { &hex[..] } else { &hex[..FP_PREFIX] };
    HashMap::from([
        ("fp".to_string(), shown.to_string()),
        ("v".to_string(), crate::wire::PROTOCOL_VERSION.to_string()),
    ])
}

/// Reads what a resolved service says; `None` when it has no usable address.
fn found(instance: &str, addresses: &[Ipv4Addr], port: u16, fp: Option<&str>) -> Option<Found> {
    if addresses.is_empty() || port == 0 {
        return None;
    }
    let mut addresses = addresses.to_vec();
    addresses.sort();
    Some(Found {
        name: instance.to_string(),
        addresses,
        port,
        fingerprint_prefix: fp.unwrap_or_default().to_string(),
    })
}

/// Keeps the service announced until dropped.
pub struct Advertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl std::fmt::Debug for Advertiser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Advertiser({})", self.fullname)
    }
}

impl Advertiser {
    /// Announces `name` on `port`. `host_name` is this machine's name
    /// (without `.local.`); the addresses are the machine's own.
    pub fn start(
        name: &str,
        host_name: &str,
        port: u16,
        fingerprint: &Fingerprint,
    ) -> Result<Self> {
        Self::announce(SERVICE_TYPE, name, host_name, port, fingerprint, false)
    }

    /// Announces this device as a receiver of offers (Receive is on).
    pub fn start_share(
        name: &str,
        host_name: &str,
        port: u16,
        fingerprint: &Fingerprint,
    ) -> Result<Self> {
        Self::announce(SHARE_SERVICE_TYPE, name, host_name, port, fingerprint, true)
    }

    fn announce(
        service: &str,
        name: &str,
        host_name: &str,
        port: u16,
        fingerprint: &Fingerprint,
        whole: bool,
    ) -> Result<Self> {
        let daemon = ServiceDaemon::new().map_err(|e| mdns(&e))?;
        let info = ServiceInfo::new(
            service,
            name,
            &format!("{host_name}.local."),
            "",
            port,
            txt(fingerprint, whole),
        )
        .map_err(|e| mdns(&e))?
        .enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info).map_err(|e| mdns(&e))?;
        Ok(Self { daemon, fullname })
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// Browses for desktops until dropped; `events` yields what is found.
pub struct Browser {
    daemon: ServiceDaemon,
    events: Receiver<ServiceEvent>,
    service: &'static str,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Browser(..)")
    }
}

impl Browser {
    pub fn start() -> Result<Self> {
        Self::browse(SERVICE_TYPE)
    }

    /// Looks for the devices that take offers.
    pub fn start_share() -> Result<Self> {
        Self::browse(SHARE_SERVICE_TYPE)
    }

    fn browse(service: &'static str) -> Result<Self> {
        let daemon = ServiceDaemon::new().map_err(|e| mdns(&e))?;
        let events = daemon.browse(service).map_err(|e| mdns(&e))?;
        Ok(Self {
            daemon,
            events,
            service,
        })
    }

    /// Waits up to `timeout` for the next resolved desktop.
    pub fn next(&self, timeout: std::time::Duration) -> Option<Found> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(std::time::Instant::now())?;
            if let ServiceEvent::ServiceResolved(service) = self.events.recv_timeout(left).ok()? {
                let addresses: Vec<Ipv4Addr> = service.get_addresses_v4().into_iter().collect();
                let instance = service
                    .get_fullname()
                    .strip_suffix(self.service)
                    .map_or(service.get_fullname(), |n| n.trim_end_matches('.'));
                let fp = service.get_property_val_str("fp");
                if let Some(found) = found(instance, &addresses, service.get_port(), fp) {
                    return Some(found);
                }
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_txt_record_carries_a_prefix_never_the_whole_fingerprint() {
        let fp = Fingerprint::from_bytes([0xab; 32]);
        let props = txt(&fp, false);
        assert_eq!(props["fp"], "abababababababab");
        assert_eq!(txt(&fp, true)["fp"], fp.to_hex());
        assert_eq!(props["v"], crate::wire::PROTOCOL_VERSION.to_string());
    }

    #[test]
    fn a_service_without_an_address_or_port_is_ignored() {
        let a = Ipv4Addr::new(192, 168, 1, 9);
        assert!(found("Mac", &[], 5000, None).is_none());
        assert!(found("Mac", &[a], 0, None).is_none());
        let f = found("Mac", &[a, Ipv4Addr::new(10, 0, 0, 2)], 5000, Some("ab")).unwrap();
        assert_eq!(f.addresses[0], Ipv4Addr::new(10, 0, 0, 2));
        assert_eq!(f.fingerprint_prefix, "ab");
    }
}
