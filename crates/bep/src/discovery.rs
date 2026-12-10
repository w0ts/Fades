//! Global discovery, protocol v3 (HTTPS, JSON): announce our addresses, look
//! a device up by its ID. The network part is behind [`DiscoveryTransport`]
//! so tests use an in-process server and nothing here contacts anything
//! unless the caller turns discovery on.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::device_id::DeviceId;
use crate::identity::Identity;
use crate::{Error, Result};

/// The public servers, as the official program lists them by default
/// (`DefaultDiscoveryServersV4` and `V6` in its `lib/config/config.go`,
/// main branch, read 2026-12-08): one lookup server for both families and
/// one announce server per family, none pinned (the usual public roots
/// check their certificates). Nothing contacts them unless discovery is
/// switched on.
pub const DEFAULT_DISCOVERY_SERVERS: &[&str] = &[
    "https://discovery-lookup.syncthing.net/v2/?noannounce",
    "https://discovery-announce-v4.syncthing.net/v2/?nolookup",
    "https://discovery-announce-v6.syncthing.net/v2/?nolookup",
];

/// Used when a server sends no `Reannounce-After`.
pub const DEFAULT_REANNOUNCE: Duration = Duration::from_mins(30);
/// Used after a failure that gave no `Retry-After`.
pub const DEFAULT_RETRY: Duration = Duration::from_secs(60);
/// A server may not make us announce more often than this.
const MIN_REANNOUNCE: Duration = Duration::from_secs(5);
const MAX_REANNOUNCE: Duration = Duration::from_hours(24);

/// One discovery server: `https://host[:port]/path/?id=<server device ID>`.
/// With `id` the server's certificate must hash to that ID; without it the
/// usual public roots decide. `noannounce` and `nolookup` (flags, as the
/// official program writes them) keep a server to one of the two uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryServer {
    pub host: String,
    pub port: u16,
    /// Always starts with `/`.
    pub path: String,
    pub pin: Option<DeviceId>,
    /// This server takes announcements (no `noannounce`).
    pub announce: bool,
    /// This server answers lookups (no `nolookup`).
    pub lookup: bool,
}

/// A query flag is set when present bare or with a true value.
fn flag_on(value: &str) -> bool {
    matches!(value, "" | "1" | "true" | "yes")
}

impl DiscoveryServer {
    pub fn parse(text: &str) -> Result<Self> {
        let bad = |why: &str| Error::Config(format!("discovery server \"{text}\": {why}"));
        let rest = text
            .trim()
            .strip_prefix("https://")
            .ok_or_else(|| bad("it must start with https://"))?;
        let (location, query) = rest.split_once('?').map_or((rest, ""), |(l, q)| (l, q));
        let (authority, path) = location
            .find('/')
            .map_or((location, "/"), |i| (&location[..i], &location[i..]));
        let (host, port) =
            split_host_port(authority, 443).ok_or_else(|| bad("bad host or port"))?;
        let mut pin = None;
        let (mut announce, mut lookup) = (true, true);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            match key {
                "id" => {
                    pin = Some(
                        value
                            .parse::<DeviceId>()
                            .map_err(|e| bad(&format!("the id: {e}")))?,
                    );
                }
                "noannounce" => announce = !flag_on(value),
                "nolookup" => lookup = !flag_on(value),
                _ => {}
            }
        }
        Ok(Self {
            host,
            port,
            path: path.to_string(),
            pin,
            announce,
            lookup,
        })
    }
}

impl fmt::Display for DiscoveryServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "https://{}:{}{}", self.host, self.port, self.path)
    }
}

/// `host:port`, `[v6]:port` or a bare host; the port defaults to `default`.
pub(crate) fn split_host_port(text: &str, default: u16) -> Option<(String, u16)> {
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if tail.is_empty() => default,
            None => return None,
        };
        return Some((host.to_string(), port));
    }
    match text.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && !host.is_empty() => {
            Some((host.to_string(), port.parse().ok()?))
        }
        Some(_) => None,
        None => Some((text.to_string(), default)),
    }
}

/// What a server answered, reduced to what the protocol uses.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpReply {
    pub status: u16,
    /// `Reannounce-After` (seconds), on success.
    pub reannounce_after: Option<u64>,
    /// `Retry-After` (seconds), on errors.
    pub retry_after: Option<u64>,
    pub body: Vec<u8>,
}

