//! Relay protocol v1: a relay forwards the bytes between two devices that
//! cannot reach each other. We talk to the relay to get a session, then run
//! the normal secured BEP handshake over the relayed socket, so the relay
//! sees only ciphertext. The network part is behind [`RelayTransport`].
//!
//! Wire format (from the public specification, with the XDR details marked
//! UNVERIFIED in `docs/fades-bep.md`): every message is a header of three
//! big-endian 32-bit words (magic `0x9E79BC40`, type, body length) and a
//! body; opaque byte strings are a 32-bit length and the bytes padded to a
//! multiple of four.

use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::CancelToken;
use crate::device_id::DeviceId;
use crate::discovery::split_host_port;
use crate::identity::Identity;
use crate::{Error, Result};

pub const MAGIC: u32 = 0x9E79_BC40;
const MAX_BODY: usize = 64 * 1024;
const MAX_OPAQUE: usize = 1024;
/// The relay's default port.
pub const DEFAULT_RELAY_PORT: u16 = 22067;
/// The public relay pool (a JSON list of relay URLs). UNVERIFIED (the
/// configuration page shows it as the default listen address). The crate
/// never fetches it: `RelayConfig::servers` is explicit.
pub const DEFAULT_RELAY_POOL: &str = "https://relays.syncthing.net/endpoint";

