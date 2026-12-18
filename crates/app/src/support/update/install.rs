//! After the user's click: this system's installer and its checksum are
//! downloaded, checked, readied by the system's own steps ([`super::mac`],
//! [`super::windows`]), and run once the app has quit ([`finish`]). Nothing
//! is downloaded before the click.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use super::asset::{self, Platform};
use super::net::{self, Http, Network};
use super::source::UpdateSource;
use super::{Found, Release, mac, windows};
use crate::i18n::tr;

/// Whether this copy installs its updates itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installs {
    Yes,
    /// It could, but not this copy: why (to translate).
    No(&'static str),
    /// Not on this system: the notice links to the release.
    Link,
}

/// Whether the running copy can install its updates.
pub fn installs() -> Installs {
    let result = match Platform::current() {
        Some(Platform::Mac) => mac::eligibility().map(drop),
        Some(Platform::Windows) => windows::eligibility(),
        _ => return Installs::Link,
    };
    result.map_or_else(Installs::No, |()| Installs::Yes)
}

/// Where an update is downloaded and readied.
pub fn work_dir() -> PathBuf {
    super::super::folder("Updates")
}

/// What the macOS helper wrote: kept until the next update starts, so the
/// copy it started can still be asked what happened.
pub(super) const SWAP_LOG: &str = "swap.log";

/// Removes what an earlier update left (its download, the old copy kept
/// when the Trash could not take it); once per run.
pub fn clean() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    clear(&work_dir());
}

/// Empties `dir` but for the helper's log.
fn clear(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if entry.file_name() == SWAP_LOG {
            continue;
        }
        let path = entry.path();
        let removed = if entry.file_type().is_ok_and(|t| t.is_dir()) {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if let Err(e) = removed {
            log::info!("update: cannot remove {}: {e}", path.display());
        }
    }
}

/// What runs once the app has quit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    Mac(mac::Swap),
    Windows(windows::Run),
}

/// An update downloaded and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub plan: Plan,
    /// The file of the add-on that updates with it.
    pub addon: Option<PathBuf>,
}

/// Where an install stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Bytes downloaded of the installer's size.
    Downloading { done: u64, total: u64 },
    /// Downloaded and checked; readied for after the quit.
    Preparing,
}

#[derive(Debug, Default)]
struct Shared {
    done: AtomicU64,
    total: AtomicU64,
    preparing: AtomicBool,
    cancel: AtomicBool,
}

/// An install under way.
#[derive(Debug)]
pub struct Install {
    shared: Arc<Shared>,
    answer: Receiver<Result<Ready, String>>,
}

impl Install {
    /// Downloads, checks and readies `found`, in the background.
    pub fn start(found: &Found) -> Self {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel();
        let (found, work) = (found.clone(), shared.clone());
        std::thread::spawn(move || {
            let result = run(&Network::default(), &found, &work_dir(), &work);
            tx.send(result).ok();
        });
        Self { shared, answer: rx }
    }

    pub fn stage(&self) -> Stage {
        if self.shared.preparing.load(Ordering::Relaxed) {
            Stage::Preparing
        } else {
            Stage::Downloading {
                done: self.shared.done.load(Ordering::Relaxed),
                total: self.shared.total.load(Ordering::Relaxed),
            }
        }
    }

    /// The outcome, once there is one.
    pub fn poll(&self) -> Option<Result<Ready, String>> {
        match self.answer.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(tr("The update stopped.").to_owned())),
        }
    }

    /// Stops the download (what is downloaded is removed).
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

/// Readies `found` in `dir`; on failure nothing is left there.
fn run(http: &dyn Http, found: &Found, dir: &Path, shared: &Shared) -> Result<Ready, String> {
    let result = ready(http, found, dir, shared);
    if let Err(e) = &result {
        log::warn!("update: {e}");
        let _ = std::fs::remove_dir_all(dir);
    }
    result
}

fn ready(http: &dyn Http, found: &Found, dir: &Path, shared: &Shared) -> Result<Ready, String> {
    let platform = Platform::current()
        .filter(|p| p.installs())
        .ok_or_else(|| tr("Updates install themselves on macOS and Windows only.").to_owned())?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // The small file first: without it the app does not update either.
    let addon = found
        .addon
        .as_ref()
        .map(|(source, release)| fetch_addon(http, source, release, dir, shared))
        .transpose()?;
    let file = fetch_checked(http, &found.source, &found.release, platform, dir, shared)?;
    shared.preparing.store(true, Ordering::Relaxed);
    let plan = match platform {
        Platform::Mac => mac::prepare(&file, dir).map(Plan::Mac),
        Platform::Windows => windows::prepare(&file).map(Plan::Windows),
        Platform::Linux => {
            Err(tr("Updates install themselves on macOS and Windows only.").to_owned())
        }
    }?;
    Ok(Ready { plan, addon })
}

