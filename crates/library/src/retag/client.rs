//! A small, polite client of the release database's API: search, release and
//! identity, paced by a shared [`Limiter`], with the retries the service needs.
//!
//! 25 requests a minute without a token, 60 with one; every answer says how many
//! are left. A 429 makes every thread wait a minute (three times at most); a 5xx is
//! asked once more after 3 s. The transport is a trait so tests run offline.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::discogs::Search;
use super::limiter::{Limiter, wait};
use super::lookup::{Catalog, CatalogError};

pub const API: &str = "https://api.discogs.com";
/// Requests a minute granted without / with a token, until the server says.
pub const ANONYMOUS_PER_MIN: u32 = 25;
pub const TOKEN_PER_MIN: u32 = 60;
const RETRY_429: u32 = 3;
const WAIT_429_S: f64 = 61.0;
const WAIT_5XX_S: f64 = 3.0;

/// One HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// A form body (`application/x-www-form-urlencoded`).
    pub form: Vec<(String, String)>,
    /// A JSON body (`application/json`), sent with any method; it wins over `form`.
    pub json: Option<String>,
}

impl Request {
    pub fn get(url: String, headers: Vec<(String, String)>) -> Self {
        Self {
            method: "GET",
            url,
            headers,
            form: Vec::new(),
            json: None,
        }
    }

    /// A request with a JSON body: `method` is "POST", "PUT" or "DELETE".
    pub fn json(
        method: &'static str,
        url: String,
        headers: Vec<(String, String)>,
        body: String,
    ) -> Self {
        Self {
            method,
            url,
            headers,
            form: Vec::new(),
            json: Some(body),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// An answer, whatever its status (an HTTP error is an answer too).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// The network. `Err` when no answer came at all (offline, timeout, DNS).
pub trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> Result<Response, String>;

    /// The raw bytes at `url` (an image): (status, body). By default the network cannot.
    fn fetch_bytes(
        &self,
        url: &str,
        headers: &[(String, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        let _ = (url, headers);
        Err("this transport fetches no bytes".to_owned())
    }
}

/// The query string of `params`, form-encoded.
pub fn encode_query<'a>(params: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    params
        .into_iter()
        .map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// `application/x-www-form-urlencoded`: spaces as "+", the rest percent-encoded.
pub fn form_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 15)]));
            }
        }
    }
    out
}

/// Percent-encoding for a path or a query value (spaces as "%20").
pub fn quote(text: &str) -> String {
    form_encode(text).replace('+', "%20")
}

/// The calls of one thread; threads that share an allowance share the limiter.
pub struct DiscogsClient {
    token: String,
    user_agent: String,
    transport: Arc<dyn Transport>,
    limiter: Arc<Limiter>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for DiscogsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscogsClient")
            .field("authenticated", &!self.token.is_empty())
            .finish_non_exhaustive()
    }
}

fn failed(status: u16, message: impl Into<String>) -> CatalogError {
    CatalogError::Failed {
        status,
        message: message.into(),
    }
}

impl DiscogsClient {
    pub fn new(
        token: &str,
        user_agent: &str,
        transport: Arc<dyn Transport>,
        limiter: Arc<Limiter>,
        stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            token: token.trim().to_owned(),
            user_agent: user_agent.to_owned(),
            transport,
            limiter,
            stop,
        }
    }

    /// The pace a run starts at, before the server says.
    pub fn per_minute_for(token: &str) -> u32 {
        if token.trim().is_empty() {
            ANONYMOUS_PER_MIN
        } else {
            TOKEN_PER_MIN
        }
    }

    pub fn per_minute(&self) -> u32 {
        self.limiter.per_minute()
    }

    /// Who the token belongs to: the settings page's "Test" button.
    pub fn check(&mut self) -> Result<String, CatalogError> {
        if self.token.is_empty() {
            return Err(failed(401, "no token"));
        }
        Ok(super::json::text(&self.get("/oauth/identity")?, "username"))
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn learn_limit(&self, response: &Response) {
        let read = |name| {
            response
                .header(name)
                .map(str::trim)
                .filter(|v| !v.is_empty())
        };
        let limit = read("x-discogs-ratelimit").map(str::parse::<u32>);
        let remaining = read("x-discogs-ratelimit-remaining").map(str::parse::<i64>);
        match (limit, remaining) {
            (Some(Err(_)), _) | (_, Some(Err(_))) => {}
            (limit, remaining) => self.limiter.learn(
                limit.and_then(Result::ok).unwrap_or(0),
                remaining.and_then(Result::ok).unwrap_or(-1),
            ),
        }
    }

    fn headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![
            ("User-Agent".to_owned(), self.user_agent.clone()),
            ("Accept".to_owned(), "application/json".to_owned()),
        ];
        if !self.token.is_empty() {
            headers.push((
                "Authorization".to_owned(),
                format!("Discogs token={}", self.token),
            ));
        }
        headers
    }

    fn get(&mut self, path: &str) -> Result<Value, CatalogError> {
        let stop = Arc::clone(&self.stop);
        let should_stop = move || stop.load(Ordering::Relaxed);
        let (mut waited_429, mut server_retried) = (0, false);
        loop {
            if !self.limiter.acquire(&should_stop) || self.stopped() {
                return Err(CatalogError::Stopped);
            }
            let request = Request::get(format!("{API}{path}"), self.headers());
            let response = self
                .transport
                .send(&request)
                .map_err(|e| failed(0, format!("network: {e}")))?;
            self.learn_limit(&response);
            match response.status {
                429 if waited_429 >= RETRY_429 => return Err(failed(429, "rate limited")),
                429 => {
                    waited_429 += 1;
                    self.limiter.pause(WAIT_429_S);
                }
                s if s >= 500 && !server_retried => {
                    server_retried = true;
                    wait(self.limiter.clock(), WAIT_5XX_S, &should_stop);
                }
                401 => return Err(failed(401, "Discogs refused the token")),
                404 => return Err(failed(404, "not found")),
                200 => return read_object(&response),
                s => return Err(failed(s, format!("HTTP {s}"))),
            }
        }
    }
}