/// Response codes.
pub const RESPONSE_OK: i32 = 0;
pub const RESPONSE_NOT_FOUND: i32 = 1;
pub const RESPONSE_ALREADY_CONNECTED: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayMessage {
    Ping,
    Pong,
    JoinRelayRequest,
    JoinSessionRequest {
        key: Vec<u8>,
    },
    Response {
        code: i32,
        message: String,
    },
    ConnectRequest {
        id: Vec<u8>,
    },
    SessionInvitation {
        from: Vec<u8>,
        key: Vec<u8>,
        /// Raw IP bytes: 4, 16, or empty/zeros for "the relay's own address".
        address: Vec<u8>,
        port: u16,
        server_socket: bool,
    },
    RelayFull,
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_opaque(out: &mut Vec<u8>, bytes: &[u8]) {
    put_u32(out, bytes.len() as u32);
    out.extend_from_slice(bytes);
    out.resize(out.len() + (4 - bytes.len() % 4) % 4, 0);
}

impl RelayMessage {
    fn type_code(&self) -> u32 {
        match self {
            Self::Ping => 0,
            Self::Pong => 1,
            Self::JoinRelayRequest => 2,
            Self::JoinSessionRequest { .. } => 3,
            Self::Response { .. } => 4,
            Self::ConnectRequest { .. } => 5,
            Self::SessionInvitation { .. } => 6,
            Self::RelayFull => 7,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut body = Vec::new();
        match self {
            Self::JoinSessionRequest { key } => put_opaque(&mut body, key),
            Self::Response { code, message } => {
                put_u32(&mut body, *code as u32);
                put_opaque(&mut body, message.as_bytes());
            }
            Self::ConnectRequest { id } => put_opaque(&mut body, id),
            Self::SessionInvitation {
                from,
                key,
                address,
                port,
                server_socket,
            } => {
                put_opaque(&mut body, from);
                put_opaque(&mut body, key);
                put_opaque(&mut body, address);
                put_u32(&mut body, u32::from(*port));
                put_u32(&mut body, u32::from(*server_socket));
            }
            Self::Ping | Self::Pong | Self::JoinRelayRequest | Self::RelayFull => {}
        }
        let mut out = Vec::with_capacity(12 + body.len());
        put_u32(&mut out, MAGIC);
        put_u32(&mut out, self.type_code());
        put_u32(&mut out, body.len() as u32);
        out.extend_from_slice(&body);
        out
    }

    /// Decodes a body of the given type, which must be consumed exactly.
    pub fn decode(kind: u32, body: &[u8]) -> Result<Self> {
        let mut cursor = Cursor { data: body, at: 0 };
        let message = match kind {
            0 => Self::Ping,
            1 => Self::Pong,
            2 => Self::JoinRelayRequest,
            3 => Self::JoinSessionRequest {
                key: cursor.opaque()?,
            },
            4 => Self::Response {
                code: cursor.u32()? as i32,
                message: String::from_utf8_lossy(&cursor.opaque()?).into_owned(),
            },
            5 => Self::ConnectRequest {
                id: cursor.opaque()?,
            },
            6 => {
                let from = cursor.opaque()?;
                let key = cursor.opaque()?;
                let address = cursor.opaque()?;
                let port = u16::try_from(cursor.u32()?)
                    .map_err(|_| Error::Protocol("relay port out of range".into()))?;
                let server_socket = cursor.u32()? & 1 == 1;
                Self::SessionInvitation {
                    from,
                    key,
                    address,
                    port,
                    server_socket,
                }
            }
            7 => Self::RelayFull,
            other => {
                return Err(Error::Protocol(format!("unknown relay message {other}")));
            }
        };
        if cursor.at != body.len() {
            return Err(Error::Protocol("relay message has trailing bytes".into()));
        }
        Ok(message)
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(|| Error::Protocol("relay message is cut short".into()))?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn opaque(&mut self) -> Result<Vec<u8>> {
        let len = self.u32()? as usize;
        if len > MAX_OPAQUE {
            return Err(Error::Protocol("relay field is too long".into()));
        }
        let bytes = self.take(len)?.to_vec();
        self.take((4 - len % 4) % 4)?;
        Ok(bytes)
    }
}

/// A byte stream to a relay (plain in tests, TLS in real use).
pub trait RelayStream: Read + Write + Send {}
impl<T: Read + Write + Send> RelayStream for T {}

/// The network side of the relay client.
pub trait RelayTransport: Send + Sync + fmt::Debug {
    /// The relay's protocol-mode connection (TLS with ALPN `bep-relay` in
    /// real use; the relay knows us by the certificate, so `identity` is
    /// needed). Reads must time out in at most a few hundred milliseconds.
    fn protocol_connection(
        &self,
        relay: &RelayServer,
        identity: &Identity,
    ) -> Result<Box<dyn RelayStream>>;
    /// A plain TCP connection for session mode.
    fn session_connection(&self, host: &str, port: u16) -> Result<TcpStream>;
}

/// One relay: `relay://host:port/?id=<relay device ID>&...`; other query
/// parameters (limits, status address) are ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayServer {
    pub host: String,
    pub port: u16,
    pub pin: Option<DeviceId>,
}

impl RelayServer {
    pub fn parse(text: &str) -> Result<Self> {
        let bad = |why: &str| Error::Config(format!("relay \"{text}\": {why}"));
        let rest = text
            .trim()
            .strip_prefix("relay://")
            .ok_or_else(|| bad("it must start with relay://"))?;
        let (location, query) = rest.split_once('?').map_or((rest, ""), |(l, q)| (l, q));
        let authority = location.split('/').next().unwrap_or("");
        let (host, port) = split_host_port(authority, DEFAULT_RELAY_PORT)
            .ok_or_else(|| bad("bad host or port"))?;
        let mut pin = None;
        for pair in query.split('&') {
            if let Some(("id", value)) = pair.split_once('=') {
                pin = Some(
                    value
                        .parse::<DeviceId>()
                        .map_err(|e| bad(&format!("the id: {e}")))?,
                );
            }
        }
        Ok(Self { host, port, pin })
    }

    /// The address we announce for being reachable through this relay.
    pub fn url(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        match self.pin {
            Some(id) => format!("relay://{host}:{}/?id={id}", self.port),
            None => format!("relay://{host}:{}/", self.port),
        }
    }
}

/// The switch for relays. `NodeConfig::new` turns it on with the public pool
/// (it only acts when the node has peers); set `NodeConfig::relay` to `None` to
/// switch it off.
#[derive(Clone)]
pub struct RelayConfig {
    /// Relays we may join (for being reached) and use (for reaching others
    /// whose address is a relay address).
    pub servers: Vec<RelayServer>,
    /// Keep a connection to the first reachable relay so peers can reach us
    /// through it. Off: we only dial through relays others announce.
    pub listen: bool,
    /// Where to find relays when `servers` is empty: fetch the list, probe
    /// for latency, keep the fastest.
    pub pool: Option<crate::relay_pool::RelayPool>,
    /// `None` means the real TLS transport.
    pub transport: Option<Arc<dyn RelayTransport>>,
}

impl fmt::Debug for RelayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelayConfig")
            .field("servers", &self.servers)
            .field("listen", &self.listen)
            .field("pool", &self.pool)
            .field("custom_transport", &self.transport.is_some())
            .finish()
    }
}

impl RelayConfig {
    pub fn new(servers: Vec<RelayServer>) -> Self {
        Self {
            servers,
            listen: true,
            pool: None,
            transport: None,
        }
    }

