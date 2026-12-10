//! NAT-PMP (RFC 6886) and PCP (RFC 6887), the two UDP port-mapping
//! protocols, written by hand: a request is a few bytes and the router
//! answers on port 5351. Both take the router's `SocketAddr`, so tests point
//! them at a fake router on loopback.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use rand::RngCore as _;

use crate::nat::{Gateway, Mapping};
use crate::{Error, Result};

/// The port routers listen on for both protocols.
pub const PORT: u16 = 5351;

fn exchange(router: SocketAddr, request: &[u8], timeout: Duration) -> Result<Vec<u8>> {
    let bind: SocketAddr = if router.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let socket = UdpSocket::bind(bind)?;
    socket.connect(router)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.send(request)?;
    let mut buf = [0u8; 1100];
    // Routers answer within a few hundred ms; one resend covers a lost packet.
    let first = Duration::from_millis(250).min(timeout);
    socket.set_read_timeout(Some(first))?;
    let n = if let Ok(n) = socket.recv(&mut buf) {
        n
    } else {
        socket.send(request)?;
        socket.set_read_timeout(Some(timeout))?;
        socket.recv(&mut buf).map_err(|_| {
            Error::Timeout("the router did not answer a port mapping request".into())
        })?
    };
    Ok(buf[..n].to_vec())
}

fn local_ip_towards(router: SocketAddr) -> Result<IpAddr> {
    let bind: SocketAddr = if router.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let socket = UdpSocket::bind(bind)?;
    socket.connect(router)?;
    Ok(socket.local_addr()?.ip())
}

// ---- NAT-PMP ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct NatPmp {
    router: SocketAddr,
    timeout: Duration,
}

impl NatPmp {
    pub fn new(router: SocketAddr, timeout: Duration) -> Self {
        Self { router, timeout }
    }
}

pub(crate) fn pmp_map_request(internal: u16, external: u16, lease_secs: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[1] = 2; // map TCP
    out[4..6].copy_from_slice(&internal.to_be_bytes());
    out[6..8].copy_from_slice(&external.to_be_bytes());
    out[8..12].copy_from_slice(&lease_secs.to_be_bytes());
    out
}

/// (internal port, mapped external port, lifetime seconds)
pub(crate) fn pmp_parse_map(reply: &[u8]) -> Result<(u16, u16, u32)> {
    if reply.len() < 16 || reply[0] != 0 || reply[1] != 130 {
        return Err(Error::Protocol("an unreadable NAT-PMP reply".into()));
    }
    let code = u16::from_be_bytes([reply[2], reply[3]]);
    if code != 0 {
        return Err(Error::Protocol(format!(
            "the router refused (NAT-PMP code {code})"
        )));
    }
    Ok((
        u16::from_be_bytes([reply[8], reply[9]]),
        u16::from_be_bytes([reply[10], reply[11]]),
        u32::from_be_bytes([reply[12], reply[13], reply[14], reply[15]]),
    ))
}

pub(crate) fn pmp_parse_address(reply: &[u8]) -> Result<Ipv4Addr> {
    if reply.len() < 12 || reply[0] != 0 || reply[1] != 128 {
        return Err(Error::Protocol("an unreadable NAT-PMP reply".into()));
    }
    let code = u16::from_be_bytes([reply[2], reply[3]]);
    if code != 0 {
        return Err(Error::Protocol(format!(
            "the router refused (NAT-PMP code {code})"
        )));
    }
    Ok(Ipv4Addr::new(reply[8], reply[9], reply[10], reply[11]))
}

impl Gateway for NatPmp {
    fn name(&self) -> &'static str {
        "NAT-PMP"
    }

    fn map(&self, internal_port: u16, lease: Duration) -> Result<Mapping> {
        let ip = pmp_parse_address(&exchange(self.router, &[0, 0], self.timeout)?)?;
        let secs = u32::try_from(lease.as_secs()).unwrap_or(u32::MAX);
        let reply = exchange(
            self.router,
            &pmp_map_request(internal_port, internal_port, secs),
            self.timeout,
        )?;
        let (_, external_port, granted) = pmp_parse_map(&reply)?;
        Ok(Mapping {
            internal_port,
            external_port,
            external_ip: Some(IpAddr::V4(ip)),
            lease: Duration::from_secs(u64::from(granted)),
            protocol: "NAT-PMP",
        })
    }

    fn unmap(&self, mapping: &Mapping) -> Result<()> {
        // A lifetime and external port of 0 delete the mapping.
        pmp_parse_map(&exchange(
            self.router,
            &pmp_map_request(mapping.internal_port, 0, 0),
            self.timeout,
        )?)
        .map(|_| ())
    }
}

// ---- PCP -------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Pcp {
    router: SocketAddr,
    timeout: Duration,
}

impl Pcp {
    pub fn new(router: SocketAddr, timeout: Duration) -> Self {
        Self { router, timeout }
    }
}

