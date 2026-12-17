//! Fades Share, the app's side: send and accept between people on the same
//! network. A person sends a playlist (with its audio) or a mapping table
//! from where it is; the other device, while Receive is on, is asked and
//! takes it only after Accept. This module holds the switch and what runs
//! while it is on (`host`, `hasher`), the worker that takes what was
//! accepted (`tablet`), what is kept between runs (`store`), and the rules
//! that need no network (`rules`). The screen is the Fades Share page
//! (`prefs/wifi.rs`) and the popups (`app/wifi_popups.rs`). The protocol and
//! the tables are the `fades-wifisync` crate and `fades_library::remote`.
//! This person's own devices sync through Fades Sync (`crate::sync_host`).
//!
//! Nothing listens on the network unless Receive is on or an offer made here
//! is open. Nothing here runs on the audio thread, and the worker threads
//! never share the app's library: each has a connection of its own, so the
//! screen is never held up.

use std::cell::RefCell;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fades_library::Library;
use fades_wifisync::{Fingerprint, Inbox, Outgoing};
use serde::{Deserialize, Serialize};

pub(crate) mod audio;
mod fetch;
mod hasher;
mod host;
pub(crate) mod keep;
pub(crate) mod portable;
pub(crate) mod qr;
pub(crate) mod receive;
pub(crate) mod request;
pub(crate) mod rules;
pub(crate) mod send;
pub(crate) mod space;
pub(crate) mod store;
mod tablet;
pub(crate) mod things;
pub(crate) mod timer;
mod transport;

pub(crate) use receive::ReceiveView;
pub(crate) use tablet::Phase;

use crate::i18n::tr;

use store::Store;

/// The screen's handle: the app and Preferences share one manager, on the
/// screen's thread.
pub(crate) type Handle = Rc<RefCell<WifiSync>>;

/// What Fades Share keeps in the settings file: the name this device goes
/// by and the Receive timer. Everything secret is in `wifi-sync.json`
/// (`store`). (The fields of the earlier own-device sync, `enabled` and
/// `sync_*`, are gone: Fades Sync has settings of its own, and a file that
/// still has them reads as before, the rest of it kept. So does one with
/// `burn_identity`: identities are no longer written into the files.)
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WifiSyncSettings {
    /// The name other devices see; empty means the computer's own. Fades
    /// Sync shows it to this person's other devices too.
    pub name: String,
    /// Receive from other people (send and accept) is on until this time
    /// (seconds since the epoch); 0 is off. It is stored as an absolute time
    /// so that closing the app never extends it, and it is never longer than
    /// the longest choice of `timer::CHOICES`, whatever the file says.
    pub receive_until: u64,
    /// The hours the next time Receive is turned on lasts: 1 or 12.
    pub receive_hours: u8,
}

/// Where the library is: the app's file (each worker opens a connection of
/// its own), or one handed in (tests, which use an in-memory library).
#[derive(Clone)]
pub(crate) enum LibrarySource {
    File(PathBuf),
    Shared(Arc<Mutex<Library>>),
}

impl std::fmt::Debug for LibrarySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(path) => write!(f, "File({})", path.display()),
            Self::Shared(_) => f.write_str("Shared(..)"),
        }
    }
}

/// How the manager is wired to the world. The app's is [`Config::system`];
/// tests build their own, with loopback, no Bonjour and no real files.
#[derive(Debug, Clone)]
pub(crate) struct Config {
    /// The file the identity and pins are kept in; `None` keeps nothing.
    pub store: Option<PathBuf>,
    pub library: LibrarySource,
    pub bind: SocketAddr,
    /// Announce this device as a receiver, and look for receivers, with Bonjour.
    pub bonjour: bool,
    /// The name used when the settings give none.
    pub device_name: String,
    pub timing: hasher::Timing,
    pub ios: bool,
    /// The staging folder audio brought over is received into (a folder
    /// of its own for each sender inside it) before it is placed in
    /// `received`; `None`: nowhere to keep it.
    pub audio_dir: Option<PathBuf>,
    /// How much room the volume of a folder has, when the platform can say.
    pub free_space: fn(&std::path::Path) -> Option<u64>,
}

