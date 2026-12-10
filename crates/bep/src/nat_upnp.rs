//! `UPnP` Internet Gateway Device: a small SSDP search and a small SOAP
//! client over plain HTTP, only to a router on the local network. The
//! description URL must name a private or loopback IP address (a router that
//! points elsewhere is ignored), and replies are size-capped.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use crate::nat::{Gateway, Mapping};
use crate::{Error, Result};

const MAX_REPLY: u64 = 256 * 1024;
const SERVICES: [&str; 3] = [
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

/// Sends the SSDP search and returns the description URLs that answered,
/// without duplicates. Real multicast: tests never call this.
pub fn search(timeout: Duration) -> Result<Vec<String>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let request = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\n\r\n";
    socket.send_to(
        request.as_bytes(),
        (Ipv4Addr::new(239, 255, 255, 250), 1900),
    )?;
    let end = Instant::now() + timeout;
    let mut found: Vec<String> = Vec::new();
    let mut buf = [0u8; 2048];
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        socket.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        let Ok(n) = socket.recv(&mut buf) else { break };
        if let Some(location) = ssdp_location(&String::from_utf8_lossy(&buf[..n]))
            && !found.contains(&location)
        {
            found.push(location);
        }
    }
    Ok(found)
}

pub(crate) fn ssdp_location(reply: &str) -> Option<String> {
    reply.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("location")
            .then(|| v.trim().to_string())
    })
}

/// `http://ip:port/path` split into its address and path; only literal
/// private or loopback addresses pass.
pub(crate) fn split_url(url: &str) -> Result<(SocketAddr, String)> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| Error::Protocol("a router address that is not plain http".into()))?;
    let (host, path) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
    let addr: SocketAddr = if let Ok(a) = host.parse() {
        a
    } else {
        SocketAddr::new(host.parse::<IpAddr>().map_err(|_| bad_router())?, 80)
    };
    let local = match addr.ip() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xffc0) == 0xfe80,
    };
    if !local {
        return Err(bad_router());
    }
    Ok((addr, format!("/{path}")))
}

fn bad_router() -> Error {
    Error::Protocol("a router address that is not on the local network".into())
}

fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra: &[(&str, String)],
    body: &str,
    timeout: Duration,
) -> Result<(u16, String)> {
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in extra {
        let _ = write!(request, "{k}: {v}\r\n");
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes())?;
    let mut raw = Vec::new();
    stream.take(MAX_REPLY).read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .strip_prefix("HTTP/1.")
        .and_then(|t| t.get(2..5))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::Protocol("an unreadable reply from the router".into()))?;
    let body = text
        .split_once("\r\n\r\n")
        .map_or("", |(_, b)| b)
        .to_string();
    Ok((status, body))
}

/// Text between `<tag>` and `</tag>`, the first after `from`.
pub(crate) fn tag(text: &str, name: &str, from: usize) -> Option<(String, usize)> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = text.get(from..)?.find(&open)? + from + open.len();
    let end = text.get(start..)?.find(&close)? + start;
    Some((text[start..end].trim().to_string(), end))
}

/// The control URL and service type of the connection service in a
/// description document.
pub(crate) fn find_control(description: &str) -> Option<(String, &'static str)> {
    for service in SERVICES {
        if let Some(at) = description.find(service) {
            let (control, _) = tag(description, "controlURL", at)?;
            return Some((control, service));
        }
    }
    None
}

fn soap_envelope(service: &str, action: &str, args: &[(&str, String)]) -> String {
    let mut inner = String::new();
    for (k, v) in args {
        let _ = write!(inner, "<{k}>{v}</{k}>");
    }
    format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{inner}</u:{action}></s:Body></s:Envelope>"
    )
}

#[derive(Debug, Clone)]
pub struct Upnp {
    location: String,
    timeout: Duration,
}

impl Upnp {
    pub fn new(location: impl Into<String>, timeout: Duration) -> Self {
        Self {
            location: location.into(),
            timeout,
        }
    }

