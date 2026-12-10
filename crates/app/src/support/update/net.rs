//! The requests to GitHub: the list of releases, then, after the user's
//! click, one installer and its checksum. The network sits behind [`Http`]
//! so the tests answer with a fake. Redirects are followed here, not by the
//! client, so the token never leaves GitHub's API ([`UpdateSource::headers`]).

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::source::{Access, UpdateSource};
use super::{Asset, Release};

/// What a GET answered.
pub struct Reply {
    pub status: u16,
    /// Where a redirect sends the request on.
    pub location: Option<String>,
    /// When the token sent ends (GitHub's
    /// `github-authentication-token-expiration`).
    pub expires: Option<String>,
    /// GitHub takes no more requests for now (its rate limits).
    pub limited: bool,
    pub body: Box<dyn Read + Send>,
}

/// No answer at all (offline, no name lookup, GitHub down).
pub const OFFLINE: &str = "GitHub could not be reached. Check the connection and try again.";
/// GitHub's rate limit.
pub const LIMITED: &str =
    "GitHub takes no more requests from this connection for now. Try again in an hour.";
/// The download broke off half way.
const BROKE_OFF: &str = "The download broke off. Check the connection and try again.";

/// Whether an answer is GitHub's rate limit: 429, or 403 with no requests
/// left or a time to wait.
pub fn rate_limited(status: u16, remaining: Option<&str>, retry_after: bool) -> bool {
    status == 429 || (status == 403 && (remaining.map(str::trim) == Some("0") || retry_after))
}

/// How GitHub answered, a rate limit apart from a refused token.
fn access_of(reply: &Reply) -> Access {
    if reply.limited {
        Access::Failed(crate::i18n::tr(LIMITED).to_owned())
    } else {
        Access::of(reply.status, reply.expires.as_deref())
    }
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reply")
            .field("status", &self.status)
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

/// The network.
pub trait Http: Send + Sync {
    /// A GET of `url` with `headers`, any status, redirects not followed.
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Reply, String>;
}

/// The real network.
pub struct Network {
    agent: ureq::Agent,
}

impl std::fmt::Debug for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Network").finish_non_exhaustive()
    }
}

impl Default for Network {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .new_agent();
        Self { agent }
    }
}