impl Config {
    pub fn system() -> Self {
        Self {
            store: Some(store::path()),
            library: LibrarySource::File(crate::browser::library_path()),
            bind: SocketAddr::from(([0, 0, 0, 0], 0)),
            bonjour: true,
            device_name: system_name(),
            timing: hasher::Timing::USER,
            ios: cfg!(target_os = "ios"),
            audio_dir: Some(
                crate::prefs::settings_path()
                    .with_file_name("fades-share")
                    .join("incoming"),
            ),
            free_space: space::free_bytes,
        }
    }
}

impl Config {
    /// For tests and tools that must not touch this machine: loopback only,
    /// no Bonjour, nothing kept on disk, and a library of its own (empty,
    /// in memory) in place of the user's.
    pub fn offline() -> Self {
        let library = Library::open_in_memory().map_or_else(
            |_| LibrarySource::File(std::env::temp_dir().join("fades-no-library")),
            |l| LibrarySource::Shared(Arc::new(Mutex::new(l))),
        );
        Self {
            store: None,
            library,
            bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            bonjour: false,
            device_name: "Test device".to_owned(),
            timing: hasher::Timing {
                between_files: std::time::Duration::from_millis(1),
                paused: std::time::Duration::from_millis(5),
                idle: std::time::Duration::from_millis(20),
                retry: std::time::Duration::from_millis(20),
            },
            ios: false,
            audio_dir: None,
            free_space: |_| None,
        }
    }
}

/// The name the person gave this iPhone or iPad (the network host name
/// without its `.local`), or a plain one when the system gives none.
#[cfg(target_os = "ios")]
fn ios_name() -> String {
    let host = objc2_foundation::NSProcessInfo::processInfo()
        .hostName()
        .to_string();
    let name = host.trim_end_matches(".local").replace('-', " ");
    if name.trim().is_empty() {
        "iPhone or iPad".to_owned()
    } else {
        name.trim().to_owned()
    }
}

#[cfg(not(target_os = "ios"))]
fn ios_name() -> String {
    "iPhone or iPad".to_owned()
}

/// The computer's own name, for the first run.
pub(crate) fn system_name() -> String {
    if cfg!(target_os = "ios") {
        return ios_name();
    }
    let named = if cfg!(target_os = "macos") {
        std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
    } else {
        std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .ok()
    };
    named
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Fades computer".to_owned())
}

/// One person who sent this device something, as the screen lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComputerView {
    pub fingerprint: Fingerprint,
    pub name: String,
}

/// Everything the Preferences section draws, taken at once.
#[derive(Debug, Clone)]
pub(crate) struct View {
    /// Why the listener did not start.
    pub error: Option<String>,
    pub busy: bool,
    /// The people with playlists received, and what of them is kept.
    pub keep: Vec<keep::Computer>,
    /// People who sent this device something (what they sent is under RECEIVED).
    pub givers: Vec<ComputerView>,
    /// Receive from other people: the timer, what waits, who is blocked.
    pub receive: ReceiveView,
    /// The tracks being brought over, file by file: while a transfer runs,
    /// and after it while some failed (else empty).
    pub transfers: crate::transfer_list::TransferList,
}

/// What a tick tells the app.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// A pull finished: the library's "Computer" sources have new rows.
    pub pulled: bool,
    /// An audio transfer ended: tracks may have joined the library.
    pub audio_added: bool,
    /// Computers forgotten: their rows are to be dropped (device ids).
    pub forgotten: Vec<String>,
    /// The Receive timer ran out: the switch is turned off, and the person told.
    pub receive_expired: Option<String>,
    /// The library's lists changed (an offer was noted in "Sent").
    pub lists_changed: bool,
}

/// What failed to start.
#[derive(Debug, Default)]
struct Failed {
    /// Starting the host failed: not tried again until the switch is turned off.
    start: bool,
    /// The identity worker could not start.
    hasher: bool,
}

