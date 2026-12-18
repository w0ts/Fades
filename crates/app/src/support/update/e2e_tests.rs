//! The update from end to end against a local server: the real client
//! ([`Network`], ureq) speaks plain HTTP to a server on 127.0.0.1 that plays
//! GitHub's API and its download host. Every `https://<host>/<path>` the
//! update asks for is sent to `http://127.0.0.1:<port>/<host>/<path>`, so
//! the server sees the host each request was meant for, and every header
//! the client really sent. Nothing leaves the machine.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use sha2::{Digest, Sha256};

use super::super::source::Access;
use super::super::{Asset, Release, newest_release};
use super::*;

/// A token no other test uses: found anywhere it must not be, it leaked.
const TOKEN: &str = "github_pat_e2e_never_logged_7f3a";

/// An answer of the server.
#[derive(Clone)]
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn ok(body: &[u8]) -> Answer {
    Answer {
        status: 200,
        headers: Vec::new(),
        body: body.to_vec(),
    }
}

fn status(status: u16, headers: &[(&str, &str)]) -> Answer {
    Answer {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        body: b"{}".to_vec(),
    }
}

fn moved(to: &str) -> Answer {
    status(302, &[("Location", to)])
}

/// A request as the server received it: `/<host>/<path>` and its headers,
/// names in lower case.
#[derive(Debug, Clone)]
struct Received {
    path: String,
    headers: Vec<(String, String)>,
}

impl Received {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// The local server: answers from a table, keeps every request.
struct Server {
    port: u16,
    answers: Arc<Mutex<HashMap<String, Answer>>>,
    received: Arc<Mutex<Vec<Received>>>,
    stop: Arc<AtomicBool>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let answers = Arc::new(Mutex::new(HashMap::<String, Answer>::new()));
        let received = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (table, log, done) = (answers.clone(), received.clone(), stop.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if done.load(Ordering::SeqCst) {
                    return;
                }
                if let Ok(stream) = stream {
                    serve(stream, &table, &log);
                }
            }
        });
        Self {
            port,
            answers,
            received,
            stop,
        }
    }

    /// Answers `url` (as the update asks for it) with `answer`.
    fn answer(&self, url: &str, answer: Answer) {
        let path = format!("/{}", url.strip_prefix("https://").unwrap());
        self.answers.lock().unwrap().insert(path, answer);
    }

    fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    fn client(&self) -> Loopback {
        Loopback {
            port: self.port,
            net: Network::default(),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

fn serve(
    mut stream: TcpStream,
    answers: &Mutex<HashMap<String, Answer>>,
    received: &Mutex<Vec<Received>>,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let path = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = header.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
        }
    }
    received.lock().unwrap().push(Received {
        path: path.clone(),
        headers,
    });
    let answer = answers
        .lock()
        .unwrap()
        .get(&path)
        .cloned()
        .unwrap_or_else(|| status(404, &[]));
    let mut head = format!(
        "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
        answer.status,
        answer.body.len()
    );
    for (k, v) in &answer.headers {
        write!(head, "{k}: {v}\r\n").unwrap();
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&answer.body);
    let _ = stream.flush();
}

/// The real client, sent to the local server.
struct Loopback {
    port: u16,
    net: Network,
}

impl Http for Loopback {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<net::Reply, String> {
        let rest = url.strip_prefix("https://").ok_or("not https")?;
        self.net
            .get(&format!("http://127.0.0.1:{}/{rest}", self.port), headers)
    }
}

/// Every log line of the test binary, to look for the token.
struct Capture(Mutex<Vec<String>>);

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        if let Ok(mut lines) = self.0.lock() {
            lines.push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

fn captured() -> &'static Capture {
    static CAPTURE: OnceLock<&'static Capture> = OnceLock::new();
    CAPTURE.get_or_init(|| {
        let capture: &'static Capture = Box::leak(Box::new(Capture(Mutex::new(Vec::new()))));
        log::set_logger(capture).expect("no other logger in the tests");
        log::set_max_level(log::LevelFilter::Trace);
        capture
    })
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut hex, b| {
            write!(hex, "{b:02x}").unwrap();
            hex
        })
}

const PUBLIC: &str = "https://api.github.com/repos/w0ts/Fades/releases?per_page=30";

const RELEASES: &str = r#"[
    {"tag_name": "v0.0.3", "html_url": "https://github.com/w0ts/Fades/releases/tag/v0.0.3",
     "draft": true, "body": "Not out yet.", "assets": []},
    {"tag_name": "v0.0.2", "html_url": "https://github.com/w0ts/Fades/releases/tag/v0.0.2",
     "body": "What is new in 0.0.2.", "prerelease": false,
     "assets": [{"id": 21, "name": "Fades_0.0.2_apple_universal.dmg", "size": 5}]},
    {"tag_name": "v0.0.2-beta1", "html_url": "https://github.com/w0ts/Fades/releases/tag/v0.0.2-beta1",
     "prerelease": true, "assets": []},
    {"tag_name": "mod-0.0.9", "html_url": "x", "assets": []}
]"#;

