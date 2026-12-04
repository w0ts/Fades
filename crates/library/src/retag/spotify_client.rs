//! The streaming catalogue's Web API, with the user's developer app (client id and
//! secret): an app token by client credentials, kept for an hour, then the search,
//! track and album requests, each paced by the run's [`Limiter`] when there is one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine;
use serde_json::Value;

use super::client::{Request, Response, Transport, quote};
use super::limiter::Clock;
use super::limiter::Limiter;
use super::spotify::{SpotifyCatalog, SpotifyError};

pub const API: &str = "https://api.spotify.com/v1";
pub const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
/// How long an app token is used, and how close to its end it is renewed.
const TOKEN_LIFE_S: f64 = 3600.0;
const TOKEN_MARGIN_S: f64 = 60.0;

/// An app token and when it ends, shared by the clients of a run.
pub type TokenCache = Arc<Mutex<Option<(String, f64)>>>;

fn failed(status: u16, message: String, retry_after_s: f64) -> SpotifyError {
    SpotifyError::Failed {
        status,
        message,
        retry_after_s,
    }
}

/// Seconds the service asked to wait (Retry-After), 0 when none.
fn retry_after(response: &Response) -> f64 {
    response
        .header("retry-after")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map_or(0.0, |s| s.max(0.0))
}

/// An app token for the developer app; says why when there is none.
pub fn api_token(
    transport: &dyn Transport,
    client_id: &str,
    secret: &str,
    user_agent: &str,
) -> Result<String, SpotifyError> {
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("{client_id}:{secret}"));
    let request = Request {
        method: "POST",
        url: TOKEN_URL.to_owned(),
        headers: vec![
            ("Authorization".to_owned(), format!("Basic {auth}")),
            ("User-Agent".to_owned(), user_agent.to_owned()),
        ],
        form: vec![("grant_type".to_owned(), "client_credentials".to_owned())],
        json: None,
    };
    let unreachable =
        |e: &dyn std::fmt::Display| failed(0, format!("could not reach Spotify: {e}"), 0.0);
    let response = transport.send(&request).map_err(|e| unreachable(&e))?;
    if !(200..300).contains(&response.status) {
        return Err(failed(
            response.status,
            format!("Spotify refused the key ({})", response.status),
            retry_after(&response),
        ));
    }
    let data: Value = serde_json::from_str(&response.body).map_err(|e| unreachable(&e))?;
    match data.get("access_token") {
        Some(Value::String(token)) => Ok(token.clone()),
        _ => Err(unreachable(&"no access_token")),
    }
}

/// What the clients of one run share.
#[derive(Clone)]
pub struct Shared {
    pub user_agent: String,
    pub transport: Arc<dyn Transport>,
    pub clock: Arc<dyn Clock>,
    pub token: TokenCache,
    /// Paces every request but the token's; `None` for a single check.
    pub pacer: Option<Arc<Limiter>>,
    pub stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared")
            .field("user_agent", &self.user_agent)
            .finish_non_exhaustive()
    }
}

/// The catalogue's requests for one thread of a run.
pub struct SpotifyClient {
    client_id: String,
    secret: String,
    shared: Shared,
}

impl std::fmt::Debug for SpotifyClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpotifyClient").finish_non_exhaustive()
    }
}

impl SpotifyClient {
    pub fn new(client_id: &str, secret: &str, shared: Shared) -> Self {
        Self {
            client_id: client_id.trim().to_owned(),
            secret: secret.trim().to_owned(),
            shared,
        }
    }

    /// The app token, reused until it is about to end. Not paced.
    fn token(&self) -> Result<String, SpotifyError> {
        let shared = &self.shared;
        let mut cache = shared.token.lock().unwrap_or_else(PoisonError::into_inner);
        let now = shared.clock.now();
        if let Some((token, until)) = cache.as_ref()
            && *until > now + TOKEN_MARGIN_S
        {
            return Ok(token.clone());
        }
        if self.client_id.is_empty() || self.secret.is_empty() {
            return Err(failed(0, "no Spotify API key".to_owned(), 0.0));
        }
        let token = api_token(
            &*shared.transport,
            &self.client_id,
            &self.secret,
            &shared.user_agent,
        )?;
        *cache = Some((token.clone(), now + TOKEN_LIFE_S));
        Ok(token)
    }

    /// Ask the run's pacer before a request.
    fn gate(&self) -> Result<(), SpotifyError> {
        let stop = Arc::clone(&self.shared.stop);
        let should_stop = move || stop.load(Ordering::Relaxed);
        match &self.shared.pacer {
            Some(pacer) if !pacer.acquire(&should_stop) => Err(SpotifyError::Stopped),
            _ if should_stop() => Err(SpotifyError::Stopped),
            _ => Ok(()),
        }
    }