#[derive(Debug)]
pub(crate) struct WifiSync {
    config: Config,
    store: Store,
    /// True while a deck plays: a full sync is refused.
    playing: Arc<AtomicBool>,
    /// The background's pace (the browser's): what was shared and the
    /// identities go one track at a time while sound plays.
    pace: crate::background_pace::Pace,
    host: Option<host::Host>,
    /// The listener given up last, while it stops.
    stopping: Option<std::thread::JoinHandle<()>>,
    hasher: Option<hasher::Hasher>,
    tablet: tablet::Tablet,
    /// The name the running host was started under.
    running_name: String,
    /// What could not start, and is not tried again until it is not wanted.
    failed: Failed,
    /// How many tracks were identified at the last re-read of the list, and when.
    identified_seen: usize,
    refreshed: Option<Instant>,
    error: Option<String>,
    /// What the file held when it was last written, to see a change.
    saved: String,
    /// Fades Sync has a device to sync with: every track needs its identity.
    identify: bool,
    /// Send and accept: the offers made here, the offers that came in, the
    /// popup of "Send to…", and the accepted offer being taken.
    outgoing: Outgoing,
    inbox: Inbox,
    sender: send::Sender,
    receiving: Option<receive::Receiving>,
    receive_left: Option<Duration>,
    receive_hours: u8,
    receive_notice: Option<String>,
    pulled_seen: u64,
    fetched_seen: u64,
    /// The keep lists are to be read again.
    keep_dirty: bool,
    keep: Vec<keep::Computer>,
    forgotten: Vec<String>,
    /// Mappings shared with other people.
    things: things::Things,
    /// The folders the places of what is sent are read inside (the server
    /// reads them; see `use_roots`).
    places: fades_wifisync::PlaceRoots,
}

impl WifiSync {
    pub fn new(config: Config) -> Self {
        let store = config.store.as_deref().map_or_default(Store::load);
        let saved = store.to_json();
        let things = things::Things::default();
        let inbox = Inbox::new();
        for (fingerprint, name) in &store.blocked {
            inbox.block(*fingerprint, name);
        }
        Self {
            config,
            store,
            playing: Arc::new(AtomicBool::new(false)),
            pace: crate::background_pace::Pace::default(),
            host: None,
            stopping: None,
            hasher: None,
            tablet: tablet::Tablet::default(),
            running_name: String::new(),
            failed: Failed::default(),
            identified_seen: 0,
            refreshed: None,
            error: None,
            saved,
            identify: false,
            outgoing: Outgoing::new(),
            inbox,
            sender: send::Sender::default(),
            receiving: None,
            receive_left: None,
            receive_hours: timer::DEFAULT_HOURS,
            receive_notice: None,
            pulled_seen: 0,
            fetched_seen: 0,
            keep_dirty: true,
            keep: Vec::new(),
            forgotten: Vec::new(),
            things,
            places: fades_wifisync::PlaceRoots::default(),
        }
    }

    /// The music folders and the received folder of this device, read when
    /// what is offered here is served: each track goes with its place
    /// inside them (never its path).
    pub fn use_roots(&self, roots: fades_library::received::Roots) {
        *self
            .places
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = roots;
    }

    /// Whether a server is listening now.
    #[cfg(test)]
    pub fn listening(&self) -> bool {
        self.host.is_some()
    }

    /// The port the server listens on, when it does.
    #[cfg(test)]
    pub fn port(&self) -> Option<u16> {
        self.host.as_ref().map(host::Host::port)
    }

    /// The fingerprint of this device's identity, once it has one.
    #[cfg(test)]
    pub fn fingerprint(&self) -> Option<Fingerprint> {
        self.store
            .identity
            .as_ref()
            .map(fades_wifisync::Identity::fingerprint)
    }

    /// How far giving every track its identity is, while the worker runs.
    pub(crate) fn hashing(&self) -> Option<hasher::HashProgress> {
        self.hasher.as_ref().map(|h| h.progress.snapshot())
    }

    /// What the worker that takes accepted offers is doing (tests).
    #[cfg(test)]
    pub fn tablet_phase(&self) -> Phase {
        self.tablet.state().phase
    }

    /// The tracks of the last audio transfer, file by file (tests).
    #[cfg(test)]
    pub fn last_transfers(&self) -> crate::transfer_list::TransferList {
        self.tablet.state().transfers
    }

    /// Something accepted is being taken: the screen stays on.
    pub fn pulling(&self) -> bool {
        self.tablet.busy() || self.things.busy()
    }