fn mapped_v6(ip: IpAddr) -> [u8; 16] {
    match ip {
        IpAddr::V4(v4) => v4.to_ipv6_mapped().octets(),
        IpAddr::V6(v6) => v6.octets(),
    }
}

pub(crate) fn pcp_map_request(
    client: IpAddr,
    nonce: [u8; 12],
    internal: u16,
    external: u16,
    lease_secs: u32,
) -> [u8; 60] {
    let mut out = [0u8; 60];
    out[0] = 2; // version
    out[1] = 1; // MAP request
    out[4..8].copy_from_slice(&lease_secs.to_be_bytes());
    out[8..24].copy_from_slice(&mapped_v6(client));
    out[24..36].copy_from_slice(&nonce);
    out[36] = 6; // TCP
    out[40..42].copy_from_slice(&internal.to_be_bytes());
    out[42..44].copy_from_slice(&external.to_be_bytes());
    // suggested external address: all zeros = any
    out
}

/// (assigned external port, external address, lifetime seconds)
pub(crate) fn pcp_parse_map(reply: &[u8], nonce: [u8; 12]) -> Result<(u16, IpAddr, u32)> {
    if reply.len() < 60 || reply[0] != 2 || reply[1] != 0x81 {
        return Err(Error::Protocol("an unreadable PCP reply".into()));
    }
    if reply[3] != 0 {
        return Err(Error::Protocol(format!(
            "the router refused (PCP result {})",
            reply[3]
        )));
    }
    if reply[24..36] != nonce {
        return Err(Error::Protocol("a PCP reply for another request".into()));
    }
    let lifetime = u32::from_be_bytes([reply[4], reply[5], reply[6], reply[7]]);
    let port = u16::from_be_bytes([reply[42], reply[43]]);
    let mut octets = [0u8; 16];
    octets.copy_from_slice(&reply[44..60]);
    let v6 = Ipv6Addr::from(octets);
    let ip = v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4);
    Ok((port, ip, lifetime))
}

impl Pcp {
    fn request(&self, internal: u16, external: u16, lease_secs: u32) -> Result<(u16, IpAddr, u32)> {
        let client = local_ip_towards(self.router)?;
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let reply = exchange(
            self.router,
            &pcp_map_request(client, nonce, internal, external, lease_secs),
            self.timeout,
        )?;
        pcp_parse_map(&reply, nonce)
    }
}

impl Gateway for Pcp {
    fn name(&self) -> &'static str {
        "PCP"
    }

    fn map(&self, internal_port: u16, lease: Duration) -> Result<Mapping> {
        let secs = u32::try_from(lease.as_secs()).unwrap_or(u32::MAX);
        let (port, ip, granted) = self.request(internal_port, internal_port, secs)?;
        Ok(Mapping {
            internal_port,
            external_port: port,
            external_ip: Some(ip).filter(|ip| !ip.is_unspecified()),
            lease: Duration::from_secs(u64::from(granted)),
            protocol: "PCP",
        })
    }

    fn unmap(&self, mapping: &Mapping) -> Result<()> {
        self.request(mapping.internal_port, mapping.external_port, 0)
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pmp_request_bytes() {
        let r = pmp_map_request(22000, 22000, 3600);
        assert_eq!(r[..4], [0, 2, 0, 0]);
        assert_eq!(u16::from_be_bytes([r[4], r[5]]), 22000);
        assert_eq!(u32::from_be_bytes([r[8], r[9], r[10], r[11]]), 3600);
    }

    #[test]
    fn pmp_refusal_is_an_error() {
        let mut reply = [0u8; 16];
        reply[1] = 130;
        reply[3] = 2;
        assert!(pmp_parse_map(&reply).is_err());
        assert!(pmp_parse_map(&[0, 130]).is_err());
        assert!(pmp_parse_address(&[1, 128, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4]).is_err());
    }

    #[test]
    fn pcp_request_and_reply_round_trip() {
        let nonce = [7u8; 12];
        let client: IpAddr = "192.168.1.20".parse().unwrap();
        let r = pcp_map_request(client, nonce, 22000, 22000, 7200);
        assert_eq!(r[0], 2);
        assert_eq!(r[24..36], nonce);
        let mut reply = [0u8; 60];
        reply[0] = 2;
        reply[1] = 0x81;
        reply[4..8].copy_from_slice(&600u32.to_be_bytes());
        reply[24..36].copy_from_slice(&nonce);
        reply[42..44].copy_from_slice(&40000u16.to_be_bytes());
        reply[44..60].copy_from_slice(&Ipv4Addr::new(203, 0, 113, 9).to_ipv6_mapped().octets());
        let (port, ip, life) = pcp_parse_map(&reply, nonce).unwrap();
        assert_eq!((port, life), (40000, 600));
        assert_eq!(ip, "203.0.113.9".parse::<IpAddr>().unwrap());
        assert!(pcp_parse_map(&reply, [1u8; 12]).is_err(), "wrong nonce");
        reply[3] = 8;
        assert!(pcp_parse_map(&reply, nonce).is_err());
    }
}