    /// The public pool: relays are found and picked by latency at run time.
    pub fn public() -> Self {
        Self {
            pool: Some(crate::relay_pool::RelayPool::public()),
            ..Self::new(Vec::new())
        }
    }
}

fn is_timeout(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

/// Reads one relay message, waiting up to `wait`; `None` on timeout with
/// nothing complete. A message that has started is finished (bounded by
/// `wait` again).
pub fn read_message(
    stream: &mut dyn RelayStream,
    wait: Duration,
    cancel: &CancelToken,
) -> Result<Option<RelayMessage>> {
    let deadline = Instant::now() + wait;
    let mut header = [0u8; 12];
    let mut got = 0;
    while got < header.len() {
        match stream.read(&mut header[got..]) {
            Ok(0) => return Err(Error::Closed("the relay closed the connection".into())),
            Ok(n) => got += n,
            Err(e) if is_timeout(e.kind()) => {}
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                return Err(Error::Closed("the relay closed the connection".into()));
            }
            Err(e) => return Err(Error::Io(e)),
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if Instant::now() >= deadline {
            if got == 0 {
                return Ok(None);
            }
            return Err(Error::Timeout(
                "the relay stopped in the middle of a message".into(),
            ));
        }
    }
    let word =
        |i: usize| u32::from_be_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
    if word(0) != MAGIC {
        return Err(Error::Protocol("not a relay message (bad magic)".into()));
    }
    let len = word(8) as usize;
    if len > MAX_BODY {
        return Err(Error::Protocol("relay message too long".into()));
    }
    let mut body = vec![0u8; len];
    let mut filled = 0;
    let body_deadline = Instant::now() + Duration::from_secs(10);
    while filled < len {
        match stream.read(&mut body[filled..]) {
            Ok(0) => return Err(Error::Closed("the relay closed the connection".into())),
            Ok(n) => filled += n,
            Err(e) if is_timeout(e.kind()) => {}
            Err(e) => return Err(Error::Io(e)),
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if Instant::now() >= body_deadline {
            return Err(Error::Timeout(
                "the relay stopped in the middle of a message".into(),
            ));
        }
    }
    RelayMessage::decode(word(4), &body).map(Some)
}

fn send(stream: &mut dyn RelayStream, message: &RelayMessage) -> Result<()> {
    stream.write_all(&message.encode())?;
    stream.flush()?;
    Ok(())
}

/// Waits for the next message that is not a Ping/Pong, up to `wait`.
fn expect_message(
    stream: &mut dyn RelayStream,
    wait: Duration,
    cancel: &CancelToken,
) -> Result<RelayMessage> {
    let deadline = Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match read_message(stream, left.max(Duration::from_millis(50)), cancel)? {
            Some(RelayMessage::Ping) => send(stream, &RelayMessage::Pong)?,
            Some(RelayMessage::Pong) => {}
            Some(other) => return Ok(other),
            None if Instant::now() >= deadline => {
                return Err(Error::Timeout("the relay did not answer".into()));
            }
            None => {}
        }
    }
}

/// An invitation to a relayed session, as the relay sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub from: DeviceId,
    pub key: Vec<u8>,
    pub address: Vec<u8>,
    pub port: u16,
    /// True: run the TLS server side on the relayed socket.
    pub server_socket: bool,
}

impl Invitation {
    pub(crate) fn from_message(message: RelayMessage) -> Result<Self> {
        let RelayMessage::SessionInvitation {
            from,
            key,
            address,
            port,
            server_socket,
        } = message
        else {
            return Err(Error::Protocol("expected a session invitation".into()));
        };
        let bytes: [u8; 32] = from.try_into().map_err(|_| {
            Error::Protocol("invitation names a device that is not 32 bytes".into())
        })?;
        Ok(Self {
            from: DeviceId::from_bytes(bytes),
            key,
            address,
            port,
            server_socket,
        })
    }
}

fn describe(code: i32, message: &str) -> String {
    let what = match code {
        RESPONSE_NOT_FOUND => "not found (the other device is not connected to this relay)",
        RESPONSE_ALREADY_CONNECTED => "already connected",
        _ => "refused",
    };
    if message.is_empty() {
        what.to_string()
    } else {
        format!("{what}: {message}")
    }
}

