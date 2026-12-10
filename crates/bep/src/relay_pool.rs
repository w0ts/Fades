//! The public relay pool: fetch the list of relays, probe a sample for
//! latency, keep the fastest few. The network sits behind two traits
//! ([`PoolTransport`], [`RelayProber`]); tests use fakes.
//!
//! UNVERIFIED: the endpoint and its JSON shape (`{"relays":[{"url":
//! "relay://host:port/?id=...&..."}]}`) are from memory; the program's
//! documentation page for the pool was not confirmed. A list that does not
//! parse is an error, never a guess.

use std::fmt;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rand::seq::SliceRandom as _;

use crate::discovery::DiscoveryServer;
use crate::discovery_http::HttpsTransport;
use crate::relay::{DEFAULT_RELAY_POOL, RelayServer};
use crate::{Error, Result};

/// Fetches the pool document.
pub trait PoolTransport: Send + Sync + fmt::Debug {
    fn fetch(&self, url: &str) -> Result<Vec<u8>>;
}

/// Measures how long a relay takes to answer a connection.
pub trait RelayProber: Send + Sync + fmt::Debug {
    fn latency(&self, server: &RelayServer, timeout: Duration) -> Option<Duration>;
}

#[derive(Debug, Default)]
pub struct HttpsPool;

impl PoolTransport for HttpsPool {
    fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        let server = DiscoveryServer::parse(url)?;
        let reply = HttpsTransport::default().get(&server)?;
        if reply.status == 200 {
            Ok(reply.body)
        } else {
            Err(Error::Protocol(format!(
                "the relay pool answered {}",
                reply.status
            )))
        }
    }
}

/// TCP connect time to the relay's port.
#[derive(Debug, Default)]
pub struct TcpProber;

impl RelayProber for TcpProber {
    fn latency(&self, server: &RelayServer, timeout: Duration) -> Option<Duration> {
        let addr = (server.host.as_str(), server.port)
            .to_socket_addrs()
            .ok()?
            .next()?;
        let started = Instant::now();
        TcpStream::connect_timeout(&addr, timeout).ok()?;
        Some(started.elapsed())
    }
}

#[derive(Clone)]
pub struct RelayPool {
    pub url: String,
    /// How many of the fastest relays to keep.
    pub keep: usize,
    /// How many relays to probe at most (a random sample of the list).
    pub sample: usize,
    pub probe_timeout: Duration,
    pub transport: Option<Arc<dyn PoolTransport>>,
    pub prober: Option<Arc<dyn RelayProber>>,
}

impl fmt::Debug for RelayPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelayPool")
            .field("url", &self.url)
            .field("keep", &self.keep)
            .field("sample", &self.sample)
            .field("probe_timeout", &self.probe_timeout)
            .field("custom", &(self.transport.is_some(), self.prober.is_some()))
            .finish()
    }
}

impl RelayPool {
    /// The public pool ([`DEFAULT_RELAY_POOL`], UNVERIFIED).
    pub fn public() -> Self {
        Self {
            url: DEFAULT_RELAY_POOL.to_string(),
            keep: 3,
            sample: 12,
            probe_timeout: Duration::from_secs(3),
            transport: None,
            prober: None,
        }
    }

    /// Fetches the list, probes a sample in parallel and returns the
    /// reachable relays, fastest first (at most `keep`).
    pub fn pick(&self) -> Result<Vec<RelayServer>> {
        let transport: Arc<dyn PoolTransport> = self
            .transport
            .clone()
            .unwrap_or_else(|| Arc::new(HttpsPool));
        let prober: Arc<dyn RelayProber> =
            self.prober.clone().unwrap_or_else(|| Arc::new(TcpProber));
        let mut all = parse_pool(&transport.fetch(&self.url)?)?;
        all.shuffle(&mut rand::thread_rng());
        all.truncate(self.sample.max(1));
        let timeout = self.probe_timeout;
        let handles: Vec<_> = all
            .into_iter()
            .map(|server| {
                let prober = Arc::clone(&prober);
                std::thread::spawn(move || {
                    let t = prober.latency(&server, timeout);
                    t.map(|t| (t, server))
                })
            })
            .collect();
        let mut alive: Vec<(Duration, RelayServer)> = handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect();
        alive.sort_by_key(|(t, _)| *t);
        alive.truncate(self.keep.max(1));
        if alive.is_empty() {
            return Err(Error::Timeout("no relay of the pool answered".into()));
        }
        Ok(alive.into_iter().map(|(_, s)| s).collect())
    }
}

/// Reads the pool document; entries that do not parse are skipped, a
/// document that is not the expected shape is an error.
pub fn parse_pool(body: &[u8]) -> Result<Vec<RelayServer>> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| Error::Protocol(format!("the relay pool list is not JSON: {e}")))?;
    let list = value
        .get("relays")
        .and_then(|r| r.as_array())
        .ok_or_else(|| Error::Protocol("the relay pool list has no \"relays\"".into()))?;
    Ok(list
        .iter()
        .filter_map(|r| r.get("url")?.as_str())
        .filter_map(|u| RelayServer::parse(u).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const ID: &str = "MFZWI3D-BONSGYC-YLTMRWG-C43ENR5-QXGZDMM-FZWI3DP-BONSGYY-LTMRWAD";

    #[derive(Debug)]
    struct Fake(String);
    impl PoolTransport for Fake {
        fn fetch(&self, _: &str) -> Result<Vec<u8>> {
            Ok(self.0.clone().into_bytes())
        }
    }

    #[derive(Debug)]
    struct Times(HashMap<String, u64>);
    impl RelayProber for Times {
        fn latency(&self, s: &RelayServer, _: Duration) -> Option<Duration> {
            self.0.get(&s.host).map(|ms| Duration::from_millis(*ms))
        }
    }

    fn doc(hosts: &[&str]) -> String {
        let items: Vec<String> = hosts
            .iter()
            .map(|h| {
                format!(
                    r#"{{"url":"relay://{h}:22067/?id={ID}&pingInterval=1m0s","location":{{"city":"x"}}}}"#
                )
            })
            .collect();
        format!(r#"{{"relays":[{}, {{"url":"junk"}}]}}"#, items.join(","))
    }

    #[test]
    fn the_fastest_reachable_relays_are_kept() {
        let pool = RelayPool {
            transport: Some(Arc::new(Fake(doc(&["a", "b", "c", "d"])))),
            prober: Some(Arc::new(Times(
                [("a", 90), ("b", 10), ("c", 40)]
                    .map(|(k, v)| (k.to_string(), v))
                    .into(),
            ))),
            ..RelayPool::public()
        };
        let picked = pool.pick().unwrap();
        let hosts: Vec<_> = picked.iter().map(|s| s.host.as_str()).collect();
        assert_eq!(hosts, ["b", "c", "a"], "d does not answer, junk is skipped");
        assert!(picked[0].pin.is_some());
    }

    #[test]
    fn bad_documents_and_dead_pools_are_errors() {
        assert!(parse_pool(b"nope").is_err());
        assert!(parse_pool(b"{}").is_err());
        let pool = RelayPool {
            transport: Some(Arc::new(Fake(doc(&["a"])))),
            prober: Some(Arc::new(Times(HashMap::new()))),
            ..RelayPool::public()
        };
        assert!(pool.pick().is_err());
    }
}