/// The headers a request may carry: nothing that tells who or what asks.
const ALLOWED: [&str; 6] = [
    "host",
    "accept",
    "user-agent",
    "x-github-api-version",
    "accept-encoding",
    "authorization",
];

#[test]
fn a_newer_release_is_offered_with_its_notes_and_the_check_sends_nothing_else() {
    let server = Server::start();
    server.answer(PUBLIC, ok(RELEASES.as_bytes()));
    let source = UpdateSource::app();
    let list = net::releases(&server.client(), &source).unwrap();

    let offered = newest_release(list.clone(), "0.0.1").unwrap();
    assert_eq!(offered.version(), "0.0.2", "the draft is never offered");
    assert_eq!(
        offered.url(),
        "https://github.com/w0ts/Fades/releases/tag/v0.0.2",
        "the notice links to the release's notes"
    );
    assert_eq!(newest_release(list.clone(), "0.0.2"), None, "same version");
    assert_eq!(newest_release(list.clone(), "0.0.3"), None, "newer copy");
    assert_eq!(
        newest_release(list, "0.0.2-beta0").unwrap().version(),
        "0.0.2",
        "a beta hears of the release that follows it"
    );

    let received = server.received();
    assert_eq!(
        received.len(),
        1,
        "one request, and no download: {received:?}"
    );
    let request = &received[0];
    assert_eq!(
        request.path,
        "/api.github.com/repos/w0ts/Fades/releases?per_page=30"
    );
    for (name, value) in &request.headers {
        assert!(ALLOWED.contains(&name.as_str()), "{name}: {value}");
    }
    assert_eq!(request.header("authorization"), None);
    assert_eq!(
        request.header("accept"),
        Some("application/vnd.github+json")
    );
    assert_eq!(
        request.header("user-agent"),
        Some(crate::retag::http::user_agent().as_str()),
        "the app's name and version, nothing about the user"
    );
    assert!(request.header("cookie").is_none());
}

/// A release of the private edition, its installer and checksum behind
/// GitHub's API, the bytes on another host.
fn plus_release(server: &Server, source: &UpdateSource, image: &[u8], listed: &[u8]) -> Release {
    let name = "Fades-Plus_0.0.2_apple_universal.dmg";
    let file = "https://objects.githubusercontent.com/github-production-release-asset/21?sig=s";
    let sums = "https://objects.githubusercontent.com/github-production-release-asset/22?sig=s";
    server.answer(&source.asset_url(21), moved(file));
    server.answer(&source.asset_url(22), moved(sums));
    server.answer(file, ok(image));
    server.answer(sums, ok(format!("{}  {name}\n", hex(listed)).as_bytes()));
    Release {
        tag: "v0.0.2".into(),
        page: "https://github.com/w0ts/Fades-Plus/releases/tag/v0.0.2".into(),
        assets: vec![
            Asset {
                id: 21,
                name: name.into(),
                size: image.len() as u64,
            },
            Asset {
                id: 22,
                name: format!("{name}.sha256"),
                size: 100,
            },
        ],
    }
}