    fn name_for(&self, settings: &WifiSyncSettings) -> String {
        let own = settings.name.trim();
        if own.is_empty() {
            self.config.device_name.clone()
        } else {
            own.to_owned()
        }
    }

    /// Follows the background's pace (the app hands the browser's in, once
    /// a frame, before `tick`): the workers started from then on use it.
    pub fn use_pace(&mut self, pace: &crate::background_pace::Pace) {
        self.pace = pace.clone();
    }

    /// One frame: follows the Receive switch and the name, keeps the files,
    /// takes what the workers finished. `identify`: Fades Sync has a device
    /// to sync with, so every track is given its identity.
    pub fn tick(
        &mut self,
        settings: &WifiSyncSettings,
        deck_playing: bool,
        identify: bool,
        now: Instant,
    ) -> Outcome {
        self.playing.store(deck_playing, Ordering::Relaxed);
        self.identify = identify;
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let ran_out = self.follow_receive(settings, now_secs);
        let receiving = self.receive_left.is_some();
        // The listener runs for offers that come in (Receive on), and for an
        // offer sent from here until it ends.
        let wanted = receiving || self.outgoing.any_live(now);
        let name = self.name_for(settings);
        if !wanted {
            self.stop_host();
            self.failed.start = false;
            self.error = None;
        } else if self.host.is_some() && name != self.running_name {
            self.stop_host();
        }
        if wanted && self.host.is_none() && !self.failed.start {
            self.start_host(&name);
        }
        if let Some(host) = &mut self.host {
            host.announce(&self.config, &name, receiving);
        }
        self.follow_receiving(settings, now);
        let lists_changed = self.follow_sent();
        self.sync_blocked();
        self.follow_hasher();
        self.tablet.tick();
        let (pulled, fetched) = {
            let state = self.tablet.state();
            (state.pulled, state.fetched)
        };
        self.save_if_changed();
        let mut outcome = Outcome {
            forgotten: std::mem::take(&mut self.forgotten),
            receive_expired: ran_out
                .then(|| tr(timer::expired_text(settings.receive_hours)).to_owned()),
            lists_changed,
            ..Outcome::default()
        };
        if pulled != self.pulled_seen {
            self.pulled_seen = pulled;
            outcome.pulled = true;
            self.keep_dirty = true;
        }
        if fetched != self.fetched_seen {
            self.fetched_seen = fetched;
            outcome.audio_added = true;
            self.keep_dirty = true;
        }
        if self.identified_news(now) {
            outcome.pulled = true;
            self.mark_keep_stale();
        }
        self.refresh_keep();
        outcome
    }

    fn start_host(&mut self, name: &str) {
        let identity = match self.store.identity() {
            Ok(identity) => identity,
            Err(e) => return self.fail_start(&format!("Cannot make this device's identity: {e}")),
        };
        self.save_if_changed();
        match host::Host::start(
            &self.config,
            &identity,
            name,
            &self.playing,
            &self.pace,
            host::Shared {
                outgoing: self.outgoing.clone(),
                inbox: self.inbox.clone(),
                items: self.things.items(),
                places: std::sync::Arc::clone(&self.places),
            },
        ) {
            Ok(host) => {
                name.clone_into(&mut self.running_name);
                self.error = None;
                self.host = Some(host);
            }
            Err(e) => self.fail_start(&e),
        }
    }

    /// The identity worker runs while Fades Sync has a device to sync with,
    /// while something is being sent, and while this device holds what a
    /// person sent to match against its own audio: all need every track's
    /// identity.
    fn follow_hasher(&mut self) {
        let wanted = self.identify
            || self.sender.popup.is_some()
            || self.outgoing.any_live(Instant::now())
            || !self.store.computers.list().is_empty();
        if !wanted {
            self.hasher = None;
            self.failed.hasher = false;
        } else if self.hasher.is_none() && !self.failed.hasher {
            match hasher::Hasher::start(&self.config.library, self.pace.clone(), self.config.timing)
            {
                Ok(hasher) => self.hasher = Some(hasher),
                Err(e) => {
                    log::warn!("wifi sync: tracks are not identified: {e}");
                    self.failed.hasher = true;
                }
            }
        }
    }

