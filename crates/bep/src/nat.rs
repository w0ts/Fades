//! NAT traversal: ask the router to forward the listen port, so peers on the
//! internet can dial this device directly (PCP, NAT-PMP and `UPnP` IGD, tried
//! in that order). The network sits behind [`Gateway`]; tests use an
//! in-process gateway. The mapping is renewed at half its lease and removed
//! when the node stops.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use crate::{Error, Result};

/// What a router agreed to forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    pub internal_port: u16,
    pub external_port: u16,
    /// The router's public address, when it told us.
    pub external_ip: Option<IpAddr>,
    /// How long the router will keep the mapping without renewal.
    pub lease: Duration,
    /// Which protocol made it ("PCP", "NAT-PMP", "`UPnP`").
    pub protocol: &'static str,
}

impl Mapping {
    /// The address to announce, when the public IP is known.
    pub fn announced(&self) -> Option<SocketAddr> {
        self.external_ip
            .map(|ip| SocketAddr::new(ip, self.external_port))
    }
}

/// One way of talking to the router.
pub trait Gateway: Send + Sync + fmt::Debug {
    fn name(&self) -> &'static str;
    /// Forwards TCP `internal_port` for about `lease`. May also be used to
    /// renew (the same call again).
    fn map(&self, internal_port: u16, lease: Duration) -> Result<Mapping>;
    fn unmap(&self, mapping: &Mapping) -> Result<()>;
}

/// Finds the gateways worth trying, best first.
pub trait GatewayFinder: Send + Sync + fmt::Debug {
    fn find(&self) -> Vec<Arc<dyn Gateway>>;
}

/// Opt-in switch for port mapping.
#[derive(Debug, Clone)]
pub struct NatConfig {
    /// Lease asked for; renewed at half of it.
    pub lease: Duration,
    /// How long to wait for a router to answer.
    pub timeout: Duration,
    /// Replaces the system search (tests, or a user-typed router address).
    pub finder: Option<Arc<dyn GatewayFinder>>,
}

impl Default for NatConfig {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(3600),
            timeout: Duration::from_secs(3),
            finder: None,
        }
    }
}

impl NatConfig {
    pub(crate) fn finder(&self) -> Arc<dyn GatewayFinder> {
        self.finder
            .clone()
            .unwrap_or_else(|| Arc::new(SystemFinder::new(self.timeout)))
    }
}

/// The real search: the default gateway for PCP and NAT-PMP, SSDP for `UPnP`.
#[derive(Debug, Clone)]
pub struct SystemFinder {
    timeout: Duration,
}

impl SystemFinder {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl GatewayFinder for SystemFinder {
    fn find(&self) -> Vec<Arc<dyn Gateway>> {
        let mut found: Vec<Arc<dyn Gateway>> = Vec::new();
        let default = default_gateway();
        if let Some(ip) = default {
            let addr = SocketAddr::new(ip, crate::nat_pmp::PORT);
            found.push(Arc::new(crate::nat_pmp::Pcp::new(addr, self.timeout)));
            found.push(Arc::new(crate::nat_pmp::NatPmp::new(addr, self.timeout)));
        }
        if let Ok(locations) = crate::nat_upnp::search(self.timeout) {
            for location in locations {
                found.push(Arc::new(crate::nat_upnp::Upnp::new(location, self.timeout)));
            }
        }
        found
    }
}

/// The default gateway address, where the system tells it without a
/// privileged call: `/proc/net/route` on Linux, `route -n get default` on the
/// BSDs and macOS. `None` elsewhere (`UPnP` search still works).
pub fn default_gateway() -> Option<IpAddr> {
    if let Ok(table) = std::fs::read_to_string("/proc/net/route") {
        return parse_proc_route(&table);
    }
    let out = std::process::Command::new("route")
        .args(["-n", "get", "default"])
        .output()
        .ok()?;
    parse_route_get(&String::from_utf8_lossy(&out.stdout))
}

pub(crate) fn parse_proc_route(table: &str) -> Option<IpAddr> {
    for line in table.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() > 2 && cols[1] == "00000000" {
            let raw = u32::from_str_radix(cols[2], 16).ok()?;
            // The kernel prints the address in host order of a little-endian dump.
            return Some(IpAddr::from(raw.to_le_bytes()));
        }
    }
    None
}

pub(crate) fn parse_route_get(text: &str) -> Option<IpAddr> {
    text.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("gateway:")?;
        rest.trim().parse().ok()
    })
}

/// Asks the gateways in order until one maps the port.
pub fn map_first(
    gateways: &[Arc<dyn Gateway>],
    port: u16,
    lease: Duration,
) -> Result<(Arc<dyn Gateway>, Mapping)> {
    let mut last = Error::Config("no router answered a port mapping request".into());
    for gateway in gateways {
        match gateway.map(port, lease) {
            Ok(mapping) => return Ok((Arc::clone(gateway), mapping)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_route_table_gives_the_gateway() {
        let table = "Iface\tDestination\tGateway\tFlags\neth0\t00000000\t0101A8C0\t0003\neth0\t0001A8C0\t00000000\t0001\n";
        assert_eq!(
            parse_proc_route(table),
            Some("192.168.1.1".parse::<IpAddr>().unwrap())
        );
        assert_eq!(parse_proc_route("Iface\n"), None);
    }

    #[test]
    fn route_get_output_gives_the_gateway() {
        let text =
            "   route to: default\ndestination: default\n    gateway: 10.0.0.1\n  interface: en0\n";
        assert_eq!(
            parse_route_get(text),
            Some("10.0.0.1".parse::<IpAddr>().unwrap())
        );
        assert_eq!(parse_route_get("nothing"), None);
    }
}
