//! LAN discovery through mDNS / DNS-SD (Bonjour), on every platform. Each
//! node advertises `_fades-bep._tcp` with its device ID and listen port in
//! the TXT record and browses for the same service; what it finds is only
//! ever offered as an address for a device that is already in the peer table.
//!
//! On iOS the default transport is not available: `mdns-sd` sends raw
//! multicast, which iOS allows only with an entitlement the app does not
//! have. There the app gives its own transport through the system's DNS-SD
//! service (see the app's `sync_host::bonjour_dnssd`), with the same service
//! type, instance name (the short device ID) and TXT record, so desktops and
//! iPads find each other.
//!
//! The service name is deliberately not `_fades-sync._tcp` (that is the
//! existing device link in `crates/wifisync`) and not `_fades-share._tcp`
//! (Fades Share): the three never see each other's records.
//!
//! The network sits behind [`MdnsTransport`]; the real one uses `mdns-sd`
//! (already used by `crates/wifisync`), tests use an in-process fake.

use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use crate::device_id::DeviceId;
use crate::{Error, Result};

pub const SERVICE_TYPE: &str = "_fades-bep._tcp.local.";
/// The TXT key that carries the full device ID.
pub const TXT_ID: &str = "id";
/// The TXT key that carries the device's name, for lists of nearby devices.
/// Only a label to show: the device ID is the identity.
pub const TXT_NAME: &str = "name";
/// The most characters of a name that is announced or shown.
const NAME_CHARS: usize = 60;
/// The most bytes of a name in a TXT entry (an entry holds 255 bytes).
const NAME_BYTES: usize = 200;

/// What we advertise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advert {
    pub device: DeviceId,
    pub port: u16,
    /// This machine's name for the `.local.` host (letters, digits, `-`).
    pub host_name: String,
}

/// What a browse found: a device and where it listens on the LAN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub device: DeviceId,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    /// The name it announced (cleaned), when it announced one.
    pub name: Option<String>,
}

impl Found {
    /// `tcp://ip:port` forms, IPv6 link-local addresses left out (no scope
    /// is known for them).
    pub fn as_addresses(&self) -> Vec<String> {
        self.addresses
            .iter()
            .filter(|ip| match ip {
                IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) != 0xfe80,
                IpAddr::V4(_) => true,
            })
            .map(|ip| match ip {
                IpAddr::V4(v4) => format!("tcp://{v4}:{}", self.port),
                IpAddr::V6(v6) => format!("tcp://[{v6}]:{}", self.port),
            })
            .collect()
    }
}

/// A running advertisement plus browse; dropping it stops both.
pub trait MdnsSession: Send {
    /// The next resolved device, or `None` after `wait`.
    fn next(&mut self, wait: Duration) -> Option<Found>;
    /// `true` while the system refuses this app the local network (iOS
    /// local network privacy); the node tells it as a
    /// [`crate::NodeEvent::LocalAccess`].
    fn denied(&self) -> bool {
        false
    }
}

pub trait MdnsTransport: Send + Sync + fmt::Debug {
    fn start(&self, advert: &Advert) -> Result<Box<dyn MdnsSession>>;

    /// Browses only, without announcing this device (the list of nearby
    /// devices of the Add device dialog). Dropping the session stops it.
    fn browse(&self) -> Result<Box<dyn MdnsSession>> {
        Err(Error::Config(
            "this mDNS transport cannot browse alone".to_string(),
        ))
    }
}

/// Switch for mDNS discovery; `None` in `NodeConfig` is off.
#[derive(Debug, Clone, Default)]
pub struct MdnsConfig {
    /// `None` means the real `mdns-sd` transport.
    pub transport: Option<Arc<dyn MdnsTransport>>,
}

pub fn host_label(name: &str) -> String {
    let label: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let label = label.trim_matches('-');
    if label.is_empty() {
        "fades".to_string()
    } else {
        label.chars().take(40).collect()
    }
}

/// Reads a resolved record's TXT id; a record without a valid one is ignored.
pub fn device_of(txt_id: Option<&str>) -> Option<DeviceId> {
    DeviceId::parse(txt_id?).ok()
}

/// A name as announced or read from a TXT record: no control characters,
/// trimmed, limited in characters and in bytes. `None` when nothing is left
/// (an older device announces no name).
pub fn clean_announced_name(raw: Option<&str>) -> Option<String> {
    let mut bytes = 0;
    let name: String = raw?
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_CHARS)
        .take_while(|c| {
            bytes += c.len_utf8();
            bytes <= NAME_BYTES
        })
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The real transport (`mdns-sd`), not on iOS: see the module text.
#[derive(Debug, Default)]
pub struct SystemMdns;

#[cfg(target_os = "ios")]
impl MdnsTransport for SystemMdns {
    fn start(&self, _advert: &Advert) -> Result<Box<dyn MdnsSession>> {
        Err(Error::Config(
            "mDNS on iOS needs the app's Bonjour transport".to_string(),
        ))
    }
}

