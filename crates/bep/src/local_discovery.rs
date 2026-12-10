//! Local discovery on the LAN, the way the other program does it: UDP port
//! 21027, an IPv4 broadcast and an IPv6 multicast to `ff12::8384`, packets of
//! the magic `0x2EA7D90B` followed by a protobuf `Announce`. Desktop only:
//! on iOS the broadcast needs an entitlement, so it is neither offered nor
//! started there (use [`crate::mdns`] instead). Sockets set `SO_REUSEADDR`
//! (and `SO_REUSEPORT` where it exists) so a program that already listens on
//! the port does not clash with us.
//!
//! UNVERIFIED against the specification page: the field numbers of
//! `Announce` (`id` 1, `addresses` 2, `instance_id` 3) and the 30 s interval
//! are from memory of the local discovery v4 page.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use prost::Message as _;
use socket2::{Domain, Protocol, Socket, Type};

use crate::device_id::DeviceId;
use crate::{Error, Result};

pub const PORT: u16 = 21027;
pub const MAGIC: u32 = 0x2EA7_D90B;
pub const MULTICAST_V6: Ipv6Addr = Ipv6Addr::new(0xff12, 0, 0, 0, 0, 0, 0, 0x8384);
/// How often we announce.
pub const INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, prost::Message)]
pub struct Announce {
    #[prost(bytes = "vec", tag = "1")]
    pub id: Vec<u8>,
    #[prost(string, repeated, tag = "2")]
    pub addresses: Vec<String>,
    #[prost(int64, tag = "3")]
    pub instance_id: i64,
}

pub fn encode(announce: &Announce) -> Vec<u8> {
    let mut out = MAGIC.to_be_bytes().to_vec();
    out.extend(announce.encode_to_vec());
    out
}

pub fn decode(packet: &[u8]) -> Result<Announce> {
    let (magic, body) = packet
        .split_first_chunk::<4>()
        .ok_or_else(|| Error::Protocol("a local discovery packet that is too short".into()))?;
    if u32::from_be_bytes(*magic) != MAGIC {
        return Err(Error::Protocol(
            "a local discovery packet with the wrong magic".into(),
        ));
    }
    Ok(Announce::decode(body)?)
}

/// What an announcement tells about one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub device: DeviceId,
    pub instance_id: i64,
    /// `tcp://host:port` forms, an empty host replaced by the packet's source.
    pub addresses: Vec<String>,
}

/// Reads a packet that arrived from `source`.
pub fn hear(packet: &[u8], source: IpAddr) -> Result<Heard> {
    let a = decode(packet)?;
    let id: [u8; 32] =
        a.id.as_slice()
            .try_into()
            .map_err(|_| Error::Protocol("a local discovery packet with a bad device ID".into()))?;
    let host = match source {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    let addresses = a
        .addresses
        .iter()
        .take(16)
        .filter_map(|raw| {
            let rest = raw.strip_prefix("tcp://")?;
            let (h, port) = rest.rsplit_once(':')?;
            port.parse::<u16>().ok()?;
            Some(
                if h.is_empty() || h == "::" || h == "0.0.0.0" || h == "[::]" {
                    format!("tcp://{host}:{port}")
                } else {
                    raw.clone()
                },
            )
        })
        .collect();
    Ok(Heard {
        device: DeviceId::from_bytes(id),
        instance_id: a.instance_id,
        addresses,
    })
}

/// The network side. Tests bring a fake; the real one is [`UdpLocal`].
pub trait LocalTransport: Send + Sync + fmt::Debug {
    fn send(&self, packet: &[u8]) -> Result<()>;
    /// A packet and its source, or `None` after `wait`.
    fn recv(&self, wait: Duration) -> Result<Option<(Vec<u8>, IpAddr)>>;
}

/// Opt-in switch; `None` in `NodeConfig` is off. Always off on iOS.
#[derive(Debug, Clone)]
pub struct LocalDiscoveryConfig {
    pub interval: Duration,
    pub transport: Option<std::sync::Arc<dyn LocalTransport>>,
}

impl Default for LocalDiscoveryConfig {
    fn default() -> Self {
        Self {
            interval: INTERVAL,
            transport: None,
        }
    }
}

/// Whether this platform may use the UDP broadcast at all.
pub const fn available() -> bool {
    !cfg!(target_os = "ios")
}

fn reusable(domain: Domain) -> Result<Socket> {
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
    socket.set_reuse_port(true)?;
    Ok(socket)
}

/// The real sockets: one IPv4 (broadcast) and, when the system has it, one
/// IPv6 (multicast).
#[derive(Debug)]
pub struct UdpLocal {
    v4: Option<UdpSocket>,
    v6: Option<UdpSocket>,
}

impl UdpLocal {
    pub fn open() -> Result<Self> {
        if !available() {
            return Err(Error::Config(
                "local discovery by broadcast is not available on this platform".into(),
            ));
        }
        let v4 = reusable(Domain::IPV4).and_then(|s| {
            s.set_broadcast(true)?;
            s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)).into())?;
            Ok(UdpSocket::from(s))
        });
        let v6 = reusable(Domain::IPV6).and_then(|s| {
            s.set_only_v6(true)?;
            s.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, PORT)).into())?;
            s.join_multicast_v6(&MULTICAST_V6, 0)?;
            Ok(UdpSocket::from(s))
        });
        if v4.is_err() && v6.is_err() {
            return Err(Error::Config(
                "cannot open the local discovery port (21027)".into(),
            ));
        }
        Ok(Self {
            v4: v4.ok(),
            v6: v6.ok(),
        })
    }
}