/// Asks `relay` for a session with `target` (temporary mode). Returns the
/// invitation for ourselves.
pub fn request_session(
    transport: &dyn RelayTransport,
    relay: &RelayServer,
    identity: &Identity,
    target: DeviceId,
    cancel: &CancelToken,
) -> Result<Invitation> {
    let mut stream = transport.protocol_connection(relay, identity)?;
    send(
        stream.as_mut(),
        &RelayMessage::ConnectRequest {
            id: target.as_bytes().to_vec(),
        },
    )?;
    match expect_message(stream.as_mut(), Duration::from_secs(15), cancel)? {
        invitation @ RelayMessage::SessionInvitation { .. } => Invitation::from_message(invitation),
        RelayMessage::Response { code, message } => Err(Error::Closed(format!(
            "relay {}:{} {}",
            relay.host,
            relay.port,
            describe(code, &message)
        ))),
        RelayMessage::RelayFull => Err(Error::Closed(format!(
            "relay {}:{} is full",
            relay.host, relay.port
        ))),
        _ => Err(Error::Protocol(
            "unexpected answer to a connect request".into(),
        )),
    }
}

/// Joins the session of an invitation (session mode). Returns the relayed
/// socket, ready for the secured handshake.
pub fn join_session(
    transport: &dyn RelayTransport,
    relay: &RelayServer,
    invitation: &Invitation,
    cancel: &CancelToken,
) -> Result<TcpStream> {
    let host = match invitation.address.as_slice() {
        [] => relay.host.clone(),
        a if a.iter().all(|b| *b == 0) => relay.host.clone(),
        [a, b, c, d] => format!("{a}.{b}.{c}.{d}"),
        a if a.len() == 16 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(a);
            std::net::Ipv6Addr::from(octets).to_string()
        }
        _ => return Err(Error::Protocol("invitation address is not an IP".into())),
    };
    let mut tcp = transport.session_connection(&host, invitation.port)?;
    tcp.set_read_timeout(Some(Duration::from_millis(100)))?;
    tcp.write_all(
        &RelayMessage::JoinSessionRequest {
            key: invitation.key.clone(),
        }
        .encode(),
    )?;
    match expect_message(&mut tcp, Duration::from_secs(15), cancel)? {
        RelayMessage::Response {
            code: RESPONSE_OK, ..
        } => Ok(tcp),
        RelayMessage::Response { code, message } => Err(Error::Closed(format!(
            "relay session {}",
            describe(code, &message)
        ))),
        RelayMessage::RelayFull => Err(Error::Closed("the relay is full".into())),
        _ => Err(Error::Protocol(
            "unexpected answer to joining a session".into(),
        )),
    }
}

/// How often we ping the relay (the specification asks for something at
/// least once a minute by default).
pub const PING_EVERY: Duration = Duration::from_secs(45);
/// Silence from the relay for this long ends the connection.
pub const SILENCE: Duration = Duration::from_secs(150);

/// Holds a permanent connection to `relay` and calls `on_invitation` for
/// each session someone asks for, until the connection fails or `cancel` is
/// set. `on_joined` is called once the relay accepted us.
pub fn hold_relay(
    transport: &dyn RelayTransport,
    relay: &RelayServer,
    identity: &Identity,
    cancel: &CancelToken,
    on_joined: &mut dyn FnMut(),
    on_invitation: &mut dyn FnMut(Invitation),
) -> Result<()> {
    let mut stream = transport.protocol_connection(relay, identity)?;
    send(stream.as_mut(), &RelayMessage::JoinRelayRequest)?;
    match expect_message(stream.as_mut(), Duration::from_secs(15), cancel)? {
        RelayMessage::Response {
            code: RESPONSE_OK, ..
        } => {}
        RelayMessage::Response { code, message } => {
            return Err(Error::Closed(format!(
                "relay {}:{} {}",
                relay.host,
                relay.port,
                describe(code, &message)
            )));
        }
        RelayMessage::RelayFull => return Err(Error::Closed("the relay is full".into())),
        _ => {
            return Err(Error::Protocol(
                "unexpected answer to joining a relay".into(),
            ));
        }
    }
    on_joined();
    let mut last_sent = Instant::now();
    let mut last_heard = Instant::now();
    loop {
        if let Some(message) = read_message(stream.as_mut(), Duration::from_millis(200), cancel)? {
            last_heard = Instant::now();
            match message {
                RelayMessage::Ping => send(stream.as_mut(), &RelayMessage::Pong)?,
                invitation @ RelayMessage::SessionInvitation { .. } => {
                    on_invitation(Invitation::from_message(invitation)?);
                }
                RelayMessage::RelayFull => {
                    return Err(Error::Closed("the relay is full".into()));
                }
                _ => {}
            }
        }
        if last_sent.elapsed() >= PING_EVERY {
            send(stream.as_mut(), &RelayMessage::Ping)?;
            last_sent = Instant::now();
        }
        if last_heard.elapsed() >= SILENCE {
            return Err(Error::Timeout("the relay went silent".into()));
        }
    }
}