impl Http for Network {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Reply, String> {
        let mut get = self.agent.get(url);
        for (name, value) in headers {
            get = get.header(name, value);
        }
        let answer = get.call().map_err(|e| {
            log::info!("update: {url}: {e}");
            crate::i18n::tr(OFFLINE).to_owned()
        })?;
        let header = |name: &str| {
            answer
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let location = header("location");
        let expires = header("github-authentication-token-expiration");
        let status = answer.status().as_u16();
        let limited = rate_limited(
            status,
            header("x-ratelimit-remaining").as_deref(),
            header("retry-after").is_some(),
        );
        let body = answer
            .into_body()
            .into_with_config()
            .limit(u64::MAX)
            .reader();
        Ok(Reply {
            status,
            location,
            expires,
            limited,
            body: Box::new(body),
        })
    }
}

/// How many redirects a request follows.
const REDIRECTS: usize = 5;

/// The address a redirect from `from` to `location` leads to: an `https`
/// address, or a path on the same host.
pub fn redirect(from: &str, location: &str) -> Result<String, String> {
    if location.starts_with("https://") {
        return Ok(location.to_owned());
    }
    if location.starts_with('/') && !location.starts_with("//") {
        let host = super::source::host(from).ok_or("a redirect from an unknown host")?;
        return Ok(format!("https://{host}{location}"));
    }
    Err(format!(
        "GitHub sent the download to an unsafe address ({location})"
    ))
}

/// A GET of `url` for `source`, following redirects: each hop gets its own
/// headers, so the token goes to GitHub's API and nowhere else.
pub fn get(
    http: &dyn Http,
    source: &UpdateSource,
    url: &str,
    accept: &str,
) -> Result<Reply, String> {
    let mut url = url.to_owned();
    for _ in 0..=REDIRECTS {
        let reply = http.get(&url, &source.headers(&url, accept))?;
        if !(300..400).contains(&reply.status) {
            return Ok(reply);
        }
        let location = reply
            .location
            .ok_or_else(|| format!("GitHub answered {} without an address", reply.status))?;
        url = redirect(&url, &location)?;
    }
    Err("too many redirects".into())
}

/// The largest answer read whole into memory (the list of releases, a
/// checksum file).
const TEXT_LIMIT: u64 = 8 * 1024 * 1024;

fn read_text(reply: Reply, limit: u64) -> Result<String, String> {
    let mut text = String::new();
    reply
        .body
        .take(limit)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

/// The repository's releases; tells the source how GitHub answered.
pub fn releases(http: &dyn Http, source: &UpdateSource) -> Result<Vec<Release>, String> {
    let reply = get(
        http,
        source,
        &source.releases_url(),
        "application/vnd.github+json",
    );
    let reply = match reply {
        Ok(reply) => reply,
        Err(e) => {
            source.tell(&Access::Failed(e.clone()));
            return Err(e);
        }
    };
    let access = access_of(&reply);
    source.tell(&access);
    if !matches!(access, Access::Works { .. }) {
        return Err(format!("GitHub answered {}", reply.status));
    }
    parse_releases(&read_text(reply, TEXT_LIMIT)?)
}

/// How GitHub answers `source`'s request for the releases (a token's test).
pub fn probe(http: &dyn Http, source: &UpdateSource) -> Access {
    match get(
        http,
        source,
        &source.releases_url(),
        "application/vnd.github+json",
    ) {
        Ok(reply) => access_of(&reply),
        Err(e) => Access::Failed(e),
    }
}

/// The releases in GitHub's list, drafts left out.
pub fn parse_releases(json: &str) -> Result<Vec<Release>, String> {
    #[derive(serde::Deserialize)]
    struct ApiAsset {
        id: u64,
        name: String,
        #[serde(default)]
        size: u64,
    }
    #[derive(serde::Deserialize)]
    struct ApiRelease {
        tag_name: String,
        #[serde(default)]
        html_url: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        assets: Vec<ApiAsset>,
    }
    let list: Vec<ApiRelease> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .filter(|r| !r.draft)
        .map(|r| Release {
            tag: r.tag_name,
            page: r.html_url,
            assets: r
                .assets
                .into_iter()
                .map(|a| Asset {
                    id: a.id,
                    name: a.name,
                    size: a.size,
                })
                .collect(),
        })
        .collect())
}

/// The bytes of `asset`, a GET to GitHub's API sent on to the file.
fn asset_reply(http: &dyn Http, source: &UpdateSource, asset: &Asset) -> Result<Reply, String> {
    let reply = get(
        http,
        source,
        &source.asset_url(asset.id),
        "application/octet-stream",
    )?;
    match access_of(&reply) {
        _ if reply.status == 200 => Ok(reply),
        Access::Failed(calm) => Err(calm),
        _ => {
            log::info!("update: {} answered {}", asset.name, reply.status);
            Err(crate::i18n::tr(
                "GitHub refused the download: open the release's page and download it from there.",
            )
            .to_owned())
        }
    }
}

/// A small text asset (a checksum file).
pub fn fetch_text(http: &dyn Http, source: &UpdateSource, asset: &Asset) -> Result<String, String> {
    read_text(asset_reply(http, source, asset)?, 4096)
}

/// Downloads `asset` to `to`, `done(bytes)` as it goes; its SHA-256. Stops
/// when `cancel` is set, or past the size the release gave.
pub fn download(
    http: &dyn Http,
    source: &UpdateSource,
    asset: &Asset,
    to: &Path,
    cancel: &AtomicBool,
    done: &dyn Fn(u64),
) -> Result<[u8; 32], String> {
    let mut body = asset_reply(http, source, asset)?.body;
    let mut file = File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    let mut total = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::tr("Cancelled.").to_owned());
        }
        let n = body.read(&mut buf).map_err(|e| {
            log::info!("update: the download of {}: {e}", asset.name);
            crate::i18n::tr(BROKE_OFF).to_owned()
        })?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > asset.size {
            return Err(format!("{} is larger than its release says", asset.name));
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done(total);
    }
    if total != asset.size {
        log::info!("update: the download of {} stopped early", asset.name);
        return Err(crate::i18n::tr(BROKE_OFF).to_owned());
    }
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(hash.finalize().into())
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A request: its address and headers.
    type Sent = (String, Vec<(String, String)>);

    /// Answers from a table; keeps every request it was sent.
    #[derive(Default)]
    pub struct Fake {
        pub answers: HashMap<String, (u16, Option<String>, Vec<u8>)>,
        pub sent: Mutex<Vec<Sent>>,
    }

    impl Fake {
        pub fn answer(mut self, url: &str, status: u16, body: &[u8]) -> Self {
            self.answers
                .insert(url.to_owned(), (status, None, body.to_vec()));
            self
        }

        pub fn redirect(mut self, url: &str, to: &str) -> Self {
            self.answers
                .insert(url.to_owned(), (302, Some(to.to_owned()), Vec::new()));
            self
        }

        pub fn token_sent_to(&self) -> Vec<String> {
            let sent = self.sent.lock().unwrap();
            sent.iter()
                .filter(|(_, h)| h.iter().any(|(k, _)| k == "Authorization"))
                .map(|(u, _)| u.clone())
                .collect()
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Reply, String> {
            self.sent
                .lock()
                .unwrap()
                .push((url.to_owned(), headers.to_vec()));
            let (status, location, body) = self.answers.get(url).cloned().ok_or("offline")?;
            Ok(Reply {
                status,
                location,
                expires: Some("2027-01-31 10:00:00 UTC".into()),
                limited: false,
                body: Box::new(Cursor::new(body)),
            })
        }
    }

    const LIST: &str = r#"[
        {"tag_name": "v0.0.3", "html_url": "https://github.com/o/r/releases/tag/v0.0.3", "draft": true, "assets": []},
        {"tag_name": "v0.0.2", "html_url": "https://github.com/o/r/releases/tag/v0.0.2",
         "assets": [{"id": 11, "name": "R_0.0.2_apple_universal.dmg", "size": 5, "url": "x"}]},
        {"tag_name": "mod-0.0.1", "prerelease": false}
    ]"#;

    #[test]
    fn the_list_keeps_published_releases_and_their_files() {
        let list = parse_releases(LIST).unwrap();
        assert_eq!(list.len(), 2, "the draft is left out");
        assert_eq!(list[0].tag, "v0.0.2");
        assert_eq!(list[0].page, "https://github.com/o/r/releases/tag/v0.0.2");
        assert_eq!(list[0].assets[0].id, 11);
        assert_eq!(list[0].assets[0].size, 5);
        assert_eq!(list[1].assets.len(), 0);
        assert!(parse_releases("{}").is_err());
    }

    #[test]
    fn the_owner_of_the_token_hears_how_github_answered() {
        let source = UpdateSource::new("o/r", "R", "R").with_token("t");
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = heard.clone();
        let source = source.on_answer(Arc::new(move |a: &Access| {
            log.lock().unwrap().push(a.clone());
        }));
        let ok = Fake::default().answer(&source.releases_url(), 200, LIST.as_bytes());
        assert_eq!(releases(&ok, &source).unwrap().len(), 2);
        let refused = Fake::default().answer(&source.releases_url(), 401, b"{}");
        assert!(releases(&refused, &source).is_err());
        assert!(releases(&Fake::default(), &source).is_err());
        let heard = heard.lock().unwrap();
        assert_eq!(
            heard[0],
            Access::Works {
                expires: Some("2027-01-31 10:00:00 UTC".into())
            }
        );
        assert_eq!(heard[1], Access::Refused);
        assert_eq!(heard[2], Access::Failed("offline".into()));
    }

    #[test]
    fn a_download_follows_githubs_redirect_without_the_token() {
        let source = UpdateSource::new("o/r", "R", "R").with_token("t");
        let asset = Asset {
            id: 11,
            name: "R.dmg".into(),
            size: 5,
        };
        let api = source.asset_url(11);
        let fake = Fake::default()
            .redirect(&api, "https://objects.githubusercontent.com/f?sig=1")
            .answer(
                "https://objects.githubusercontent.com/f?sig=1",
                200,
                b"hello",
            );
        let dir = std::env::temp_dir().join(format!("fades-update-net-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("R.dmg");
        let seen = Mutex::new(0);
        let cancel = AtomicBool::new(false);
        let digest = download(&fake, &source, &asset, &to, &cancel, &|n| {
            *seen.lock().unwrap() = n;
        })
        .unwrap();
        assert_eq!(digest, <[u8; 32]>::from(Sha256::digest(b"hello")));
        assert_eq!(std::fs::read(&to).unwrap(), b"hello");
        assert_eq!(*seen.lock().unwrap(), 5);
        assert_eq!(fake.token_sent_to(), std::slice::from_ref(&api));
        let short = Asset {
            size: 4,
            ..asset.clone()
        };
        assert!(download(&fake, &source, &short, &to, &cancel, &|_| {}).is_err());
        let long = Asset {
            size: 6,
            ..asset.clone()
        };
        assert!(download(&fake, &source, &long, &to, &cancel, &|_| {}).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(download(&fake, &source, &asset, &to, &cancel, &|_| {}).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn redirects_go_to_https_only_and_end() {
        let from = "https://api.github.com/repos/o/r/releases/assets/1";
        assert_eq!(
            redirect(from, "/repos/o/r/x").unwrap(),
            "https://api.github.com/repos/o/r/x"
        );
        assert!(redirect(from, "http://example.com/f").is_err());
        assert!(redirect(from, "//example.com/f").is_err());
        assert!(redirect(from, "f").is_err());
        let source = UpdateSource::app();
        let looping = Fake::default().redirect("https://api.github.com/a", "/a");
        assert!(get(&looping, &source, "https://api.github.com/a", "*/*").is_err());
    }
}