impl LocalTransport for UdpLocal {
    fn send(&self, packet: &[u8]) -> Result<()> {
        let mut sent = false;
        if let Some(s) = &self.v4
            && s.send_to(packet, (Ipv4Addr::BROADCAST, PORT)).is_ok()
        {
            sent = true;
        }
        if let Some(s) = &self.v6
            && s.send_to(packet, (MULTICAST_V6, PORT)).is_ok()
        {
            sent = true;
        }
        if sent {
            Ok(())
        } else {
            Err(Error::Io(std::io::Error::other(
                "no local discovery packet could be sent",
            )))
        }
    }

    fn recv(&self, wait: Duration) -> Result<Option<(Vec<u8>, IpAddr)>> {
        let sockets: Vec<&UdpSocket> = self.v4.iter().chain(self.v6.iter()).collect();
        let slice = (wait / sockets.len().max(1) as u32).max(Duration::from_millis(1));
        let mut buf = [0u8; 2048];
        for s in sockets {
            s.set_read_timeout(Some(slice))?;
            if let Ok((n, from)) = s.recv_from(&mut buf) {
                return Ok(Some((buf[..n].to_vec(), from.ip())));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_round_trip_and_fill_in_the_source() {
        let id = DeviceId::from_bytes([9u8; 32]);
        let packet = encode(&Announce {
            id: id.as_bytes().to_vec(),
            addresses: vec![
                "tcp://:22000".into(),
                "tcp://10.1.2.3:22001".into(),
                "relay://x:1/".into(),
                "tcp://bad".into(),
            ],
            instance_id: 5,
        });
        assert_eq!(packet[..4], [0x2E, 0xA7, 0xD9, 0x0B]);
        let heard = hear(&packet, "192.168.0.7".parse().unwrap()).unwrap();
        assert_eq!(heard.device, id);
        assert_eq!(
            heard.addresses,
            ["tcp://192.168.0.7:22000", "tcp://10.1.2.3:22001"]
        );
        let v6 = hear(&packet, "fe80::1".parse().unwrap()).unwrap();
        assert_eq!(v6.addresses[0], "tcp://[fe80::1]:22000");
    }

    #[test]
    fn hostile_packets_are_errors() {
        assert!(decode(&[]).is_err());
        assert!(decode(&[0, 0, 0, 0, 1]).is_err());
        let mut p = MAGIC.to_be_bytes().to_vec();
        p.extend([0xff; 9]);
        assert!(decode(&p).is_err());
        let short = encode(&Announce {
            id: vec![1, 2, 3],
            ..Announce::default()
        });
        assert!(hear(&short, "10.0.0.1".parse().unwrap()).is_err());
    }
}