/// The network side of discovery. The real one is [`crate::HttpsTransport`];
/// tests bring a fake that never touches a socket.
pub trait DiscoveryTransport: Send + Sync + fmt::Debug {
    /// POST the announcement. The device ID travels as the client
    /// certificate of the connection, so a real transport needs `identity`.
    fn announce(
        &self,
        server: &DiscoveryServer,
        identity: &Identity,
        body: &str,
    ) -> Result<HttpReply>;
    /// GET the addresses of `device`. Our certificate is offered here too.
    fn lookup(
        &self,
        server: &DiscoveryServer,
        identity: &Identity,
        device: DeviceId,
    ) -> Result<HttpReply>;
}

/// The switch for global discovery. `NodeConfig::new` turns it on (it only
/// acts when the node has peers); set `NodeConfig::discovery` to `None` to
/// switch it off.
#[derive(Clone)]
pub struct DiscoveryConfig {
    pub servers: Vec<DiscoveryServer>,
    /// Tell the servers where this device can be reached.
    pub announce: bool,
    /// Ask the servers where peers without a typed address are.
    pub lookup: bool,
    /// `None` means the real HTTPS transport.
    pub transport: Option<Arc<dyn DiscoveryTransport>>,
}

impl fmt::Debug for DiscoveryConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveryConfig")
            .field("servers", &self.servers)
            .field("announce", &self.announce)
            .field("lookup", &self.lookup)
            .field("custom_transport", &self.transport.is_some())
            .finish()
    }
}

impl DiscoveryConfig {
    /// The public servers of [`DEFAULT_DISCOVERY_SERVERS`], announce and lookup on.
    pub fn public() -> Self {
        Self::with_servers(
            DEFAULT_DISCOVERY_SERVERS
                .iter()
                .filter_map(|s| DiscoveryServer::parse(s).ok())
                .collect(),
        )
    }

    pub fn with_servers(servers: Vec<DiscoveryServer>) -> Self {
        Self {
            servers,
            announce: true,
            lookup: true,
            transport: None,
        }
    }
}

/// `{"addresses":[...]}`.
pub fn announce_body(addresses: &[String]) -> String {
    serde_json::json!({ "addresses": addresses }).to_string()
}

/// The addresses of an announcement or a lookup answer; a missing, `null` or
/// empty list is an empty result. Entries that are not text are an error.
pub fn parse_addresses(body: &[u8]) -> Result<Vec<String>> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| Error::Protocol(format!("discovery answer is not JSON: {e}")))?;
    match value.get("addresses") {
        None | Some(serde_json::Value::Null) => Ok(Vec::new()),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str().map(str::to_string).ok_or_else(|| {
                    Error::Protocol("discovery address list holds a non-text entry".into())
                })
            })
            .collect::<Result<Vec<_>>>()
            .map(|mut list| {
                list.truncate(64);
                list
            }),
        Some(_) => Err(Error::Protocol(
            "discovery \"addresses\" is not a list".into(),
        )),
    }
}

fn clamp(seconds: u64) -> Duration {
    Duration::from_secs(seconds).clamp(MIN_REANNOUNCE, MAX_REANNOUNCE)
}

/// Announces once. Returns when to announce again.
pub fn announce_once(
    transport: &dyn DiscoveryTransport,
    server: &DiscoveryServer,
    identity: &Identity,
    addresses: &[String],
) -> Result<Duration> {
    let reply = transport.announce(server, identity, &announce_body(addresses))?;
    match reply.status {
        200..=299 => Ok(reply.reannounce_after.map_or(DEFAULT_REANNOUNCE, clamp)),
        429 => Err(Error::Timeout(format!(
            "{server} says we announce too often; retry in {} s",
            reply.retry_after.map_or(DEFAULT_RETRY, clamp).as_secs()
        ))),
        403 => Err(Error::Protocol(format!(
            "{server} did not see our certificate (403)"
        ))),
        other => Err(Error::Protocol(format!(
            "{server} refused the announcement (status {other})"
        ))),
    }
}

/// Looks a device up on one server. An unknown device is an empty list.
pub fn lookup(
    transport: &dyn DiscoveryTransport,
    server: &DiscoveryServer,
    identity: &Identity,
    device: DeviceId,
) -> Result<Vec<String>> {
    let reply = transport.lookup(server, identity, device)?;
    match reply.status {
        200 => parse_addresses(&reply.body),
        404 => Ok(Vec::new()),
        429 => Err(Error::Timeout(format!("{server} is rate limiting us"))),
        other => Err(Error::Protocol(format!(
            "{server} answered the lookup with status {other}"
        ))),
    }
}