    /// Tracks of this device got their identity while a computer's library is
    /// held: more of its tracks match now, so the library's list is read
    /// again (at most once a second, and when the work is done).
    fn identified_news(&mut self, now: Instant) -> bool {
        let Some(hasher) = &self.hasher else {
            return false;
        };
        if self.store.computers.list().is_empty() {
            return false;
        }
        let progress = hasher.progress.snapshot();
        let due = self
            .refreshed
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1));
        if progress.identified == self.identified_seen || !(progress.complete() || due) {
            return false;
        }
        self.identified_seen = progress.identified;
        self.refreshed = Some(now);
        true
    }

    fn fail_start(&mut self, message: &str) {
        log::warn!("wifi sync: {message}");
        self.error = Some(message.to_owned());
        self.failed.start = true;
    }

    /// Stops the listener on a thread of its own: it waits for the open
    /// connections, and the other side of one can be anybody. The next
    /// listener takes a port of its own meanwhile.
    fn stop_host(&mut self) {
        let Some(mut host) = self.host.take() else {
            return;
        };
        // Before the next listener announces itself under the same name.
        host.end_announcement();
        let stopping = std::thread::Builder::new()
            .name("wifisync-stop".into())
            .spawn(move || drop(host));
        match stopping {
            Ok(stopping) => self.stopping = Some(stopping),
            Err(e) => log::warn!("wifi sync: stopped without a thread of its own: {e}"),
        }
        log::info!("wifi sync: stopped listening");
    }

    fn save_if_changed(&mut self) {
        let Some(path) = &self.config.store else {
            return;
        };
        let text = self.store.to_json();
        if text == self.saved {
            return;
        }
        match self.store.save(path) {
            Ok(()) => self.saved = text,
            Err(e) => {
                log::warn!("wifi sync: cannot keep the paired devices: {e}");
                self.error = Some(format!("Cannot keep the paired devices: {e}"));
            }
        }
    }

    pub fn view(&self) -> View {
        let givers = self
            .store
            .computers
            .list()
            .into_iter()
            .filter(|(fingerprint, _)| self.store.givers.contains(&fingerprint.to_hex()))
            .map(|(fingerprint, name)| ComputerView { fingerprint, name })
            .collect();
        let transfers = self.tablet.state().transfers;
        let transfers = if self.tablet.busy() || transfers.failed() > 0 {
            transfers
        } else {
            crate::transfer_list::TransferList::default()
        };
        View {
            transfers,
            givers,
            receive: self.receive_view(),
            error: self.error.clone(),
            busy: self.tablet.busy() || self.things.busy(),
            keep: self.keep.clone(),
        }
    }

    /// Forgets a person who sent something: what was taken from them leaves
    /// the library's list.
    pub fn forget_computer(&mut self, fingerprint: &Fingerprint) {
        self.store.computers.forget(fingerprint);
        self.store.givers.remove(&fingerprint.to_hex());
        self.store.addresses.remove(&fingerprint.to_hex());
        self.forgotten.push(fingerprint.to_hex());
        self.keep_dirty = true;
        self.save_if_changed();
    }

    fn job(&mut self, settings: &WifiSyncSettings) -> Result<tablet::Job, String> {
        let identity = self.store.identity()?;
        self.save_if_changed();
        Ok(tablet::Job {
            identity,
            computers: self.store.computers.clone(),
            name: self.name_for(settings),
            library: self.config.library.clone(),
            ios: self.config.ios,
            givers: self.store.givers.clone(),
            token: None,
            ends_offer: false,
        })
    }

    /// Stops everything that runs (the app is closing).
    pub fn shutdown(&mut self) {
        let started = std::time::Instant::now();
        self.stop_host();
        if let Some(stopping) = self.stopping.take() {
            use crate::bounded::{QUIT_WAIT, run_within};
            run_within("wifi sync listener", QUIT_WAIT, move || {
                drop(stopping.join());
            });
        }
        self.hasher = None;
        self.sender.shutdown();
        // A device paired since the last frame is kept too.
        self.save_if_changed();
        self.tablet.shutdown();
        self.things.shutdown();
        log::info!("quit: wifi sync {} ms", started.elapsed().as_millis());
    }
}

impl Drop for WifiSync {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests;