/// The real transport: TLS (ALPN `bep-relay`) for protocol mode, plain TCP
/// for session mode. A pinned relay ID is checked; otherwise any
/// certificate is accepted, because the end-to-end handshake with the peer
/// is what authenticates the connection.
#[derive(Debug, Clone)]
pub struct TlsRelayTransport {
    pub timeout: Duration,
}

impl Default for TlsRelayTransport {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
        }
    }
}

fn connect_addr(host: &str, port: u16, timeout: Duration) -> Result<TcpStream> {
    let mut last = None;
    for target in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&target, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(last.map_or_else(
        || Error::Config(format!("the relay address {host} did not resolve")),
        Error::Io,
    ))
}

impl RelayTransport for TlsRelayTransport {
    fn protocol_connection(
        &self,
        relay: &RelayServer,
        identity: &Identity,
    ) -> Result<Box<dyn RelayStream>> {
        let tcp = connect_addr(&relay.host, relay.port, self.timeout)?;
        let trust = relay
            .pin
            .map_or(crate::tls::Trust::AnyCert, crate::tls::Trust::Pin);
        let stream = crate::tls::client_stream(
            tcp,
            &relay.host,
            trust,
            Some(identity),
            &[b"bep-relay"],
            self.timeout,
        )?;
        stream
            .sock
            .set_read_timeout(Some(Duration::from_millis(100)))?;
        Ok(Box::new(stream))
    }

    fn session_connection(&self, host: &str, port: u16) -> Result<TcpStream> {
        connect_addr(host, port, self.timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_round_trips_and_is_padded() {
        let messages = [
            RelayMessage::Ping,
            RelayMessage::Pong,
            RelayMessage::JoinRelayRequest,
            RelayMessage::RelayFull,
            RelayMessage::JoinSessionRequest { key: vec![1; 32] },
            RelayMessage::Response {
                code: 2,
                message: "abc".into(),
            },
            RelayMessage::ConnectRequest { id: vec![9; 32] },
            RelayMessage::SessionInvitation {
                from: vec![7; 32],
                key: vec![5; 32],
                address: vec![10, 0, 0, 1],
                port: 22067,
                server_socket: true,
            },
        ];
        for m in messages {
            let bytes = m.encode();
            assert_eq!(&bytes[..4], &MAGIC.to_be_bytes());
            assert_eq!(bytes.len() % 4, 0);
            let len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            assert_eq!(bytes.len(), 12 + len);
            let kind = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            assert_eq!(RelayMessage::decode(kind, &bytes[12..]).unwrap(), m);
        }
    }

    #[test]
    fn hostile_bodies_are_refused() {
        // length claims more than is there; trailing bytes; unknown type; huge field.
        assert!(RelayMessage::decode(3, &[0, 0, 0, 40, 1, 2]).is_err());
        assert!(RelayMessage::decode(0, &[0]).is_err());
        assert!(RelayMessage::decode(99, &[]).is_err());
        assert!(RelayMessage::decode(5, &[0, 0, 0xff, 0xff]).is_err());
        let mut state = 12345u64;
        for _ in 0..2000 {
            let mut body = Vec::new();
            for _ in 0..(state % 60) {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                body.push((state >> 33) as u8);
            }
            for kind in 0..9 {
                let _ = RelayMessage::decode(kind, &body);
            }
        }
    }

    #[test]
    fn relay_urls_parse() {
        let r =
            RelayServer::parse("relay://10.0.0.2:22067/?pingInterval=1m0s&providedBy=x").unwrap();
        assert_eq!((r.host.as_str(), r.port, r.pin), ("10.0.0.2", 22067, None));
        assert_eq!(
            RelayServer::parse("relay://example.org").unwrap().port,
            DEFAULT_RELAY_PORT
        );
        assert!(RelayServer::parse("tcp://x:1").is_err());
        assert!(RelayServer::parse("relay://x:notaport").is_err());
        let id = crate::Identity::generate().unwrap().device_id();
        let with = RelayServer::parse(&format!("relay://h:1/?id={id}")).unwrap();
        assert_eq!(with.pin, Some(id));
        assert_eq!(RelayServer::parse(&with.url()).unwrap(), with);
    }
}