/// Downloads the add-on's file of `release` like [`fetch_checked`]; its path.
fn fetch_addon(
    http: &dyn Http,
    source: &UpdateSource,
    release: &Release,
    dir: &Path,
    shared: &Shared,
) -> Result<PathBuf, String> {
    let name = asset::addon_name(&source.asset_prefix, release.version());
    fetch_named(http, source, release, &name, dir, shared)
}

/// The file for the app's `version` of the add-on whose files come from `source`, downloaded
/// and checked: its name and bytes. `None`: it has none.
pub fn addon_for(
    source: &UpdateSource,
    version: &str,
) -> Result<Option<(String, Vec<u8>)>, String> {
    // A folder of its own: the updates' folder is emptied while this runs.
    let dir = super::super::folder("Add-on files").join(&source.asset_prefix);
    let found = find_addon(&Network::default(), source, version, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    found
}

fn find_addon(
    http: &dyn Http,
    source: &UpdateSource,
    version: &str,
    dir: &Path,
) -> Result<Option<(String, Vec<u8>)>, String> {
    let name = asset::addon_name(&source.asset_prefix, version);
    let releases = net::releases(http, source)?;
    let Some(release) = releases
        .iter()
        .find(|r| r.version() == version && asset::pick(&r.assets, &name).is_some())
    else {
        return Ok(None);
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = fetch_addon(http, source, release, dir, &Shared::default())?;
    let bytes = std::fs::read(&file).map_err(|e| format!("{name}: {e}"))?;
    Ok(Some((name, bytes)))
}

/// Downloads `release`'s installer for `platform` into `dir` and checks it
/// against the SHA-256 published next to it; its path.
fn fetch_checked(
    http: &dyn Http,
    source: &UpdateSource,
    release: &Release,
    platform: Platform,
    dir: &Path,
    shared: &Shared,
) -> Result<PathBuf, String> {
    let name = asset::installer_name(&source.asset_prefix, release.version(), platform);
    fetch_named(http, source, release, &name, dir, shared)
}

/// Downloads `release`'s file `name` into `dir` and checks it.
fn fetch_named(
    http: &dyn Http,
    source: &UpdateSource,
    release: &Release,
    name: &str,
    dir: &Path,
    shared: &Shared,
) -> Result<PathBuf, String> {
    let (installer, sums) = asset::pick(&release.assets, name)
        .ok_or_else(|| tr("This release has no installer for this system yet.").to_owned())?;
    let expected = asset::parse_sha256(&net::fetch_text(http, source, sums)?, name)?;
    shared.total.store(installer.size, Ordering::Relaxed);
    let file = dir.join(name);
    let done = |n| shared.done.store(n, Ordering::Relaxed);
    let got = net::download(http, source, installer, &file, &shared.cancel, &done);
    let got = got.inspect_err(|_| {
        let _ = std::fs::remove_file(&file);
    })?;
    if got != expected {
        let _ = std::fs::remove_file(&file);
        return Err(tr(
            "The download does not match its published checksum: nothing was installed.",
        )
        .to_owned());
    }
    Ok(file)
}

/// An update whose plan leads nowhere, for the tests of what happens around one.
#[cfg(test)]
pub fn stand_in() -> Ready {
    let plan = Plan::Mac(mac::Swap {
        script: "/nowhere/update.sh".into(),
        pid: 0,
        app: "/nowhere/Fades.app".into(),
        places: mac::Places {
            update: "/nowhere/update".into(),
            aside: "/nowhere/aside".into(),
            trash: "/nowhere/trash".into(),
            keep: "/nowhere/keep".into(),
        },
        log: "/nowhere/log".into(),
    });
    Ready { plan, addon: None }
}

/// The plan to run once the app has quit.
static ARMED: Mutex<Option<Plan>> = Mutex::new(None);

/// Runs `plan` when the app has quit ([`finish`]).
pub fn arm(plan: Plan) {
    if let Ok(mut armed) = ARMED.lock() {
        *armed = Some(plan);
    }
}

/// The app has quit: starts the armed plan, if any, which waits for this
/// process to end.
pub fn finish() {
    let Some(plan) = ARMED.lock().ok().and_then(|mut a| a.take()) else {
        return;
    };
    let started = match &plan {
        Plan::Mac(swap) => mac::spawn(swap),
        Plan::Windows(run) => windows::spawn(run),
    };
    match started {
        Ok(()) => log::info!("update: installs after the quit ({plan:?})"),
        Err(e) => log::warn!("update: cannot start the install: {e}"),
    }
}

#[cfg(test)]
#[path = "e2e_tests.rs"]
mod e2e;

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use sha2::{Digest, Sha256};

    use super::super::Asset;
    use super::super::net::tests::Fake;
    use super::*;

    fn release(size: u64) -> Release {
        let asset = |id, name: &str, size| Asset {
            id,
            name: name.into(),
            size,
        };
        Release {
            tag: "v0.0.2".into(),
            page: String::new(),
            assets: vec![
                asset(1, "R_0.0.2_apple_universal.dmg", size),
                asset(2, "R_0.0.2_apple_universal.dmg.sha256", 100),
            ],
        }
    }

    fn sums(of: &[u8]) -> Vec<u8> {
        let hex = Sha256::digest(of).iter().fold(String::new(), |mut hex, b| {
            write!(hex, "{b:02x}").unwrap();
            hex
        });
        format!("{hex}  R_0.0.2_apple_universal.dmg\n").into_bytes()
    }

    #[test]
    fn only_a_download_matching_its_checksum_is_kept() {
        let source = UpdateSource::new("o/r", "R", "R").with_token("t");
        let dir = std::env::temp_dir().join(format!("fades-update-fetch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = |body: &[u8], listed: &[u8]| {
            Fake::default()
                .answer(&source.asset_url(1), 200, body)
                .answer(&source.asset_url(2), 200, &sums(listed))
        };
        let shared = Shared::default();
        let good = fake(b"image", b"image");
        let file =
            fetch_checked(&good, &source, &release(5), Platform::Mac, &dir, &shared).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"image");
        assert_eq!(shared.total.load(Ordering::Relaxed), 5);
        assert_eq!(shared.done.load(Ordering::Relaxed), 5);
        std::fs::remove_file(&file).unwrap();

        let bad = fake(b"imagf", b"image");
        let refused = fetch_checked(&bad, &source, &release(5), Platform::Mac, &dir, &shared);
        assert!(refused.unwrap_err().contains("checksum"));
        assert!(!file.exists(), "a download that does not match is removed");

        let none = fetch_checked(
            &good,
            &source,
            &release(5),
            Platform::Windows,
            &dir,
            &shared,
        );
        assert!(none.is_err(), "no installer for that system");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_addons_file_that_does_not_match_its_checksum_stops_the_update() {
        let source = UpdateSource::new("o/a", "Extra", "Extra");
        let name = asset::addon_name("Extra", "0.0.2");
        let asset = |id, name: String| Asset { id, name, size: 5 };
        let release = Release {
            tag: "v0.0.2".into(),
            page: String::new(),
            assets: vec![asset(1, name.clone()), asset(2, format!("{name}.sha256"))],
        };
        let listed = format!("{}  {name}\n", fades_library::backup::sha256_hex(b"addon"));
        let dir = tempfile::tempdir().unwrap();
        let fetch = |body: &[u8]| {
            let http = Fake::default()
                .answer(&source.asset_url(1), 200, body)
                .answer(&source.asset_url(2), 200, listed.as_bytes());
            fetch_addon(&http, &source, &release, dir.path(), &Shared::default())
        };
        assert!(fetch(b"other").unwrap_err().contains("checksum"));
        assert!(!dir.path().join(&name).exists());
        assert_eq!(fetch(b"addon").unwrap(), dir.path().join(&name));
    }

    #[test]
    fn the_addons_file_for_this_very_version_is_found() {
        let source = UpdateSource::new("o/a", "Extra", "").with_token("tok");
        let name = asset::addon_name("Extra", "0.0.2");
        let newer = asset::addon_name("Extra", "0.0.3");
        let files = |id: u64, name: &str| {
            serde_json::json!([
                {"id": id, "name": name, "size": 5},
                {"id": id + 1, "name": format!("{name}.sha256"), "size": 5},
            ])
        };
        let releases = serde_json::json!([
            {"tag_name": "v0.0.3", "html_url": "", "assets": files(3, &newer)},
            {"tag_name": "v0.0.2", "html_url": "", "assets": files(1, &name)},
        ]);
        let listed = format!("{}  {name}\n", fades_library::backup::sha256_hex(b"addon"));
        let http = Fake::default()
            .answer(&source.releases_url(), 200, releases.to_string().as_bytes())
            .answer(&source.asset_url(1), 200, b"addon")
            .answer(&source.asset_url(2), 200, listed.as_bytes());
        let dir = tempfile::tempdir().unwrap();
        let find = |version| find_addon(&http, &source, version, dir.path()).unwrap();
        let found = find("0.0.2");
        assert_eq!(found, Some((name, b"addon".to_vec())));
        assert_eq!(find("0.0.4"), None);
    }
}
