//! New versions: at start the app asks its repository's releases (or an
//! edition's, [`Updates`]) and shows the newest in its bar; on the user's
//! click it installs it ([`install`]). Only these requests to GitHub are
//! made; nothing else is sent.

mod asset;
pub mod install;
mod mac;
mod net;
pub mod source;
mod windows;

use std::cmp::Ordering;
use std::sync::mpsc::{self, Receiver};

pub use install::Installs;
pub use source::{Access, Answered, UpdateSource, Updates};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    pre: Option<String>,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, Some(pre.to_owned())),
            Some(_) => return None,
            None => (text, None),
        };
        let mut parts = core.split('.').map(|n| {
            n.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| n.parse::<u64>().ok())
                .flatten()
        });
        let core = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self { core, pre })
    }

    pub fn is_pre_release(&self) -> bool {
        self.pre.is_some()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => split_number(a).cmp(&split_number(b)),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn split_number(suffix: &str) -> (&str, Option<u64>) {
    let digits = suffix.len() - suffix.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (text, number) = suffix.split_at(suffix.len() - digits);
    (text, number.parse().ok())
}

/// A file of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    /// Its page on GitHub, with its notes.
    pub page: String,
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn version(&self) -> &str {
        self.tag.strip_prefix('v').unwrap_or(&self.tag)
    }

    pub fn url(&self) -> &str {
        &self.page
    }
}

/// The tag of the newest version in `tags` above `current`: pre-releases
/// only for a pre-release.
pub fn newest(tags: &[String], current: &str) -> Option<String> {
    let current = Version::parse(current)?;
    tags.iter()
        .filter_map(|tag| Some((Version::parse(tag)?, tag)))
        .filter(|(v, _)| current.is_pre_release() || !v.is_pre_release())
        .max_by(|a, b| a.0.cmp(&b.0))
        .filter(|(v, _)| *v > current)
        .map(|(_, tag)| tag.clone())
}

/// The newest of `releases` above `current` ([`newest`]).
pub fn newest_release(releases: Vec<Release>, current: &str) -> Option<Release> {
    let tags: Vec<String> = releases.iter().map(|r| r.tag.clone()).collect();
    let tag = newest(&tags, current)?;
    releases.into_iter().find(|r| r.tag == tag)
}

pub fn shows(release: &Release, dismissed: Option<&str>) -> bool {
    dismissed != Some(release.version())
}

/// A newer release, where it comes from, and whether this copy installs it.
#[derive(Debug, Clone)]
pub struct Found {
    pub release: Release,
    pub source: UpdateSource,
    pub installs: Installs,
}

#[derive(Debug)]
pub struct Check {
    answer: Option<Receiver<Option<Found>>>,
    pub found: Option<Found>,
}

impl Check {
    /// Looks for a newer release in the background, unless
    /// `FADES_NO_UPDATE_CHECK` is set (local development builds: `updates`
    /// is then not even asked) or the edition has no source now.
    pub fn start(updates: impl FnOnce() -> Updates) -> Self {
        if fades_formats::env::var_os("FADES_NO_UPDATE_CHECK").is_some() {
            return Self::none();
        }
        let source = match updates() {
            Updates::App => UpdateSource::app(),
            Updates::From(source) => source,
            Updates::Off => return Self::none(),
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            install::clean();
            let found = net::releases(&net::Network::default(), &source)
                .inspect_err(|e| log::info!("new-version check: {e}"))
                .ok()
                .and_then(|list| newest_release(list, super::version()))
                .map(|release| Found {
                    release,
                    source,
                    installs: install::installs(),
                });
            tx.send(found).ok();
        });
        Self {
            answer: Some(rx),
            found: None,
        }
    }

    pub fn none() -> Self {
        Self {
            answer: None,
            found: None,
        }
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.answer
            && let Ok(found) = rx.try_recv()
        {
            self.found = found;
            self.answer = None;
        }
    }
}

/// How GitHub answers `source` now: a token's test (one request).
pub fn access(source: &UpdateSource) -> Access {
    net::probe(&net::Network::default(), source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|&t| t.to_owned()).collect()
    }

    #[test]
    fn versions_parse_like_the_tags() {
        assert_eq!(Version::parse("v1.2.3").unwrap().core, [1, 2, 3]);
        assert!(Version::parse("0.1.0-beta2").unwrap().is_pre_release());
        for bad in ["v1.2", "v1.2.3.4", "latest", "v1.2.x", "v1.2.3-", "v+1.2.3"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn pre_releases_come_before_their_release() {
        let v = |t| Version::parse(t).unwrap();
        assert!(v("0.1.0-beta2") < v("0.1.0-beta10"));
        assert!(v("0.1.0-beta10") < v("0.1.0"));
        assert!(v("0.1.0") < v("0.1.1-beta1"));
        assert!(v("0.1.0-alpha3") < v("0.1.0-beta1"));
    }

    #[test]
    fn betas_hear_of_betas_and_releases_only_of_releases() {
        let all = tags(&["v0.1.0-beta2", "v0.1.0-beta3", "v0.0.9", "nightly"]);
        assert_eq!(newest(&all, "0.1.0-beta2").unwrap(), "v0.1.0-beta3");
        assert_eq!(newest(&all, "0.1.0-beta3"), None);
        assert_eq!(newest(&all, "0.0.8").unwrap(), "v0.0.9");
        assert_eq!(newest(&all, "0.0.9"), None);
        let with_release = tags(&["v0.1.0-beta3", "v0.1.0"]);
        assert_eq!(newest(&with_release, "0.1.0-beta2").unwrap(), "v0.1.0");
    }

    #[test]
    fn the_newest_release_keeps_its_files() {
        let release = |tag: &str| Release {
            tag: tag.into(),
            page: format!("p/{tag}"),
            assets: vec![Asset {
                id: 1,
                name: tag.into(),
                size: 1,
            }],
        };
        let list = vec![release("v0.0.2"), release("v0.0.3"), release("mod-0.0.1")];
        let newest = newest_release(list.clone(), "0.0.1").unwrap();
        assert_eq!(newest.page, "p/v0.0.3");
        assert_eq!(newest.assets[0].name, "v0.0.3");
        assert_eq!(newest_release(list, "0.0.3"), None);
    }

    #[test]
    fn a_dismissed_version_stays_quiet_until_the_next() {
        let r = Release {
            tag: "v0.1.0-beta3".into(),
            page: "https://github.com/w0ts/Fades/releases/tag/v0.1.0-beta3".into(),
            assets: Vec::new(),
        };
        assert_eq!(r.version(), "0.1.0-beta3");
        assert_eq!(
            r.url(),
            "https://github.com/w0ts/Fades/releases/tag/v0.1.0-beta3"
        );
        assert!(shows(&r, None));
        assert!(!shows(&r, Some("0.1.0-beta3")));
        assert!(shows(&r, Some("0.1.0-beta2")));
    }
}