fn read_object(response: &Response) -> Result<Value, CatalogError> {
    match serde_json::from_str::<Value>(&response.body) {
        Ok(data @ Value::Object(_)) => Ok(data),
        Ok(_) => Err(failed(response.status, "unexpected answer")),
        Err(e) => Err(failed(response.status, format!("unreadable answer: {e}"))),
    }
}

impl Catalog for DiscogsClient {
    fn search(&mut self, search: &Search) -> Result<Vec<Value>, CatalogError> {
        let data = self.get(&format!(
            "/database/search?{}",
            encode_query(search.params())
        ))?;
        Ok(match data.get("results") {
            Some(Value::Array(results)) => results.clone(),
            _ => Vec::new(),
        })
    }

    fn release(&mut self, id: i64) -> Result<Value, CatalogError> {
        self.get(&format!("/releases/{id}"))
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use std::sync::Mutex;

    use super::*;
    use crate::retag::limiter::{Clock, FakeClock};

    /// Answers in order, and what was sent, with the time it was sent.
    pub(crate) struct FakeTransport {
        pub clock: Arc<FakeClock>,
        pub answers: Mutex<Vec<Result<Response, String>>>,
        pub sent: Mutex<Vec<(f64, Request)>>,
    }

    impl FakeTransport {
        pub fn new(clock: Arc<FakeClock>, answers: Vec<Response>) -> Arc<Self> {
            Arc::new(Self {
                clock,
                answers: Mutex::new(answers.into_iter().map(Ok).collect()),
                sent: Mutex::new(Vec::new()),
            })
        }

        pub fn sent(&self) -> Vec<(f64, Request)> {
            self.sent.lock().unwrap().clone()
        }
    }

    impl Transport for FakeTransport {
        fn send(&self, request: &Request) -> Result<Response, String> {
            self.sent
                .lock()
                .unwrap()
                .push((self.clock.now(), request.clone()));
            let mut answers = self.answers.lock().unwrap();
            if answers.is_empty() {
                Err("no more answers".to_owned())
            } else {
                answers.remove(0)
            }
        }
    }

    pub fn answer(status: u16, body: &str) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: body.to_owned(),
        }
    }

    pub fn ok(body: &str, limit: u32, remaining: i64) -> Response {
        Response {
            status: 200,
            headers: vec![
                ("x-discogs-ratelimit".to_owned(), limit.to_string()),
                (
                    "x-discogs-ratelimit-remaining".to_owned(),
                    remaining.to_string(),
                ),
            ],
            body: body.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use crate::retag::limiter::FakeClock;

    fn client(answers: Vec<Response>, token: &str) -> (DiscogsClient, Arc<FakeTransport>) {
        let clock = Arc::new(FakeClock::default());
        let transport = FakeTransport::new(clock.clone(), answers);
        let limiter = Arc::new(Limiter::new(DiscogsClient::per_minute_for(token), clock));
        let client = DiscogsClient::new(
            token,
            "Fades/test",
            transport.clone(),
            limiter,
            Arc::default(),
        );
        (client, transport)
    }

    fn status(e: &CatalogError) -> u16 {
        match e {
            CatalogError::Failed { status, .. } => *status,
            CatalogError::Stopped => u16::MAX,
        }
    }

    #[test]
    fn requests_are_spread_evenly_over_the_minute() {
        let answers = (0..4).map(|_| ok(r#"{"results": []}"#, 25, 25)).collect();
        let (mut c, t) = client(answers, "");
        for _ in 0..4 {
            c.search(&Search::free_text("x")).unwrap();
        }
        let sent = t.sent();
        for pair in sent.windows(2) {
            assert!((pair[1].0 - pair[0].0 - 60.0 / 25.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_token_is_sent_and_its_rate_used() {
        let (mut c, t) = client(vec![ok(r#"{"results": []}"#, 60, 59)], "t0k");
        c.search(&Search::free_text("x")).unwrap();
        assert_eq!(
            t.sent()[0].1.header("Authorization"),
            Some("Discogs token=t0k")
        );
        assert_eq!(t.sent()[0].1.header("User-Agent"), Some("Fades/test"));
        assert_eq!(c.per_minute(), 60);
    }

    #[test]
    fn threads_share_one_allowance() {
        let clock = Arc::new(FakeClock::default());
        let answers = (0..3).map(|_| answer(200, "{}")).collect();
        let transport = FakeTransport::new(clock.clone(), answers);
        let limiter = Arc::new(Limiter::new(3, clock));
        let make =
            || DiscogsClient::new("", "ua", transport.clone(), limiter.clone(), Arc::default());
        let (mut a, mut b) = (make(), make());
        a.release(1).unwrap();
        b.release(1).unwrap();
        a.release(1).unwrap();
        let at: Vec<f64> = transport.sent().iter().map(|(t, _)| *t).collect();
        assert!(
            (at[1] - 20.0).abs() < 1e-9 && (at[2] - 60.0).abs() < 1e-9,
            "{at:?}"
        );
    }

    #[test]
    fn the_server_count_wins_over_ours() {
        let (mut c, t) = client(vec![ok("{}", 25, 1), ok("{}", 25, 20)], "");
        c.release(1).unwrap();
        c.release(1).unwrap();
        assert!((t.sent()[1].0 - 60.0).abs() < 1e-9);
    }

    #[test]
    fn a_429_waits_a_minute_and_retries() {
        let (mut c, t) = client(vec![answer(429, ""), ok(r#"{"id": 5}"#, 25, 20)], "");
        assert_eq!(c.release(5).unwrap()["id"], 5);
        let sent = t.sent();
        assert!(sent[1].0 - sent[0].0 >= 60.0);
    }

    #[test]
    fn a_server_error_is_retried_once() {
        let (mut c, _t) = client(vec![answer(500, ""), ok(r#"{"id": 5}"#, 25, 20)], "");
        assert_eq!(c.release(5).unwrap()["id"], 5);
        let (mut c, _t) = client(vec![answer(500, ""), answer(502, "")], "");
        assert_eq!(status(&c.release(5).unwrap_err()), 502);
    }

    #[test]
    fn a_refused_token_says_so() {
        let (mut c, _t) = client(vec![answer(401, "")], "bad");
        let e = c.release(1).unwrap_err();
        assert!(e.to_string().contains("token"), "{e}");
    }

    #[test]
    fn stop_interrupts_the_wait() {
        let (mut c, _t) = client(vec![ok("{}", 25, 20)], "");
        c.release(1).unwrap();
        c.stop.store(true, Ordering::Relaxed);
        assert_eq!(c.release(1), Err(CatalogError::Stopped));
        assert!(c.limiter.clock().now() < 1.0);
    }

    #[test]
    fn search_sends_only_the_given_fields() {
        let (mut c, t) = client(vec![ok(r#"{"results": [{"id": 1}]}"#, 25, 20)], "");
        let found = c.search(&Search::by_artist("Aero", "Come Again")).unwrap();
        assert_eq!(found, vec![serde_json::json!({"id": 1})]);
        let url = &t.sent()[0].1.url;
        assert!(
            url.contains("artist=Aero") && url.contains("track=Come+Again"),
            "{url}"
        );
        assert!(
            !url.contains("release_title") && url.contains("type=release"),
            "{url}"
        );
    }

    #[test]
    fn four_429s_in_a_row_give_up_as_rate_limited() {
        let (mut c, t) = client((0..4).map(|_| answer(429, "")).collect(), "");
        assert_eq!(status(&c.release(1).unwrap_err()), 429);
        assert_eq!(t.sent().len(), 4);
    }

    #[test]
    fn a_server_error_after_429s_reports_its_own_status() {
        let mut answers: Vec<Response> = (0..3).map(|_| answer(429, "")).collect();
        answers.extend([answer(503, ""), answer(503, "")]);
        let (mut c, _t) = client(answers, "");
        assert_eq!(status(&c.release(1).unwrap_err()), 503);
    }

    #[test]
    fn no_answer_is_a_network_failure_and_bad_json_is_unreadable() {
        let (mut c, _t) = client(Vec::new(), "");
        assert_eq!(status(&c.release(1).unwrap_err()), 0);
        let (mut c, _t) = client(vec![answer(200, "<html>")], "");
        assert!(c.release(1).unwrap_err().to_string().contains("unreadable"));
    }

    #[test]
    fn the_identity_needs_a_token() {
        let (mut c, _t) = client(Vec::new(), "");
        assert_eq!(status(&c.check().unwrap_err()), 401);
        let (mut c, t) = client(vec![ok(r#"{"username": "dj"}"#, 60, 59)], "tok");
        assert_eq!(c.check().unwrap(), "dj");
        assert!(t.sent()[0].1.url.ends_with("/oauth/identity"));
    }

    #[test]
    fn forms_are_encoded_like_a_browser() {
        assert_eq!(
            form_encode("Come Again & Co/é"),
            "Come+Again+%26+Co%2F%C3%A9"
        );
        assert_eq!(quote("a b"), "a%20b");
    }
}