fn plus() -> UpdateSource {
    UpdateSource::new("w0ts/Fades-Plus", "Fades-Plus", "Fades Plus").with_token(TOKEN)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-update-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_installer_is_kept_only_when_it_matches_and_the_token_stays_with_the_api() {
    let log = captured();
    let server = Server::start();
    let source = plus();
    let release = plus_release(&server, &source, b"image", b"image");
    let dir = scratch("match");
    std::fs::create_dir_all(&dir).unwrap();
    let shared = Shared::default();
    let file = fetch_checked(
        &server.client(),
        &source,
        &release,
        Platform::Mac,
        &dir,
        &shared,
    )
    .unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"image");
    assert_eq!(shared.done.load(Ordering::Relaxed), 5);

    let received = server.received();
    assert_eq!(
        received.len(),
        4,
        "checksum then installer, each redirected"
    );
    for request in &received {
        for (name, value) in &request.headers {
            assert!(ALLOWED.contains(&name.as_str()), "{name}: {value}");
        }
        let to_api = request.path.starts_with("/api.github.com/");
        let bearer = format!("Bearer {TOKEN}");
        assert_eq!(
            request.header("authorization"),
            to_api.then_some(bearer.as_str()),
            "the token goes to the API alone: {}",
            request.path
        );
        assert_eq!(
            request.header("accept"),
            Some("application/octet-stream"),
            "{}",
            request.path
        );
    }

    // A download that does not match its published checksum is refused
    // and removed.
    let bad = plus_release(&server, &source, b"imagf", b"image");
    let refused = fetch_checked(
        &server.client(),
        &source,
        &bad,
        Platform::Mac,
        &dir,
        &shared,
    );
    assert!(refused.unwrap_err().contains("checksum"));
    assert!(!file.exists(), "the refused installer is deleted");

    // The whole install: whatever stops it (a refused checksum here, and
    // on this test binary, which is no app bundle, the preparation), the
    // update's folder is gone afterwards.
    for (image, listed) in [(b"image", b"image"), (b"imagf", b"image")] {
        let found = Found {
            release: plus_release(&server, &source, image, listed),
            source: source.clone(),
            addon: None,
            installs: Installs::Yes,
        };
        let work = scratch("run");
        let result = run(&server.client(), &found, &work, &Shared::default());
        let error = result.unwrap_err();
        assert!(!error.contains(TOKEN));
        assert!(!work.exists(), "nothing is left after a failed install");
    }

    assert!(!format!("{source:?}").contains(TOKEN));
    let lines = log.0.lock().unwrap();
    assert!(
        lines.iter().all(|l| !l.contains(TOKEN)),
        "the token is never logged"
    );
    drop(lines);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn githubs_refusals_and_limits_get_their_own_calm_answers() {
    let server = Server::start();
    let source = plus();
    let url = source.releases_url();
    let client = server.client();
    let cases = [
        (status(401, &[]), Access::Refused),
        (status(404, &[]), Access::NoAccess),
        (
            status(403, &[("X-RateLimit-Remaining", "12")]),
            Access::NoAccess,
        ),
        (
            status(403, &[("X-RateLimit-Remaining", "0")]),
            Access::Failed(net::LIMITED.into()),
        ),
        (
            status(403, &[("Retry-After", "60")]),
            Access::Failed(net::LIMITED.into()),
        ),
        (status(429, &[]), Access::Failed(net::LIMITED.into())),
        (
            status(503, &[]),
            Access::Failed("GitHub answered 503. Try again later.".into()),
        ),
    ];
    for (answer, expected) in cases {
        let what = answer.status;
        server.answer(&url, answer);
        assert_eq!(net::probe(&client, &source), expected, "{what}");
        assert!(net::releases(&client, &source).is_err(), "{what}");
    }
    let mut works = ok(RELEASES.as_bytes());
    works.headers.push((
        "github-authentication-token-expiration".into(),
        "2027-01-31 10:00:00 UTC".into(),
    ));
    server.answer(&url, works);
    assert_eq!(
        net::probe(&client, &source),
        Access::Works {
            expires: Some("2027-01-31 10:00:00 UTC".into())
        }
    );

    // A download refused or limited half way through the install.
    let release = plus_release(&server, &source, b"image", b"image");
    server.answer(&source.asset_url(22), status(429, &[]));
    let dir = scratch("limited");
    std::fs::create_dir_all(&dir).unwrap();
    let shared = Shared::default();
    let limited = fetch_checked(&client, &source, &release, Platform::Mac, &dir, &shared);
    assert_eq!(limited.unwrap_err(), net::LIMITED);
    server.answer(&source.asset_url(22), status(401, &[]));
    let refused = fetch_checked(&client, &source, &release, Platform::Mac, &dir, &shared);
    assert!(
        refused
            .unwrap_err()
            .starts_with("GitHub refused the download")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn no_network_is_a_calm_message_and_the_token_owner_hears_it() {
    // A port nobody listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let client = Loopback {
        port,
        net: Network::default(),
    };
    let heard = Arc::new(Mutex::new(Vec::new()));
    let log = heard.clone();
    let source = plus().on_answer(Arc::new(move |a: &Access| {
        log.lock().unwrap().push(a.clone());
    }));
    assert_eq!(net::releases(&client, &source).unwrap_err(), net::OFFLINE);
    assert_eq!(
        *heard.lock().unwrap(),
        [Access::Failed(net::OFFLINE.into())]
    );
    assert_eq!(
        net::probe(&client, &source),
        Access::Failed(net::OFFLINE.into())
    );
}

#[test]
fn a_new_start_clears_the_last_update_but_keeps_the_helpers_log() {
    let dir = scratch("clean");
    std::fs::create_dir_all(dir.join("mount")).unwrap();
    std::fs::write(dir.join("Fades_0.0.2_apple_universal.dmg"), b"x").unwrap();
    std::fs::write(dir.join("swap.sh"), b"x").unwrap();
    std::fs::write(dir.join(SWAP_LOG), b"updated").unwrap();
    clear(&dir);
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, [SWAP_LOG]);
    clear(&dir.join("missing"));
    std::fs::remove_dir_all(&dir).unwrap();
}
