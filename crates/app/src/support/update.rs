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

/// Those of the app's `releases` the add-on of `addon` has a file for in `theirs`.
fn with_addon(releases: Vec<Release>, addon: &UpdateSource, theirs: &[Release]) -> Vec<Release> {
    releases
        .into_iter()
        .filter(|r| addon_release(r, addon, theirs).is_some())
        .collect()
}

/// The one of `theirs` with the add-on's file for the app's `release`.
fn addon_release<'a>(
    release: &Release,
    addon: &UpdateSource,
    theirs: &'a [Release],
) -> Option<&'a Release> {
    let name = asset::addon_name(&addon.asset_prefix, release.version());
    theirs
        .iter()
        .find(|r| r.tag == release.tag && asset::pick(&r.assets, &name).is_some())
}

/// The newest release above this version from `updates`.
fn look(http: &dyn net::Http, updates: Updates, current: &str) -> Result<Option<Found>, String> {
    let (source, addon) = match updates {
        Updates::App => (UpdateSource::app(), None),
        Updates::From(source) => (source, None),
        Updates::AppWith(addon) => (UpdateSource::app(), Some(addon)),
        Updates::Off => return Ok(None),
    };
    let releases = net::releases(http, &source)?;
    let (releases, addon) = match addon {
        None => (releases, None),
        Some(addon) => {
            let theirs = net::releases(http, &addon)?;
            (with_addon(releases, &addon, &theirs), Some((addon, theirs)))
        }
    };
    Ok(newest_release(releases, current).map(|release| Found {
        addon: addon.and_then(|(source, theirs)| {
            let release = addon_release(&release, &source, &theirs)?.clone();
            Some((source, release))
        }),
        release,
        source,
        installs: install::installs(),
    }))
}

pub fn shows(release: &Release, dismissed: Option<&str>) -> bool {
    dismissed != Some(release.version())
}

/// A newer release, where it comes from, and whether this copy installs it.
#[derive(Debug, Clone)]
pub struct Found {
    pub release: Release,
    pub source: UpdateSource,
    /// The add-on that updates with it: where from, and its release.
    pub addon: Option<(UpdateSource, Release)>,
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
        let updates = updates();
        if matches!(updates, Updates::Off) {
            return Self::none();
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            install::clean();
            let found = look(&net::Network::default(), updates, super::version())
                .inspect_err(|e| log::info!("new-version check: {e}"))
                .unwrap_or_default();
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

    /// GitHub's list of releases: each a tag and its files.
    fn list(releases: &[(&str, &[String])]) -> Vec<u8> {
        let releases: Vec<_> = releases
            .iter()
            .map(|(tag, files)| {
                let assets: Vec<_> = files
                    .iter()
                    .flat_map(|f| [f.clone(), format!("{f}.sha256")])
                    .enumerate()
                    .map(|(id, name)| serde_json::json!({"id": id, "name": name, "size": 1}))
                    .collect();
                serde_json::json!({"tag_name": tag, "html_url": "", "assets": assets})
            })
            .collect();
        serde_json::to_vec(&releases).unwrap()
    }

    #[test]
    fn with_an_addon_only_a_version_it_has_a_file_for_is_offered() {
        let addon = UpdateSource::new("o/a", "Extra", "Extra").with_token("tok");
        let app = UpdateSource::app().releases_url();
        let ours = list(&[("v0.0.4", &[]), ("v0.0.3", &[]), ("v0.0.2", &[])]);
        let file = |v| vec![asset::addon_name("Extra", v)];
        let (two, three) = (file("0.0.2"), file("0.0.3"));
        let theirs = list(&[("v0.0.4", &[]), ("v0.0.3", &three), ("v0.0.2", &two)]);
        let http = net::tests::Fake::default().answer(&app, 200, &ours).answer(
            &addon.releases_url(),
            200,
            &theirs,
        );

        let with = |source: &UpdateSource| Updates::AppWith(source.clone());
        let found = look(&http, with(&addon), "0.0.1").unwrap().unwrap();
        assert_eq!(found.release.tag, "v0.0.3", "0.0.4 has no file yet");
        assert_eq!(found.source.product, "Fades");
        let (from, release) = found.addon.unwrap();
        assert_eq!(
            (from.repo.as_str(), release.tag.as_str()),
            ("o/a", "v0.0.3")
        );
        assert_eq!(http.token_sent_to(), [addon.releases_url()]);
        assert!(look(&http, with(&addon), "0.0.3").unwrap().is_none());

        let alone = look(&http, Updates::App, "0.0.1").unwrap().unwrap();
        assert_eq!(alone.release.tag, "v0.0.4");
        assert!(alone.addon.is_none());

        // The add-on's releases cannot be read: the app stays as it is.
        let cut_off = net::tests::Fake::default().answer(&app, 200, &ours);
        assert!(look(&cut_off, with(&addon), "0.0.1").is_err());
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