#[cfg(not(target_os = "ios"))]
struct SystemSession {
    daemon: mdns_sd::ServiceDaemon,
    /// `None` for a session that only browses.
    fullname: Option<String>,
    events: mdns_sd::Receiver<mdns_sd::ServiceEvent>,
}

#[cfg(not(target_os = "ios"))]
impl MdnsTransport for SystemMdns {
    fn start(&self, advert: &Advert) -> Result<Box<dyn MdnsSession>> {
        let fail = |e: mdns_sd::Error| Error::Config(format!("mDNS: {e}"));
        let daemon = mdns_sd::ServiceDaemon::new().map_err(fail)?;
        let instance = advert.device.short_text();
        let name = clean_announced_name(Some(&advert.host_name)).unwrap_or_default();
        let txt = [(TXT_ID, advert.device.to_string()), (TXT_NAME, name)];
        let info = mdns_sd::ServiceInfo::new(
            SERVICE_TYPE,
            &instance,
            &format!("{}.local.", host_label(&advert.host_name)),
            "",
            advert.port,
            &txt[..],
        )
        .map_err(fail)?
        .enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info).map_err(fail)?;
        let events = daemon.browse(SERVICE_TYPE).map_err(fail)?;
        Ok(Box::new(SystemSession {
            daemon,
            fullname: Some(fullname),
            events,
        }))
    }

    fn browse(&self) -> Result<Box<dyn MdnsSession>> {
        let fail = |e: mdns_sd::Error| Error::Config(format!("mDNS: {e}"));
        let daemon = mdns_sd::ServiceDaemon::new().map_err(fail)?;
        let events = daemon.browse(SERVICE_TYPE).map_err(fail)?;
        Ok(Box::new(SystemSession {
            daemon,
            fullname: None,
            events,
        }))
    }
}

#[cfg(not(target_os = "ios"))]
impl MdnsSession for SystemSession {
    fn next(&mut self, wait: Duration) -> Option<Found> {
        let end = std::time::Instant::now() + wait;
        loop {
            let left = end.checked_duration_since(std::time::Instant::now())?;
            if let mdns_sd::ServiceEvent::ServiceResolved(service) =
                self.events.recv_timeout(left).ok()?
            {
                let device = device_of(service.get_property_val_str(TXT_ID))?;
                let addresses: Vec<IpAddr> = service
                    .get_addresses()
                    .iter()
                    .map(mdns_sd::ScopedIp::to_ip_addr)
                    .collect();
                if !addresses.is_empty() {
                    return Some(Found {
                        device,
                        addresses,
                        port: service.get_port(),
                        name: clean_announced_name(service.get_property_val_str(TXT_NAME)),
                    });
                }
            }
        }
    }
}

#[cfg(not(target_os = "ios"))]
impl Drop for SystemSession {
    fn drop(&mut self) {
        if let Some(fullname) = &self.fullname {
            let _ = self.daemon.unregister(fullname);
        }
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_labels_are_safe() {
        assert_eq!(host_label("Mo's MacBook"), "Mo-s-MacBook");
        assert_eq!(host_label("***"), "fades");
        assert_eq!(host_label(&"a".repeat(100)).len(), 40);
    }

    #[test]
    fn announced_names_are_cleaned_and_limited() {
        assert_eq!(
            clean_announced_name(Some(" Mo's iPad\n")),
            Some("Mo's iPad".to_owned())
        );
        assert_eq!(clean_announced_name(Some("a\u{7}b")), Some("ab".to_owned()));
        assert_eq!(clean_announced_name(Some("   ")), None);
        assert_eq!(clean_announced_name(None), None);
        let long = clean_announced_name(Some(&"x".repeat(500))).expect("name");
        assert_eq!(long.chars().count(), NAME_CHARS);
        let wide = clean_announced_name(Some(&"\u{1F3A7}".repeat(100))).expect("name");
        assert!(wide.len() <= NAME_BYTES, "{}", wide.len());
    }

    #[test]
    fn addresses_skip_link_local_v6() {
        let f = Found {
            device: DeviceId::from_bytes([1; 32]),
            addresses: vec![
                "192.168.1.5".parse().unwrap(),
                "fe80::1".parse().unwrap(),
                "fd00::5".parse().unwrap(),
            ],
            port: 22000,
            name: None,
        };
        assert_eq!(
            f.as_addresses(),
            ["tcp://192.168.1.5:22000", "tcp://[fd00::5]:22000"]
        );
    }

    #[test]
    fn the_service_is_not_one_of_the_others() {
        assert_eq!(SERVICE_TYPE, "_fades-bep._tcp.local.");
        assert_ne!(SERVICE_TYPE, "_fades-sync._tcp.local.");
        assert_ne!(SERVICE_TYPE, "_fades-share._tcp.local.");
        assert!(device_of(Some("garbage")).is_none());
        assert!(device_of(None).is_none());
    }
}
