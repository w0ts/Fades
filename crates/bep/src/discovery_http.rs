//! The real discovery transport: a small HTTP/1.1 client over TLS (one
//! request per connection, `Connection: close`). Never used in tests against
//! the public servers; the tests run it against a loopback server.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::device_id::DeviceId;
use crate::discovery::{DiscoveryServer, DiscoveryTransport, HttpReply};
use crate::identity::Identity;
use crate::tls::{self, Trust};
use crate::{Error, Result};

/// The most bytes of an answer that are read.
const MAX_REPLY: usize = 1 << 20;

#[derive(Debug, Clone)]
pub struct HttpsTransport {
    pub timeout: Duration,
}

impl Default for HttpsTransport {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
        }
    }
}

impl HttpsTransport {
    fn exchange(
        &self,
        server: &DiscoveryServer,
        identity: Option<&Identity>,
        request: &str,
        body: &str,
    ) -> Result<HttpReply> {
        // Every address the name resolves to, in turn: the first one may be
        // of a family this network cannot reach (IPv6 without a route).
        let mut tcp = None;
        let mut last = None;
        for addr in (server.host.as_str(), server.port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&addr, self.timeout) {
                Ok(stream) => {
                    tcp = Some(stream);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let tcp = match (tcp, last) {
            (Some(stream), _) => stream,
            (None, Some(e)) => return Err(step("connecting", Error::Io(e))),
            (None, None) => return Err(Error::Config(format!("{server} did not resolve"))),
        };
        let trust = server.pin.map_or(Trust::WebPki, Trust::Pin);
        let mut stream = tls::client_stream(tcp, &server.host, trust, identity, &[], self.timeout)
            .map_err(|e| step("the secure connection", e))?;
        stream
            .write_all(request.as_bytes())
            .and_then(|()| stream.write_all(body.as_bytes()))
            .and_then(|()| stream.flush())
            .map_err(|e| step("sending the request", Error::Io(e)))?;
        let mut raw = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    if raw.len() > MAX_REPLY {
                        return Err(Error::TooBig("the discovery answer is too big".into()));
                    }
                }
                // A server that closes without the TLS goodbye: the answer
                // is whatever arrived.
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(step("reading the answer", Error::Io(e))),
            }
        }
        parse_http_response(&raw)
    }

    fn head(
        method: &str,
        server: &DiscoveryServer,
        target: &str,
        body_len: Option<usize>,
    ) -> String {
        let mut text = format!(
            "{method} {target} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Fades\r\nAccept: application/json\r\nConnection: close\r\n",
            server.host
        );
        if let Some(len) = body_len {
            let _ = write!(
                text,
                "Content-Type: application/json\r\nContent-Length: {len}\r\n"
            );
        }
        text.push_str("\r\n");
        text
    }
}

impl HttpsTransport {
    /// A plain GET of `server.path` (no client certificate): used for the
    /// relay pool list.
    pub fn get(&self, server: &DiscoveryServer) -> Result<HttpReply> {
        let head = Self::head("GET", server, &server.path, None);
        self.exchange(server, None, &head, "")
    }
}

impl DiscoveryTransport for HttpsTransport {
    fn announce(
        &self,
        server: &DiscoveryServer,
        identity: &Identity,
        body: &str,
    ) -> Result<HttpReply> {
        let head = Self::head("POST", server, &server.path, Some(body.len()));
        self.exchange(server, Some(identity), &head, body)
    }

    fn lookup(
        &self,
        server: &DiscoveryServer,
        identity: &Identity,
        device: DeviceId,
    ) -> Result<HttpReply> {
        let sep = if server.path.contains('?') { '&' } else { '?' };
        let target = format!("{}{sep}device={device}", server.path);
        let head = Self::head("GET", server, &target, None);
        self.exchange(server, Some(identity), &head, "")
    }
}

/// Says which step of the exchange a network error happened in.
fn step(what: &str, e: Error) -> Error {
    match e {
        Error::Io(io) => Error::Io(std::io::Error::new(io.kind(), format!("{what}: {io}"))),
        other => other,
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Reads a complete HTTP/1.1 response held in memory: status line, the two
/// headers the protocol uses, and the body (content-length, chunked, or
/// until the end).
pub fn parse_http_response(raw: &[u8]) -> Result<HttpReply> {
    let bad = |why: &str| Error::Protocol(format!("unreadable HTTP answer: {why}"));
    let split = find(raw, b"\r\n\r\n").ok_or_else(|| bad("no end of headers"))?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| bad("headers are not text"))?;
    let rest = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or_else(|| bad("empty"))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| bad("no status"))?;
    let mut reply = HttpReply {
        status,
        ..HttpReply::default()
    };
    let mut length = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "reannounce-after" => reply.reannounce_after = value.parse().ok(),
            "retry-after" => reply.retry_after = value.parse().ok(),
            "content-length" => length = value.parse::<usize>().ok(),
            "transfer-encoding" => chunked = value.to_ascii_lowercase().contains("chunked"),
            _ => {}
        }
    }
    reply.body = if chunked {
        decode_chunked(rest)?
    } else if let Some(len) = length {
        rest[..len.min(rest.len())].to_vec()
    } else {
        rest.to_vec()
    };
    Ok(reply)
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>> {
    let bad = || Error::Protocol("unreadable HTTP answer: bad chunk".into());
    let mut out = Vec::new();
    loop {
        let eol = find(data, b"\r\n").ok_or_else(bad)?;
        let size_text = std::str::from_utf8(&data[..eol]).map_err(|_| bad())?;
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16).map_err(|_| bad())?;
        data = &data[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        if data.len() < size + 2 || out.len() + size > MAX_REPLY {
            return Err(bad());
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_and_chunked_answers_are_read() {
        let plain =
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nReannounce-After: 900\r\n\r\nhello-extra";
        let r = parse_http_response(plain).unwrap();
        assert_eq!(
            (r.status, r.reannounce_after, r.body.as_slice()),
            (200, Some(900), &b"hello"[..])
        );
        let chunked = b"HTTP/1.1 429 Too Many\r\nRetry-After: 30\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n";
        let r = parse_http_response(chunked).unwrap();
        assert_eq!(
            (r.status, r.retry_after, r.body.as_slice()),
            (429, Some(30), &b"abcde"[..])
        );
    }

    #[test]
    fn garbage_answers_are_refused() {
        for bad in [
            &b""[..],
            b"HTTP/1.1",
            b"HTTP/1.1 abc\r\n\r\n",
            b"HTTP/1.1 200\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
        ] {
            assert!(parse_http_response(bad).is_err(), "{bad:?}");
        }
    }
}