    fn control(&self) -> Result<(SocketAddr, String, &'static str)> {
        let (addr, path) = split_url(&self.location)?;
        let (status, body) = http(addr, "GET", &path, &[], "", self.timeout)?;
        if status != 200 {
            return Err(Error::Protocol(format!("the router answered {status}")));
        }
        let (control, service) = find_control(&body)
            .ok_or_else(|| Error::Protocol("the router offers no port mapping service".into()))?;
        let control = if control.starts_with('/') {
            control
        } else {
            // An absolute URL must still point at the same router.
            let (a, p) = split_url(&control)?;
            if a != addr {
                return Err(bad_router());
            }
            p
        };
        Ok((addr, control, service))
    }

    fn soap(
        &self,
        addr: SocketAddr,
        control: &str,
        service: &str,
        action: &str,
        args: &[(&str, String)],
    ) -> Result<String> {
        let (status, body) = http(
            addr,
            "POST",
            control,
            &[
                ("Content-Type", "text/xml; charset=\"utf-8\"".into()),
                ("SOAPAction", format!("\"{service}#{action}\"")),
            ],
            &soap_envelope(service, action, args),
            self.timeout,
        )?;
        if status == 200 {
            Ok(body)
        } else {
            let code = tag(&body, "errorCode", 0).map_or_else(String::new, |t| t.0);
            Err(Error::Protocol(format!(
                "the router refused {action} (HTTP {status}{}{code})",
                if code.is_empty() { "" } else { ", UPnP error " }
            )))
        }
    }
}

impl Gateway for Upnp {
    fn name(&self) -> &'static str {
        "UPnP"
    }

    fn map(&self, internal_port: u16, lease: Duration) -> Result<Mapping> {
        let (addr, control, service) = self.control()?;
        let local = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .and_then(|s| s.connect(addr).and_then(|()| s.local_addr()))?
            .ip();
        let ip = self
            .soap(addr, &control, service, "GetExternalIPAddress", &[])
            .ok()
            .and_then(|b| tag(&b, "NewExternalIPAddress", 0))
            .and_then(|(t, _)| t.parse::<IpAddr>().ok())
            .filter(|ip| !ip.is_unspecified());
        let secs = lease.as_secs();
        self.soap(
            addr,
            &control,
            service,
            "AddPortMapping",
            &[
                ("NewRemoteHost", String::new()),
                ("NewExternalPort", internal_port.to_string()),
                ("NewProtocol", "TCP".into()),
                ("NewInternalPort", internal_port.to_string()),
                ("NewInternalClient", local.to_string()),
                ("NewEnabled", "1".into()),
                ("NewPortMappingDescription", "Fades".into()),
                ("NewLeaseDuration", secs.to_string()),
            ],
        )?;
        Ok(Mapping {
            internal_port,
            external_port: internal_port,
            external_ip: ip,
            lease,
            protocol: "UPnP",
        })
    }

    fn unmap(&self, mapping: &Mapping) -> Result<()> {
        let (addr, control, service) = self.control()?;
        self.soap(
            addr,
            &control,
            service,
            "DeletePortMapping",
            &[
                ("NewRemoteHost", String::new()),
                ("NewExternalPort", mapping.external_port.to_string()),
                ("NewProtocol", "TCP".into()),
            ],
        )
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_and_urls_are_checked() {
        let reply = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=100\r\nLocation: http://192.168.1.1:5000/rootDesc.xml\r\n\r\n";
        assert_eq!(
            ssdp_location(reply).as_deref(),
            Some("http://192.168.1.1:5000/rootDesc.xml")
        );
        let (addr, path) = split_url("http://192.168.1.1:5000/rootDesc.xml").unwrap();
        assert_eq!(addr.port(), 5000);
        assert_eq!(path, "/rootDesc.xml");
        assert!(split_url("http://8.8.8.8/x").is_err(), "public address");
        assert!(split_url("https://192.168.1.1/x").is_err(), "not http");
        assert!(split_url("http://example.com/x").is_err(), "a name");
    }

    #[test]
    fn the_control_url_is_found() {
        let xml = "<root><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ctl/IPConn</controlURL></service></root>";
        let (c, s) = find_control(xml).unwrap();
        assert_eq!(c, "/ctl/IPConn");
        assert!(s.contains("WANIPConnection"));
        assert!(find_control("<root/>").is_none());
    }
}