    fn get(&self, url: &str) -> Result<Value, SpotifyError> {
        let token = self.token()?;
        self.gate()?;
        let request = Request::get(
            url.to_owned(),
            vec![
                ("Accept".to_owned(), "application/json".to_owned()),
                ("Authorization".to_owned(), format!("Bearer {token}")),
            ],
        );
        let response = self
            .shared
            .transport
            .send(&request)
            .map_err(|e| failed(0, format!("could not reach Spotify: {e}"), 0.0))?;
        if !(200..300).contains(&response.status) {
            let head: String = response.body.chars().take(200).collect();
            return Err(failed(
                response.status,
                format!("Spotify said {}: {head:?}", response.status),
                retry_after(&response),
            ));
        }
        if response.body.trim().is_empty() {
            return Ok(Value::Object(serde_json::Map::new()));
        }
        serde_json::from_str(&response.body)
            .map_err(|e| failed(response.status, format!("unreadable answer: {e}"), 0.0))
    }
}

impl SpotifyCatalog for SpotifyClient {
    fn search(&mut self, q: &str) -> Result<Value, SpotifyError> {
        self.get(&format!("{API}/search?type=track&limit=5&q={}", quote(q)))
    }

    fn track(&mut self, id: &str) -> Result<Value, SpotifyError> {
        self.get(&format!("{API}/tracks/{}", quote(id)))
    }

    fn album(&mut self, id: &str) -> Result<Value, SpotifyError> {
        self.get(&format!("{API}/albums/{}", quote(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retag::client::fake::{FakeTransport, answer};
    use crate::retag::limiter::FakeClock;

    fn client(answers: Vec<Response>, pacer: Option<u32>) -> (SpotifyClient, Arc<FakeTransport>) {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(clock.clone(), answers);
        let pacer = pacer.map(|n| Arc::new(Limiter::new(n, clock.clone())));
        let c = SpotifyClient::new("id", "secret", shared(transport.clone(), clock, pacer));
        (c, transport)
    }

    fn shared(
        transport: Arc<FakeTransport>,
        clock: Arc<FakeClock>,
        pacer: Option<Arc<Limiter>>,
    ) -> Shared {
        Shared {
            user_agent: "Fades/test".into(),
            transport,
            clock,
            token: TokenCache::default(),
            pacer,
            stop: Arc::default(),
        }
    }

    fn token() -> Response {
        answer(200, r#"{"access_token": "T", "expires_in": 3600}"#)
    }

    #[test]
    fn the_app_token_is_asked_once_and_sent_as_bearer() {
        let (mut c, t) = client(
            vec![token(), answer(200, r#"{"id": "a"}"#), answer(200, "{}")],
            None,
        );
        assert_eq!(c.track("a").unwrap()["id"], "a");
        c.album("b").unwrap();
        let sent = t.sent();
        assert_eq!(sent.len(), 3);
        let auth = sent[0].1.header("Authorization").unwrap();
        assert_eq!(auth, "Basic aWQ6c2VjcmV0", "base64 of id:secret");
        assert_eq!(
            sent[0].1.form[0],
            ("grant_type".into(), "client_credentials".into())
        );
        assert_eq!(sent[1].1.header("Authorization"), Some("Bearer T"));
        assert!(sent[2].1.url.ends_with("/albums/b"));
    }

    #[test]
    fn a_refused_key_says_so() {
        let (mut c, _t) = client(vec![answer(400, "")], None);
        let e = c.search("x").unwrap_err();
        assert_eq!(e.to_string(), "Spotify refused the key (400)");
    }

    #[test]
    fn a_429_carries_its_wait() {
        let mut busy = answer(429, "slow down");
        busy.headers.push(("Retry-After".into(), "85560".into()));
        let (mut c, _t) = client(vec![token(), busy], None);
        let e = c.search("x").unwrap_err();
        assert!(e.quota_used_up(), "{e:?}");
    }

    #[test]
    fn the_search_is_quoted_and_paced() {
        let (mut c, t) = client(
            vec![token(), answer(200, "{}"), answer(200, "{}")],
            Some(60),
        );
        c.search(r#"track:"A B" artist:"C""#).unwrap();
        c.search("x").unwrap();
        let sent = t.sent();
        assert!(
            sent[1]
                .1
                .url
                .ends_with("q=track%3A%22A%20B%22%20artist%3A%22C%22")
        );
        assert!((sent[2].0 - sent[1].0 - 1.0).abs() < 1e-9, "60 a minute");
    }

    #[test]
    fn stop_stops_before_the_request() {
        let (mut c, t) = client(vec![token()], Some(60));
        c.shared.stop.store(true, Ordering::Relaxed);
        assert_eq!(c.search("x"), Err(SpotifyError::Stopped));
        assert_eq!(t.sent().len(), 1, "only the token");
    }

    #[test]
    fn no_key_no_request() {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(clock.clone(), Vec::new());
        let mut c = SpotifyClient::new("", "", shared(transport.clone(), clock, None));
        assert!(c.search("x").is_err());
        assert_eq!(transport.sent().len(), 0);
    }
}
