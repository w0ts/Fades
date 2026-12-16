//! Fades Sync: this person's own devices, by device ID, over the internet
//! or the local network, through the sync engine of `fades-bep` and the
//! record files of `fades-syncdata`.
//!
//! The host owns this device's identity, the engine and the node while at
//! least one device is in the list or this device may be found (the
//! switch "Discoverable"; off with no device, nothing
//! runs and nothing is contacted), the requests of devices that asked to
//! connect (`pending`), what reaching them says (`reach`), and the rounds:
//! export, exchange, import, on a worker thread,
//! started by [`schedule::Schedule`] when a device connects, files arrive or
//! the library changed. The screen is `prefs/fades_sync.rs`; the app's side
//! (items in, changes out, the browser told) is `app/fades_sync.rs`.
//!
//! Fades Share (other people) is separate: `wifi_sync`.

pub(crate) mod audio;
pub(crate) mod back_folders;
#[cfg(any(target_os = "ios", target_os = "macos", test))]
pub(crate) mod bonjour;
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub(crate) mod bonjour_dnssd;
pub(crate) mod cellular;
mod choice;
pub(crate) mod code;
pub(crate) mod device_shares;
pub(crate) mod given;
pub(crate) mod guest_folders;
mod guest_picker;
pub(crate) mod guests;
pub(crate) mod items;
pub(crate) mod leaving;
mod left_read;
pub(crate) mod logbook;
pub(crate) mod moving;
pub(crate) mod nearby;
pub(crate) mod nearby_browse;
pub(crate) mod nearby_follow;
pub(crate) mod offers;
pub(crate) mod overall;
mod pair_host;
pub(crate) mod pair_line;
pub(crate) mod peers;
pub(crate) mod pending;
pub(crate) mod placing;
pub(crate) mod rate;
pub(crate) mod reach;
pub(crate) mod removals;
pub(crate) mod roles;
pub(crate) mod schedule;
pub(crate) mod scope;
pub(crate) mod scope_edit;
pub(crate) mod settings;
pub(crate) mod shares;
pub(crate) mod sharing;
mod sharing_host;
pub(crate) mod texts;
mod transfer_host;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use fades_bep::engine::{EngineConfig, SyncEngine, SyncEvent};
use fades_bep::folder::FolderConfig;
use fades_bep::state::FileState;
use fades_bep::{
    DEFAULT_PORT, DeviceId, DiscoveryConfig, Identity, LocalDiscoveryConfig, MdnsConfig, NatConfig,
    Node, NodeConfig, NodeEvent, Peer, RelayConfig,
};
use fades_library::Library;
use fades_syncdata::share_in::{self, ManifestList};
use fades_syncdata::{
    EngineTransport, FOLDER_CATALOG, FOLDER_LIBRARY, FOLDER_SETTINGS, ImportOutcome, ImportPlan,
    IntakeReport, PolicyResolver, Progress, RunOptions, SettingsStore, Shares, SyncConfig,
    SyncData, SyncHandle, SyncSummary,
};

use guests::Guest;
use peers::{DeviceState, Peers};
use schedule::{Edits, Schedule, Why};
use settings::{Feature, Network};
pub use settings::{SyncDevice, SyncSettings};

/// The screen's handle: the app and Preferences share one host.
pub(crate) type Handle = std::rc::Rc<std::cell::RefCell<SyncHost>>;

/// How often the library is looked at for edits (a count of a small table).
const PROBE: Duration = Duration::from_secs(2);
/// How often a receive folder that waits for the other device's list of
/// files is looked at again.
const AUDIO_RECHECK: Duration = Duration::from_secs(15);

/// Where the library is: the app's file (the host opens a connection of its
/// own), or one handed in (tests).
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

/// How the host is wired to the world. The app's is [`Config::system`];
/// tests build their own.
#[derive(Debug, Clone)]
pub(crate) struct Config {
    /// The folder the identity, the synced folders and the engine's state
    /// live in; `None`: nowhere (the identity lives in memory, and no device
    /// can be synced with).
    pub dir: Option<PathBuf>,
    pub library: LibrarySource,
    pub ios: bool,
    /// The network features may run (tests: never).
    pub network: bool,
    /// The port to listen on (0: the system picks).
    pub port: u16,
    /// The staging folder the audio files that travel arrive in (when
    /// switched on), in the app's own data; they are placed in the
    /// collections' folders for receiving once whole (see `placing`).
    pub audio_dir: Option<PathBuf>,
    /// Where earlier versions kept the audio that arrived (removing a
    /// device's audio looks there too).
    pub legacy_audio_dir: Option<PathBuf>,
    /// How long a round waits for the other devices' files.
    pub wait: Duration,
    /// A round works out the identity of tracks that have none.
    pub identify: bool,
    /// Where a copy of the mappings, kits and preferences an arrival
    /// replaces is kept (the Library page's Backup can put it back);
    /// `None`: nowhere, and nothing is replaced.
    pub things_backup: Option<PathBuf>,
    /// The name used when the settings give none.
    pub device_name: String,
    /// The default folder music goes into for a collection with no folder
    /// of its own, and the one shared collections are added in (see
    /// `received::destination::default_root`).
    pub received_root: PathBuf,
    /// Where the files go whose tracks left a shared collection on another
    /// device.
    pub bin: leaving::Bin,
}

impl Config {
    pub fn system() -> Self {
        Self {
            dir: Some(crate::prefs::settings_path().with_file_name("fades-sync")),
            library: LibrarySource::File(crate::browser::library_path()),
            ios: cfg!(target_os = "ios"),
            network: true,
            port: DEFAULT_PORT,
            audio_dir: Some(
                crate::prefs::settings_path()
                    .with_file_name("fades-sync")
                    .join("incoming"),
            ),
            legacy_audio_dir: Some(crate::storage::imports_dir().join("Fades Sync")),
            wait: Duration::from_secs(30),
            identify: true,
            things_backup: Some(crate::prefs::settings_path().with_file_name("sync-backups")),
            device_name: crate::wifi_sync::system_name(),
            received_root: crate::received::destination::default_root(),
            bin: leaving::Bin::of_this_device(),
        }
    }

    /// For tests and tools: nothing on disk, nothing on the network, a
    /// library of its own in memory.
    pub fn offline() -> Self {
        let library = Library::open_in_memory().map_or_else(
            |_| LibrarySource::File(std::env::temp_dir().join("fades-no-library")),
            |l| LibrarySource::Shared(Arc::new(Mutex::new(l))),
        );
        Self {
            dir: None,
            library,
            ios: false,
            network: false,
            port: 0,
            audio_dir: None,
            legacy_audio_dir: None,
            wait: Duration::from_secs(1),
            identify: false,
            things_backup: None,
            device_name: "Test device".to_owned(),
            // Never the person's music folder.
            received_root: std::env::temp_dir().join("fades-offline-received"),
            // One that takes nothing.
            bin: leaving::Bin::default(),
        }
    }
}

/// The files and folders inside the host's folder.
/// Where the safety copies of the library go, in the host's folder `dir`.
pub(crate) fn safety_copies_dir(dir: &Path) -> PathBuf {
    dir.join("backups")
}
fn identity_path(dir: &Path) -> PathBuf {
    dir.join("identity")
}
pub(crate) fn library_root(dir: &Path) -> PathBuf {
    dir.join(FOLDER_LIBRARY)
}
fn settings_root(dir: &Path) -> PathBuf {
    dir.join(FOLDER_SETTINGS)
}

/// What the node was started with: a change of any of it restarts the node
/// (a change of devices or folders does not).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Spec {
    name: String,
    network: Network,
    discoverable: bool,
}

/// Where when each device was last seen is kept between runs.
fn seen_path(config: &Config) -> Option<PathBuf> {
    config.dir.as_deref().map(|d| d.join("last-seen.json"))
}

fn catalog_root(dir: &Path) -> PathBuf {
    dir.join(FOLDER_CATALOG)
}

/// Makes the folder (with the marker that tells a mounted folder from a
/// missing one, there before anything arrives; a mapped folder has no
/// directory of its own) and shares it.
fn share(engine: &SyncEngine, folder: &FolderConfig) -> Result<(), String> {
    if folder.mapped.is_none() {
        std::fs::create_dir_all(folder.path.join(fades_bep::folder_scan::MARKER))
            .map_err(|e| format!("Cannot make the folder {}: {e}", folder.path.display()))?;
    }
    engine
        .add_folder(folder.clone())
        .map_err(|e| format!("Cannot share {}: {e}", folder.label))
}

/// The node's peer for a listed device. A typed address is only a dial
/// hint: the node tries it first, and with `dynamic` beside it still asks
/// discovery and relays (and hears the local network), so a stale address
/// never cuts a device off.
fn peer_of(d: &SyncDevice) -> Option<Peer> {
    let id = DeviceId::parse(&d.id).ok()?;
    let typed = d.address.trim();
    let addresses = if typed.is_empty() {
        vec![fades_bep::peers::DYNAMIC.to_owned()]
    } else {
        vec![typed.to_owned(), fades_bep::peers::DYNAMIC.to_owned()]
    };
    Some(
        Peer::new(id, d.name.clone())
            .with_addresses(addresses)
            .with_role(guests::Role::Me.word()),
    )
}

/// The node's peer for someone else's device (same rules as [`peer_of`]).
fn guest_peer(g: &guests::Guest) -> Option<Peer> {
    peer_of(&SyncDevice {
        id: g.id.clone(),
        name: g.name.clone(),
        address: g.address.clone(),
        ..SyncDevice::default()
    })
    .map(|p| p.with_role(guests::Role::Someone.word()))
}

/// The engine and the node, while devices are listed.
struct Running {
    spec: Spec,
    engine: Arc<SyncEngine>,
    node: Node,
    events: Receiver<SyncEvent>,
    /// The peers the node has, with the addresses it was given.
    peers: Vec<Peer>,
    /// The folders shared, as they were shared.
    folders: Vec<FolderConfig>,
}

/// mDNS on this platform: the system's Bonjour service on iOS and macOS (see
/// `bonjour_dnssd`: on a Mac the app's own multicast sockets are held back by
/// local network privacy, the system responder is not), the node's own
/// (`mdns-sd`) on Windows and Linux.
#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn mdns_config() -> MdnsConfig {
    MdnsConfig::default()
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
fn mdns_config() -> MdnsConfig {
    MdnsConfig {
        transport: Some(Arc::new(bonjour_dnssd::Bonjour)),
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.node.stop();
        self.engine.stop();
    }
}

/// A round on its worker.
struct Round {
    handle: SyncHandle,
    snapshot: Arc<items::Snapshot>,
    progress: Receiver<Progress>,
    /// What following the tracks that left a shared collection did.
    left: scope::LeftHere,
}

/// One device, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceView {
    pub id: String,
    /// The name to show: the one given, else the one the device gives itself.
    pub name: String,
    pub paused: bool,
    /// The address typed for it (empty: found automatically).
    pub address: String,
    pub state: DeviceState,
    /// Why it is or is not found, source by source (while not connected).
    pub why: Vec<String>,
    /// Someone else's device: `Some` with what is shared with it (nothing,
    /// to begin with). An own device: `None`.
    pub guest: Option<guests::Guest>,
    /// What a guest shares with this device, with what was said to each.
    pub theirs: Vec<offers::Theirs>,
    /// The role picked here when the other device says another one (see
    /// `roles`); `None` when they agree or it has not said.
    pub roles_differ: Option<guests::Role>,
}

/// Everything the screen draws, taken at once.
#[derive(Debug, Clone)]
pub(crate) struct View {
    pub ios: bool,
    /// This device's ID, or why there is none.
    pub id: Result<String, String>,
    pub devices: Vec<DeviceView>,
    /// The node runs (at least one device is listed and not paused).
    pub running: bool,
    pub listen_port: Option<u16>,
    pub progress: Option<Progress>,
    pub round: bool,
    pub last_round: Option<(SystemTime, String)>,
    pub confirm: Option<ImportPlan>,
    pub error: Option<String>,
    /// What this device announced and heard, in plain lines (Diagnostics).
    pub this_device: Vec<String>,
    /// What the audio files from each device are doing ("Receiving audio
    /// 12 of 340", not enough space…).
    pub audio: Vec<shares::AudioProgress>,
    /// The audio files coming, file by file (empty while not running).
    pub transfers: crate::transfer_list::TransferList,
    /// How far the sync with each device is, by ID (only devices one goes
    /// on with).
    pub moving: std::collections::BTreeMap<String, overall::Transfer>,
    /// Devices connected now.
    pub connected: usize,
    /// Devices that asked to connect, waiting for an answer.
    pub requests: Vec<pending::Request>,
    /// Why the node waits, when it waits for the network (no Wi-Fi while
    /// cellular data is off for Sync).
    pub waiting: Option<&'static str>,
}

impl View {
    /// A round that is doing something: not one only waiting for devices
    /// while none is connected.
    pub fn working(&self) -> bool {
        self.round
            && (self.connected > 0 || !matches!(self.progress, Some(Progress::Waiting { .. })))
    }

    /// What the audio from device `id` is doing, if anything.
    pub fn audio_of(&self, id: &str) -> Option<&str> {
        self.audio
            .iter()
            .find(|a| a.device == id)
            .map(|a| a.line.as_str())
    }

    /// Audio files here and in all, over every device, while some come.
    pub fn files(&self) -> Option<(usize, usize)> {
        let (have, total) = self
            .audio
            .iter()
            .fold((0, 0), |(h, t), a| (h + a.have, t + a.total));
        (total > have).then_some((have, total))
    }
}

/// What a tick tells the app.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    /// A round is due: the app takes its items and calls `start_round`.
    pub due: bool,
    /// The library was changed by an import: the browser reads it again.
    pub library_changed: bool,
    /// The folders the tracks that left a shared collection went to: the
    /// app keeps them (what is in them is in no collection).
    pub left_folders: std::collections::BTreeSet<PathBuf>,
    /// Files went to the trash: its page reads it again.
    pub trashed: bool,
}

/// Where the deleting of the tracks without a file stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standins {
    Idle,
    /// Asked for, waiting for the library to be free.
    Asked,
    /// Done: how many rows went.
    Done(usize),
}

pub(crate) struct SyncHost {
    config: Config,
    identity: Result<Identity, String>,
    library: Option<Arc<Mutex<Library>>>,
    running: Option<Running>,
    schedule: Schedule,
    /// The library's edits already noted for a round.
    edits: Edits,
    peers: Peers,
    round: Option<Round>,
    progress: Option<Progress>,
    last_round: Option<(SystemTime, String)>,
    confirm: Option<ImportPlan>,
    /// The person said yes: the next round may remove what the plan said.
    confirmed: bool,
    /// The guest whose large removal the person said yes to.
    confirmed_guest: Option<String>,
    error: Option<String>,
    probed: Option<Instant>,
    /// When the removed guests were last looked at (see `farewells_done`).
    farewell_checked: Option<Instant>,
    /// Audio files that arrived, to be added to the library.
    audio_arrived: Vec<(PathBuf, String)>,
    /// The audio folders as last worked out, and when.
    audio: shares::AudioPlan,
    audio_planned: Option<Instant>,
    /// Work the audio folders out again (a round ended, the settings
    /// changed).
    audio_due: bool,
    /// What the audio folders are doing, per device, and when they were
    /// last read.
    audio_lines: Vec<shares::AudioProgress>,
    audio_read: Option<Instant>,
    /// The audio files coming, file by file, over every device.
    transfers: crate::transfer_list::TransferList,
    /// How far the sync with each device is.
    traffic: transfer_host::Traffic,
    /// The settings the folders were last shared for.
    followed: Option<SyncSettings>,
    /// The devices' summaries as last read, this one's included (see
    /// `sharing_host`), read again when a list arrived or a round wrote this
    /// one's.
    shared: std::collections::BTreeMap<String, Option<fades_syncdata::Summary>>,
    /// Files removed with their lists, whose rows become stand-ins.
    unlink: Vec<String>,
    /// The deleting of the tracks without a file here.
    standins: Standins,
    /// Where following what the own devices share stands.
    pairs: pair_host::Following,
    /// Most of a shared collection gone at once, and what was answered.
    removals: removals::Removals,
    /// Settings that arrived, to put in on the screen's thread.
    arrived: Vec<items::Arrived>,
    /// The settings folder, beside which is kept what became of them.
    seen_root: Option<PathBuf>,
    /// The device ID typed in the Add device dialog (open while
    /// `scope.adding`), and what the last action of the screen has to say.
    pub typed_id: String,
    /// Whose device the Add device dialog adds: none until the person
    /// picks one.
    pub add_as: Option<guests::Role>,
    pub notice: Option<String>,
    /// The question before a large removal, while it is on show.
    pub ask: Option<crate::modal::Ask<()>>,
    /// The questions of the Fades Sync page, and whether it is on show.
    pub scope: scope_edit::Picker,
    /// Devices that asked to connect, waiting for an answer.
    requests: pending::Requests,
    /// How each device that greeted this one lists it.
    roles_heard: std::collections::BTreeMap<DeviceId, guests::Role>,
    /// The background's pace (the browser's): during a set the engine and
    /// the rounds take one turn at a time, at the lowest priority.
    pace: crate::background_pace::Pace,
    /// The devices heard nearby while the Add device dialog is open, and the
    /// browse that hears them (see `nearby_follow`).
    nearby: nearby::Nearby,
    nearby_browse: Option<nearby_browse::Browse>,
    nearby_transport: Arc<dyn fades_bep::MdnsTransport>,
    /// The page's one log.
    log: logbook::Logbook,
    /// What the node said about reaching and being reached.
    reach: reach::Reach,
    /// The network features the node runs with now.
    network: Network,
    /// Whether a Wi-Fi or wired network is there, and whether the node
    /// waits for one (see `cellular`).
    wifi: cellular::WifiWatch,
    /// The question about a device that asked to connect, while on show.
    pub request_ask: Option<crate::modal::Ask<pending::Answer>>,
    /// What each guest offers this device, and when that was last read.
    offered: offers::Offered,
    offered_read: Option<Instant>,
    /// The share offer asked about now, and the collection picked so far.
    pub offer_ask: Option<(offers::Offer, String)>,
    /// This library's playlists that can be shared with someone else, and
    /// when they were worked out (see `guest_picker`).
    own_lists: Option<(Instant, fades_syncdata::Summary)>,
    /// The same with the smart lists and collections (see `own_library`).
    own_library: Option<fades_syncdata::Summary>,
    /// The camera's answer to a scan for the device ID, while it is open.
    #[cfg(any(target_os = "ios", test))]
    pub scanning: Option<Receiver<crate::camera_scan::Scan>>,
    /// Placing what arrived in the received folder (see `placing`).
    placing: placing::PlaceState,
    moving: moving::Moving,
}

impl std::fmt::Debug for SyncHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncHost")
            .field("running", &self.running.is_some())
            .finish_non_exhaustive()
    }
}

impl SyncHost {
    pub fn new(config: Config) -> Self {
        let identity = match &config.dir {
            Some(dir) => Identity::load_or_create(&identity_path(dir)),
            None => Identity::generate(),
        }
        .map_err(|e| format!("This device has no sync identity: {e}"));
        let seen_root = config.dir.as_deref().map(settings_root);
        let peers = seen_path(&config).map_or_else(Peers::default, |p| Peers::load_seen(&p));
        Self {
            config,
            identity,
            library: None,
            running: None,
            schedule: Schedule::default(),
            edits: Edits::default(),
            peers,
            round: None,
            progress: None,
            last_round: None,
            confirm: None,
            confirmed: false,
            confirmed_guest: None,
            error: None,
            probed: None,
            farewell_checked: None,
            audio_arrived: Vec::new(),
            audio: shares::AudioPlan::default(),
            audio_planned: None,
            audio_due: true,
            audio_lines: Vec::new(),
            audio_read: None,
            transfers: crate::transfer_list::TransferList::default(),
            traffic: transfer_host::Traffic::default(),
            followed: None,
            shared: std::collections::BTreeMap::new(),
            unlink: Vec::new(),
            standins: Standins::Idle,
            pairs: pair_host::Following {
                came: true,
                merge_due: true,
                ..pair_host::Following::default()
            },
            removals: removals::Removals::default(),
            arrived: Vec::new(),
            seen_root,
            typed_id: String::new(),
            add_as: None,
            notice: None,
            ask: None,
            scope: scope_edit::Picker::default(),
            requests: pending::Requests::default(),
            roles_heard: std::collections::BTreeMap::new(),
            pace: crate::background_pace::Pace::default(),
            nearby: nearby::Nearby::default(),
            nearby_browse: None,
            nearby_transport: nearby_browse::default_transport(),
            log: logbook::Logbook::default(),
            reach: reach::Reach::default(),
            network: Network::OFF,
            wifi: cellular::WifiWatch::default(),
            request_ask: None,
            offered: offers::Offered::new(),
            offered_read: None,
            offer_ask: None,
            own_lists: None,
            own_library: None,
            #[cfg(any(target_os = "ios", test))]
            scanning: None,
            placing: placing::PlaceState::default(),
            moving: moving::Moving::default(),
        }
    }

    /// The list of playlists and collections device `id` shares, when it
    /// arrived.
    fn peer_summary(&self, id: &str) -> Result<Option<fades_syncdata::Summary>, String> {
        let Some(dir) = &self.config.dir else {
            return Ok(None);
        };
        fades_syncdata::scope_file::read_summary(&catalog_root(dir), id)
    }

    /// Rows whose files were removed become stand-ins, once the library is
    /// free.
    fn unlink_removed(&mut self, outcome: &mut Outcome) {
        if self.unlink.is_empty() || self.schedule.running() {
            return;
        }
        let Some(lib) = &self.library else { return };
        let Ok(mut lib) = lib.try_lock() else { return };
        match fades_syncdata::unlink_files(&mut lib, &self.unlink) {
            Ok(n) => outcome.library_changed |= n > 0,
            Err(e) => log::warn!("fades sync: unlink: {e}"),
        }
        self.unlink.clear();
    }

    /// Asks to delete the tracks that have no file on this device (what
    /// came before the choice of Music, or with it set to a smaller one).
    pub fn remove_audioless_tracks(&mut self) {
        self.standins = Standins::Asked;
    }

    /// How many tracks the last request deleted; `None` while it waits.
    pub fn removed_audioless(&self) -> Option<usize> {
        match self.standins {
            Standins::Done(n) => Some(n),
            _ => None,
        }
    }

    fn remove_standins(&mut self, outcome: &mut Outcome) {
        if self.standins != Standins::Asked || self.schedule.running() {
            return;
        }
        let Some(lib) = &self.library else { return };
        let Ok(mut lib) = lib.try_lock() else { return };
        match fades_syncdata::remove_placeholders(&mut lib) {
            Ok(n) => {
                outcome.library_changed |= n > 0;
                self.standins = Standins::Done(n);
            }
            Err(e) => {
                log::warn!("fades sync: removing tracks without audio: {e}");
                self.standins = Standins::Idle;
            }
        }
    }

    /// Fills the Add a device ID with what a scan or a paste gave, or says
    /// why not.
    fn fill_id(&mut self, outcome: Result<String, String>) {
        match outcome {
            Ok(id) => {
                self.typed_id = id;
                self.notice = None;
            }
            Err(why) => self.notice = Some(why),
        }
    }

    /// A pasted text: its device ID goes in the field.
    pub fn paste_id(&mut self, text: &str) {
        let own = self.device_id();
        self.fill_id(code::id_from_code(text, own));
    }

    /// The camera's answer, once it came: its device ID goes in the field
    /// (nothing for a cancelled scan).
    #[cfg(any(target_os = "ios", test))]
    pub fn take_scan(&mut self) {
        let Some(wait) = &self.scanning else {
            return;
        };
        let scan = match wait.try_recv() {
            Ok(scan) => scan,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                crate::camera_scan::Scan::Failed("the camera stopped".to_owned())
            }
        };
        self.scanning = None;
        let own = self.device_id();
        if let Some(outcome) = code::after_scan(&scan, own) {
            self.fill_id(outcome);
        }
    }

    /// This device's ID.
    pub fn device_id(&self) -> Option<DeviceId> {
        self.identity.as_ref().ok().map(Identity::device_id)
    }

    /// The port the node listens on, when it runs (tests).
    #[cfg(test)]
    pub fn listen_port(&self) -> Option<u16> {
        self.running.as_ref().and_then(|r| r.node.listen_port())
    }

    /// The name this device goes by: the one given, else the system's.
    pub fn name_for(&self, given: &str) -> String {
        let given = given.trim();
        if given.is_empty() {
            self.config.device_name.clone()
        } else {
            given.to_owned()
        }
    }

    fn library(&mut self) -> Result<Arc<Mutex<Library>>, String> {
        if let Some(lib) = &self.library {
            return Ok(Arc::clone(lib));
        }
        let lib = match &self.config.library {
            LibrarySource::File(path) => Arc::new(Mutex::new(
                Library::open(path).map_err(|e| format!("The library cannot be opened: {e}"))?,
            )),
            LibrarySource::Shared(lib) => Arc::clone(lib),
        };
        {
            let mut guard = lib.lock().unwrap_or_else(PoisonError::into_inner);
            fades_syncdata::db::install(guard.sync_connection())
                .map_err(|e| format!("The library cannot be prepared for sync: {e}"))?;
        }
        self.library = Some(Arc::clone(&lib));
        Ok(lib)
    }

    /// Follows the background's pace (the app hands the browser's in once a
    /// frame, before `tick`): the engine and the rounds started from then on
    /// keep going during a set, one turn at a time.
    pub fn use_pace(&mut self, pace: &crate::background_pace::Pace) {
        self.pace = pace.clone();
    }

    /// A turn of the background's pace for the engine and the rounds.
    fn pacer(&self) -> fades_bep::pace::Pacer {
        let pace = self.pace.clone();
        fades_bep::pace::Pacer::new(move || crate::background_pace::low_turn(&pace))
    }

    /// One frame: follows the settings, takes the events, ends rounds.
    pub fn tick(&mut self, settings: &SyncSettings, name: &str, now: Instant) -> Outcome {
        // Where the roles differ, the device is followed as someone else's.
        let agreed = settings.agreed();
        let settings = agreed.as_ref();
        let name = self.name_for(name);
        self.follow(settings, &name);
        self.requests.settle(settings);
        self.follow_nearby(settings, now);
        self.take_events(settings, now);
        self.follow_summaries(settings, now);
        let mut outcome = Outcome::default();
        self.end_round(&mut outcome);
        self.add_arrived_audio(&mut outcome);
        self.place_received(settings, now, &mut outcome);
        outcome.library_changed |= self.follow_move();
        self.unlink_removed(&mut outcome);
        self.remove_standins(&mut outcome);
        self.plan_audio(settings, now);
        self.sample_traffic(settings, now);
        self.probe_library(now);
        // A round needs someone to exchange with: a node that only waits to
        // be found has none. What the last one brought is put in first, or
        // this one would take along what is being replaced.
        outcome.due = self.arrived.is_empty()
            && self.running.as_ref().is_some_and(|r| !r.peers.is_empty())
            && self.schedule.start(now);
        outcome
    }

    /// Starts, restarts or stops the node, and keeps its devices and folders
    /// in line with the settings.
    fn follow(&mut self, settings: &SyncSettings, name: &str) {
        // A device whose choice waits is connected too, for its list of
        // playlists only (see `shares`).
        let active: Vec<Peer> = settings
            .devices
            .iter()
            .filter(|d| d.connects())
            .filter_map(peer_of)
            .chain(
                settings
                    .guests
                    .iter()
                    .filter(|g| g.connects())
                    .filter_map(guest_peer),
            )
            .collect();
        let network = if self.config.network {
            settings.network(self.config.ios)
        } else {
            Network::OFF
        };
        self.network = network.clone();
        let spec = Spec {
            name: name.to_owned(),
            network,
            discoverable: settings.discoverable,
        };
        // With no device the node still runs when this device may be found
        // (and has a folder to keep things in); otherwise nothing runs.
        let findable = settings.discoverable && self.config.dir.is_some();
        let wifi = !self.config.ios || self.wifi.on_wifi(Instant::now());
        self.wifi.waiting = !cellular::may_sync(settings.mobile.cellular, wifi);
        if self.wifi.waiting {
            if self.running.take().is_some() {
                self.peers.all_offline();
                self.transfers = crate::transfer_list::TransferList::default();
                self.reach = reach::Reach::default();
                self.log.add(
                    SystemTime::now(),
                    "Paused: no Wi-Fi, and cellular data is off for Sync",
                );
            }
            self.error = None;
            return;
        }
        if active.is_empty() && !findable {
            if self.running.take().is_some() {
                self.peers.all_offline();
                self.transfers = crate::transfer_list::TransferList::default();
                self.reach = reach::Reach::default();
                self.log
                    .add(SystemTime::now(), "Stopped: no device to sync with");
            }
            self.error = None;
            return;
        }
        if self.running.as_ref().is_some_and(|r| r.spec != spec) {
            self.running = None;
            self.peers.all_offline();
            self.transfers = crate::transfer_list::TransferList::default();
        }
        if self.running.is_none() {
            if self.error.is_some() {
                return;
            }
            match self.start(spec, &active, settings) {
                Ok(running) => {
                    self.running = Some(running);
                    self.schedule.note(Why::Asked, Instant::now());
                    self.log.add(SystemTime::now(), "Started");
                }
                Err(e) => {
                    log::warn!("fades sync: {e}");
                    self.log.add(SystemTime::now(), e.clone());
                    self.error = Some(e);
                }
            }
            return;
        }
        self.update_peers(&active);
        self.update_folders(settings);
    }

    fn start(
        &mut self,
        spec: Spec,
        peers: &[Peer],
        settings: &SyncSettings,
    ) -> Result<Running, String> {
        let identity = self.identity.clone()?;
        let dir = self
            .config
            .dir
            .clone()
            .ok_or_else(|| "There is nowhere to keep the synced files.".to_owned())?;
        self.library()?;
        let (tx, rx) = channel();
        let engine = SyncEngine::new(
            identity.device_id(),
            Arc::new(FileState::new(dir.join("state"))),
            Arc::new(PolicyResolver),
            EngineConfig::new(spec.name.clone())
                .on_event(move |e| {
                    let _ = tx.send(e);
                })
                .with_pacer(self.pacer()),
        );
        let wanted = shares::configs(settings, &dir, identity.device_id(), &self.audio);
        for folder in &wanted {
            share(&engine, folder)?;
        }
        self.followed = Some(settings.clone());
        let mut config = NodeConfig::lan_only(identity, spec.name.clone(), peers.to_vec());
        let n = &spec.network;
        config.discovery = n.runs(Feature::Discovery).then(DiscoveryConfig::public);
        config.relay = n.runs(Feature::Relay).then(RelayConfig::public);
        config.nat = n.runs(Feature::Nat).then(NatConfig::default);
        config.mdns = n.runs(Feature::Mdns).then(mdns_config);
        config.local_discovery = (n.runs(Feature::LocalDiscovery)
            && fades_bep::local_discovery::available())
        .then(LocalDiscoveryConfig::default);
        config.listen_port = Some(self.config.port);
        config.discoverable = spec.discoverable;
        let handler: Arc<SyncEngine> = Arc::clone(&engine);
        let node = match Node::start(config.clone(), handler.clone()) {
            Ok(node) => node,
            // The usual port is taken (another sync program): any port will do.
            Err(_) if self.config.port != 0 => {
                config.listen_port = Some(0);
                Node::start(config, handler)
                    .map_err(|e| format!("Fades Sync could not start: {e}"))?
            }
            Err(e) => return Err(format!("Fades Sync could not start: {e}")),
        };
        Ok(Running {
            spec,
            engine,
            node,
            events: rx,
            peers: peers.to_vec(),
            folders: wanted,
        })
    }

    /// Works the audio folders out again when due: after a round or a
    /// change of the settings, and every `AUDIO_RECHECK` while a receive
    /// folder waits for the other device's list of files (its size is
    /// checked before anything is let in). The progress lines follow every
    /// few seconds. Never while a round holds the library.
    fn plan_audio(&mut self, settings: &SyncSettings, now: Instant) {
        let since =
            |at: Option<Instant>| at.map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        let due =
            self.audio_due || (self.audio.pending() && since(self.audio_planned) >= AUDIO_RECHECK);
        if self.schedule.running() || (!due && since(self.audio_read) < PROBE) {
            return;
        }
        let (Some(running), Some(dir), Some(own)) =
            (&self.running, self.config.dir.clone(), self.device_id())
        else {
            return;
        };
        let engine = Arc::clone(&running.engine);
        if due {
            let Some(lib) = self.library.clone() else {
                return;
            };
            let takes = self.takes_now(settings);
            let apart = self.apart();
            let Ok(mut lib) = lib.try_lock() else { return };
            let planned = shares::plan(
                &mut lib,
                settings,
                (&takes, &apart),
                &dir,
                own,
                self.config.audio_dir.as_deref(),
                &engine,
            );
            self.publish_places(&mut lib, (settings, &dir, own), planned.as_ref().ok());
            drop(lib);
            match planned {
                Ok(plan) => {
                    if plan != self.audio {
                        let waited = self.waits_for();
                        self.audio = plan;
                        self.followed = None;
                        // The sender's card says what does not fit here.
                        if self.waits_for() != waited {
                            self.schedule.note(Why::Asked, now);
                        }
                    }
                }
                Err(e) => log::warn!("fades sync: audio: {e}"),
            }
            self.audio_due = false;
            self.audio_planned = Some(now);
        }
        self.audio_read = Some(now);
        let lines = shares::progress(&self.audio, &engine, &mut self.transfers);
        self.log_audio(&lines);
        self.audio_lines = lines;
        self.update_folders(settings);
    }

    /// Keeps the node's peers in line: devices gone are removed, new ones
    /// added, and one whose address changed is given the new one. A name
    /// change alone does not touch the node (it shows names nowhere).
    fn update_peers(&mut self, active: &[Peer]) {
        let Some(running) = &mut self.running else {
            return;
        };
        let same = |a: &Peer, b: &Peer| {
            a.device_id == b.device_id && a.addresses == b.addresses && a.role == b.role
        };
        // Gone, or listed in another role: the connection ends, so the next
        // greeting tells the other side the new role.
        for gone in running.peers.iter().filter(|p| {
            !active
                .iter()
                .any(|a| a.device_id == p.device_id && a.role == p.role)
        }) {
            running.node.remove_peer(gone.device_id);
        }
        for peer in active
            .iter()
            .filter(|p| !running.peers.iter().any(|r| same(r, p)))
        {
            if let Err(e) = running.node.add_peer(peer.clone()) {
                self.notice = Some(e.to_string());
            }
        }
        running.peers = active.to_vec();
    }

    /// Shares, stops or re-shares folders when the settings or the audio
    /// plan changed (a folder whose devices, patterns or files changed is
    /// shared again; the engine keeps its index).
    fn update_folders(&mut self, settings: &SyncSettings) {
        if self.followed.as_ref() == Some(settings) {
            return;
        }
        // What is shared with an own device, a pause or the switch changed:
        // the next round says so to the other devices, at once.
        if self
            .followed
            .as_ref()
            .is_some_and(|f| f.devices != settings.devices || f.off != settings.off)
        {
            self.audio_due = true;
            self.pairs.merge_due = true;
            self.schedule.note(Why::Asked, Instant::now());
        }
        // What is shared with someone else changed: the cut is written in
        // the next round, which this asks for.
        if self
            .followed
            .as_ref()
            .is_some_and(|f| f.guests != settings.guests)
        {
            self.audio_due = true;
            self.schedule.note(Why::Asked, Instant::now());
        }
        let own = self.device_id();
        let (Some(running), Some(dir), Some(own)) = (&mut self.running, &self.config.dir, own)
        else {
            return;
        };
        let wanted = shares::configs(settings, dir, own, &self.audio);
        for gone in running
            .folders
            .iter()
            .filter(|f| !wanted.iter().any(|w| w.id == f.id))
        {
            running.engine.remove_folder(&gone.id);
        }
        for folder in wanted.iter().filter(|w| !running.folders.contains(w)) {
            if let Err(e) = share(&running.engine, folder) {
                self.error = Some(e);
            }
        }
        running.folders = wanted;
        self.followed = Some(settings.clone());
    }

    /// One node event: the devices' states, what reaching them says, a
    /// device asking to connect.
    fn node_event(
        &mut self,
        event: &NodeEvent,
        settings: &SyncSettings,
        now: Instant,
        wall: SystemTime,
    ) {
        if self.peers.node_event(event, wall) {
            self.schedule.note(Why::Connected, now);
        }
        if matches!(event, NodeEvent::Disconnected { .. })
            && let Some(path) = seen_path(&self.config)
        {
            self.peers.save_seen(&path);
        }
        self.reach.take(event, wall);
        self.heard_role(event);
        if let (
            NodeEvent::PendingDevice {
                device,
                name,
                address,
            },
            Some(own),
        ) = (event, self.device_id())
        {
            let request = pending::Request {
                id: *device,
                name: name.clone(),
                address: address.clone(),
                at: wall,
                said: self.roles_heard.get(device).copied(),
            };
            self.requests.heard(request, settings, own);
        }
        self.log.node_event(wall, event);
    }

    fn take_events(&mut self, settings: &SyncSettings, now: Instant) {
        let Some(running) = &self.running else {
            return;
        };
        let wall = SystemTime::now();
        let node_events: Vec<NodeEvent> = running.node.events().try_iter().collect();
        let sync_events: Vec<SyncEvent> = running.events.try_iter().collect();
        for event in &node_events {
            self.node_event(event, settings, now, wall);
        }
        for event in &sync_events {
            self.sync_event(event, now, wall);
        }
        self.peers.touch(wall);
    }

    /// One engine event: audio that arrived (or did not), lists of what
    /// others offer, folder errors.
    fn sync_event(&mut self, event: &SyncEvent, now: Instant, wall: SystemTime) {
        self.peers.sync_event(event, FOLDER_LIBRARY, wall);
        match event {
            SyncEvent::Pulled { folder, name, .. }
                if self.audio.arrived(folder, name).is_some() =>
            {
                if let Some(path) = self.audio.arrived(folder, name) {
                    let uid = name.split('/').next().unwrap_or_default().to_owned();
                    self.audio_arrived.push((path, uid));
                }
                self.transfers.arrive(
                    &shares::transfer_key(folder, name),
                    &crate::transfer_list::display_name(name),
                );
            }
            SyncEvent::PullFailed {
                folder,
                name,
                reason,
            } if self.audio.arrived(folder, name).is_some() => {
                self.transfers.fail(
                    &shares::transfer_key(folder, name),
                    &crate::transfer_list::display_name(name),
                    reason,
                );
            }
            SyncEvent::Pulled { folder, .. } if folder == FOLDER_CATALOG => {
                self.shared.clear();
                self.pairs.came = true;
            }
            SyncEvent::Pulled { .. } | SyncEvent::Removed { .. } => {
                // It may be a list of what someone offers.
                self.offered_read = None;
                self.schedule.note(Why::Arrived, now);
            }
            SyncEvent::FolderError { folder, reason } => {
                self.log.add(wall, format!("{folder}: {reason}"));
            }
            _ => {}
        }
    }

    /// An engine event as if the engine had sent it (tests of the app's side).
    #[cfg(test)]
    pub fn hear_sync(&mut self, event: &SyncEvent) {
        self.sync_event(event, Instant::now(), SystemTime::now());
    }

    /// Audio as if it were planned to come from another device into
    /// `folder` at `path` (tests of the app's side).
    #[cfg(test)]
    pub fn receive_audio(&mut self, peer: DeviceId, folder: &str, path: PathBuf) {
        self.audio.receive.push(shares::Receive {
            short: None,
            peer,
            name: String::new(),
            folder: folder.to_owned(),
            path,
            rules: Vec::new(),
            open: true,
            problem: None,
            share: false,
        });
    }

    /// Looks for new edits of the library (its journal), at most every
    /// [`PROBE`], never while a round holds the library.
    fn probe_library(&mut self, now: Instant) {
        if self.running.is_none()
            || self.schedule.running()
            || self
                .probed
                .is_some_and(|at| now.saturating_duration_since(at) < PROBE)
        {
            return;
        }
        self.probed = Some(now);
        let Some(lib) = &self.library else { return };
        let Ok(mut lib) = lib.try_lock() else { return };
        // (Nothing before the journal exists: the first round makes it.)
        let mark = fades_syncdata::db::unsynced(lib.sync_connection()).unwrap_or_default();
        if self.edits.look(mark, now) {
            self.schedule.note(Why::Edited, now);
        }
    }

    /// The app sleeps (`idle_sleep`) or moves its files, as `why` says in
    /// the log: called each beat until it answers.
    /// A round that runs finishes first (`None` meanwhile); then the node
    /// stops, with its dialling, discovery and browsing, and the devices
    /// show as not connected. The app does not tick while it sleeps; the
    /// first tick after it wakes starts the node again.
    pub fn pause(&mut self, why: &str) -> Option<Outcome> {
        let mut outcome = Outcome::default();
        self.end_round(&mut outcome);
        if self.round.is_some() {
            return None;
        }
        self.nearby_browse = None;
        if self.running.take().is_some() {
            self.peers.all_offline();
            self.transfers = crate::transfer_list::TransferList::default();
            self.reach = reach::Reach::default();
            self.log.add(SystemTime::now(), why);
        }
        Some(outcome)
    }

    /// The person asked for a round now.
    pub fn sync_now(&mut self) {
        self.schedule.note(Why::Asked, Instant::now());
    }

    /// Starts a round with the things the app took. Does nothing without a
    /// running node.
    pub fn start_round(
        &mut self,
        snapshot: items::Snapshot,
        settings: &SyncSettings,
        collections: &crate::collections::Collections,
        name: &str,
    ) {
        let agreed = settings.agreed();
        let settings = agreed.as_ref();
        let Some(running) = &self.running else {
            self.schedule.finished();
            return;
        };
        let (Ok(identity), Some(dir)) = (&self.identity, self.config.dir.clone()) else {
            self.schedule.finished();
            return;
        };
        let own_id = identity.device_id();
        let device = own_id.to_string();
        // Records and settings go to the chosen devices only; the others
        // get this library's list of playlists (written by every round).
        let chosen: Vec<DeviceId> = settings.active().into_iter().map(|(id, _)| id).collect();
        let transport = EngineTransport::new(Arc::clone(&running.engine), chosen.clone());
        let snapshot = Arc::new(snapshot);
        let library = match self.library() {
            Ok(lib) => lib,
            Err(e) => {
                self.error = Some(e);
                self.schedule.finished();
                return;
            }
        };
        let held = self.held_now(settings);
        self.pairs.saw = self.seen_now(settings);
        let takes = self.takes_now(settings);
        let left = scope::LeftHere::default();
        let scope_work = scope::ScopeWork::new(takes, collections)
            .giving(
                given::gives(settings, &held),
                given::shared_collections(settings, &held),
            )
            .offering(self.wanted_back(settings, &held))
            .telling(self.summary_extras(settings));
        // Not while the received music moves to another folder: what a
        // collection holds is in between.
        let scope_work = if self.move_view() == moving::MoveView::Busy {
            scope_work
        } else {
            scope_work.leaving(self.leave_job(settings, &held, &dir), &left)
        };
        let config = SyncConfig {
            device,
            device_name: self.name_for(name),
            library_root: library_root(&dir),
            settings_root: settings_root(&dir),
            backup_dir: safety_copies_dir(&dir),
            // The kinds given to any own device; each one passes over
            // the kinds not given to it.
            switches: given::written(settings),
            before: settings.settings,
            library: !chosen.is_empty(),
            wait: self.config.wait,
            identify: self.config.identify,
            scope: Some(Arc::new(scope_work)),
            catalog_root: Some(catalog_root(&dir)),
            shares: Shares {
                out: guest_folders::cuts(settings, &dir, own_id, &self.name_for(name)),
                receive: guest_folders::received(settings, &dir),
                mine: guest_folders::own_devices(settings),
                intake: back_folders::intakes(
                    settings,
                    &dir,
                    self.config.audio_dir.as_deref(),
                    std::mem::take(&mut self.confirmed_guest).as_deref(),
                ),
                back: back_folders::outs(settings, &dir, own_id),
            },
        };
        // What the others give is known only once their files are read.
        let store: Option<Arc<dyn SettingsStore>> =
            (!chosen.is_empty()).then(|| Arc::clone(&snapshot) as Arc<dyn SettingsStore>);
        let data = Arc::new(
            SyncData::new(config, library, Arc::new(transport), store).with_pacer(self.pacer()),
        );
        let (tx, rx) = channel();
        let options = RunOptions {
            confirmed: std::mem::take(&mut self.confirmed),
        };
        let handle = data.spawn(options, move |p| {
            let _ = tx.send(p);
        });
        self.round = Some(Round {
            handle,
            snapshot,
            progress: rx,
            left,
        });
    }

    fn end_round(&mut self, outcome: &mut Outcome) {
        let Some(round) = &self.round else { return };
        for p in round.progress.try_iter() {
            if let Progress::NeedsConfirm(plan) = &p {
                self.confirm = Some(plan.clone());
            }
            self.progress = Some(p);
        }
        if !round.handle.is_finished() {
            return;
        }
        let Some(round) = self.round.take() else {
            return;
        };
        self.schedule.finished();
        // This device's summary was written again.
        self.shared.clear();
        self.arrived.extend(round.snapshot.take());
        let left = std::mem::take(&mut *round.left.lock().unwrap_or_else(PoisonError::into_inner));
        self.audio_due = true;
        self.pairs.merge_due = true;
        // A guest's audio the intake linked, a name that changed: placed.
        self.placing.due = true;
        let mut imported = false;
        let text = match round.handle.join() {
            Ok(summary) => {
                imported = changed_library(&summary);
                outcome.library_changed = imported || left.moved > 0 || left.trashed > 0;
                self.log_intake(&summary.shares_back);
                self.error = None;
                summary_text(&summary)
            }
            Err(e) => {
                self.edits.round_failed(Instant::now());
                format!("Not finished: {e}")
            }
        };
        let at = SystemTime::now();
        self.log_left(&left, at);
        // What is kept for a playlist goes by the other device's edits of it,
        // which this round took in.
        if left.again || left.keeps && imported {
            self.schedule.note(Why::Arrived, Instant::now());
        }
        outcome.trashed = left.trashed > 0;
        self.pairs.left_waiting = left.waiting;
        self.removals_looked(&left);
        outcome.left_folders = left.folders;
        self.log.add(at, format!("Sync: {text}"));
        self.last_round = Some((at, text));
    }

    /// What following the tracks that left the shared collections did.
    fn log_left(&mut self, left: &leaving::Done, at: SystemTime) {
        if left.moved > 0 {
            let text = format!("{} files followed a shared collection", left.moved);
            self.log.add(at, text);
        }
        if left.trashed > 0 {
            let text = format!(
                "{} files went to the trash: removed from a shared collection",
                left.trashed
            );
            self.log.add(at, text);
        }
        if let Some(why) = &left.refused {
            self.log.add(at, format!("Not moved to the trash: {why}"));
        }
    }

    /// A line per guest whose changes were taken in or refused.
    fn log_intake(&mut self, reports: &[IntakeReport]) {
        for report in reports {
            let name = self.guest_name(&report.guest);
            for line in texts::intake_lines(report, &name) {
                self.log.add(SystemTime::now(), line);
            }
        }
    }

    /// The name given to a guest, else the start of its ID.
    pub(crate) fn guest_name(&self, id: &str) -> String {
        self.followed
            .iter()
            .flat_map(|s| &s.guests)
            .find(|g| DeviceId::parse(&g.id).is_ok_and(|d| d.to_string() == id))
            .map(|g| g.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.chars().take(7).collect())
    }

    /// Audio files the engine brought: added to the library, each joining
    /// the stand-in row of its track when there is one.
    fn add_arrived_audio(&mut self, outcome: &mut Outcome) {
        if self.audio_arrived.is_empty() || self.schedule.running() {
            return;
        }
        let Some(lib) = &self.library else { return };
        let Ok(mut lib) = lib.try_lock() else { return };
        for (path, uid) in std::mem::take(&mut self.audio_arrived) {
            if !path.is_file() || Self::already_here(&lib, &uid, &path) {
                continue;
            }
            self.placing.due = true;
            let text = path.to_string_lossy();
            // Its track is named by its folder: the stand-in takes the file.
            match fades_syncdata::link_file(&mut lib, &uid, &text) {
                Ok(true) => {
                    outcome.library_changed = true;
                    continue;
                }
                Ok(false) => {}
                Err(e) => log::warn!("fades sync: {}: {e}", path.display()),
            }
            let known = lib.track_by_path(&text).ok().flatten();
            let added = known.map_or_else(|| lib.add_file(&path), |row| Ok(row.id));
            match added.and_then(|id| lib.track_uid(id)) {
                Ok(_) => outcome.library_changed = true,
                Err(e) => log::warn!("fades sync: {}: {e}", path.display()),
            }
        }
        if let Err(e) = fades_syncdata::relink_library(&mut lib) {
            log::warn!("fades sync: relink: {e}");
        }
    }

    /// The person said yes to the removal the last round stopped at.
    pub fn confirm(&mut self) {
        if let Some(plan) = self.confirm.take() {
            // A yes to a guest's removal is not a yes to the own devices'.
            match plan.friend {
                Some(guest) => self.confirmed_guest = Some(guest),
                None => self.confirmed = true,
            }
            self.schedule.note(Why::Asked, Instant::now());
        }
    }

    /// The removal a round stopped at, while it waits for an answer.
    pub fn view_plan(&self) -> Option<ImportPlan> {
        self.confirm.clone()
    }

    /// The person said no: nothing is removed; the question comes back at
    /// the next round that would remove it.
    pub fn decline(&mut self) {
        self.confirm = None;
    }

    /// The settings that arrived, to put in now (once), and where the copy
    /// of what they replace goes.
    pub fn take_arrived(&mut self) -> (Vec<items::Arrived>, Option<PathBuf>) {
        (
            std::mem::take(&mut self.arrived),
            self.config.things_backup.clone(),
        )
    }

    /// What became of the settings that arrived: kept for the next round, so
    /// that it is not taken for an edit (also after a restart).
    pub fn note_seen(&self, seen: &[fades_syncdata::Seen]) {
        let Some(root) = &self.seen_root else { return };
        if let Err(e) = fades_syncdata::settings::add_seen(root, seen) {
            log::warn!("fades sync: what became of the settings is not kept: {e}");
        }
    }

    /// Settings as if a round had brought them (tests of the app's side).
    #[cfg(test)]
    pub fn arrive(&mut self, changes: Vec<fades_syncdata::Change>, backup: PathBuf) {
        let arrived = changes
            .into_iter()
            .map(|change| items::Arrived { change, held: None })
            .collect();
        self.arrive_from(arrived, backup, None);
    }

    /// The same from a round whose settings folder is `root`.
    #[cfg(test)]
    pub fn arrive_from(
        &mut self,
        arrived: Vec<items::Arrived>,
        backup: PathBuf,
        root: Option<PathBuf>,
    ) {
        self.arrived.extend(arrived);
        self.config.things_backup = Some(backup);
        self.seen_root = root;
    }

    /// The LAN addresses of the devices connected directly now, for Link's
    /// discovery (see [`Peers::link_ips`]).
    pub fn link_peers(&self) -> Vec<std::net::IpAddr> {
        self.peers.link_ips()
    }

    /// A node event as if the network had brought it (tests of the app's side).
    #[cfg(test)]
    pub fn hear(&mut self, event: &NodeEvent) {
        self.peers.node_event(event, SystemTime::now());
        self.heard_role(event);
    }

    /// A greeting says how the device lists this one: kept (a greeting that
    /// says nothing, from an earlier version, changes nothing).
    fn heard_role(&mut self, event: &NodeEvent) {
        if let NodeEvent::Greeted { peer, role } = event
            && let Some(role) = guests::Role::from_word(role)
        {
            self.roles_heard.insert(*peer, role);
        }
    }

    /// The settings with how the devices that greeted this one list it
    /// (see `roles`); `None` when nothing changes. The app puts them in, as
    /// for the learned names.
    pub fn learned_roles(&self, settings: &SyncSettings) -> Option<SyncSettings> {
        settings.with_peer_roles(|id| {
            DeviceId::parse(id)
                .ok()
                .and_then(|id| self.roles_heard.get(&id).copied())
        })
    }

    /// Device `id`'s list of playlists and collections, as if it had come
    /// (tests; the host needs a folder).
    #[cfg(test)]
    pub fn hear_catalog(&mut self, id: &str, summary: &fades_syncdata::Summary) {
        let dir = self.config.dir.clone().expect("a folder");
        fades_syncdata::scope_file::write_summary(&catalog_root(&dir), id, summary)
            .expect("written");
        self.shared.clear();
    }

    /// The progress of device `id`'s card, as if it had been worked out
    /// (tests): what is left, and the bytes of a folder that came and went lately.
    #[cfg(test)]
    pub fn hear_progress(&mut self, id: &str, reading: overall::Reading, moved: (&str, u64, u64)) {
        self.traffic.show(id, reading, moved);
    }

    /// A device asking to connect, as if the network had brought it (tests).
    #[cfg(test)]
    pub fn hear_request(&mut self, event: &NodeEvent, settings: &SyncSettings) {
        self.node_event(event, settings, Instant::now(), SystemTime::now());
    }

    /// The oldest device asking to connect, while it waits for an answer.
    pub fn request(&self) -> Option<pending::Request> {
        self.requests.first().cloned()
    }

    /// The person answered about the device `id` that asked to connect; the
    /// settings to keep come back for Accept and Reject. Nothing is ever
    /// accepted without this call.
    pub fn answer_request(
        &mut self,
        id: DeviceId,
        answer: pending::Answer,
        settings: &SyncSettings,
    ) -> Option<SyncSettings> {
        let own = self.device_id()?;
        let said = match answer {
            pending::Answer::Accept(guests::Role::Me) => "Accepted",
            pending::Answer::Accept(guests::Role::Someone) => "Accepted as someone else's:",
            pending::Answer::Reject => "Rejected",
            pending::Answer::Ignore => "Set aside until Fades restarts:",
        };
        self.log
            .add(SystemTime::now(), format!("{said} {}", id.short_text()));
        match self.requests.answer(id, answer, settings, own) {
            Ok(next) => next,
            Err(why) => {
                self.notice = Some(why);
                None
            }
        }
    }

    /// Adds a line to the page's log (what the person did there).
    pub fn note(&mut self, text: impl AsRef<str>) {
        self.log.add(SystemTime::now(), text);
    }

    /// The page's log.
    pub fn log(&self) -> &logbook::Logbook {
        &self.log
    }

    /// New audio lines go into the log once each (not every count).
    fn log_audio(&mut self, lines: &[shares::AudioProgress]) {
        let at = SystemTime::now();
        for line in lines {
            let known = self.audio_lines.iter().any(|a| {
                a.device == line.device
                    && (a.line == line.line || (a.total == line.total && a.total > 0))
            });
            if !known {
                let short = DeviceId::parse(&line.device)
                    .map_or_else(|_| String::new(), |d| d.short_text());
                self.log.add(at, format!("{short}: {}", line.line));
            }
        }
    }

    /// The settings with the names the connected devices announced, where
    /// the person gave none (see `settings::learned_name`); `None` when
    /// nothing changes. The app puts them in, so they are saved.
    pub fn learned_names(&self, settings: &SyncSettings) -> Option<SyncSettings> {
        settings.with_learned_names(|id| {
            DeviceId::parse(id)
                .ok()
                .and_then(|id| self.peers.announced(id))
        })
    }

    /// The settings without the removed guests that have been told by now
    /// that nothing is shared any more; `None` when there are none. The app
    /// puts them in, as for the learned names.
    pub fn farewells_done(
        &mut self,
        settings: &SyncSettings,
        now: Instant,
    ) -> Option<SyncSettings> {
        if !settings.guests.iter().any(Guest::leaving)
            || self.schedule.running()
            || self
                .farewell_checked
                .is_some_and(|at| now.saturating_duration_since(at) < PROBE)
        {
            return None;
        }
        self.farewell_checked = Some(now);
        let (Some(running), Some(dir), Some(own)) =
            (&self.running, &self.config.dir, self.device_id())
        else {
            return None;
        };
        let mut next = settings.clone();
        next.guests.retain(|g| {
            !g.leaving()
                || !DeviceId::parse(&g.id)
                    .is_ok_and(|id| guest_folders::told(&running.engine, dir, own, id))
        });
        (next.guests.len() != settings.guests.len()).then_some(next)
    }

    /// Reads what the guests offer (every [`PROBE`], and when something
    /// arrived), and settles what needs no question. The settings to keep
    /// when that changes them; `None` otherwise.
    pub fn follow_offers(&mut self, settings: &SyncSettings, now: Instant) -> Option<SyncSettings> {
        if self.schedule.running()
            || self
                .offered_read
                .is_some_and(|at| now.saturating_duration_since(at) < PROBE)
        {
            return None;
        }
        let dir = self.config.dir.clone()?;
        // A device whose roles differ is offered from like a guest.
        let read: Vec<(String, Vec<ManifestList>)> = settings
            .agreed()
            .listed_guests()
            .filter_map(|g| {
                let host = DeviceId::parse(&g.id).ok()?;
                let from = guest_folders::in_dir(&dir, host);
                let offer = share_in::read_offer(&from, &host.to_string())?;
                Some((g.id.clone(), offer.lists))
            })
            .collect();
        let mut next = settings.clone();
        if !read.is_empty() {
            let lib = self
                .library()
                .map_err(|e| log::warn!("fades sync: {e}"))
                .ok()?;
            // Busy: looked at again at the next frame.
            let mut lib = lib.try_lock().ok()?;
            for (id, lists) in &read {
                let keys: Vec<String> = lists.iter().map(|l| l.key.clone()).collect();
                let host = DeviceId::parse(id).ok()?.to_string();
                let held = share_in::held(lib.sync_connection(), &host, &keys)
                    .map_err(|e| log::warn!("fades sync: shared playlists: {e}"))
                    .ok()?;
                for g in next.guests.iter_mut().filter(|g| g.id == *id) {
                    *g = offers::reconciled(g, lists, &held);
                }
            }
        }
        self.offered = read.into_iter().collect();
        self.offered_read = Some(now);
        (next != *settings).then_some(next)
    }

    /// The next thing a guest offers that waits for a yes or no.
    pub fn offer(&self, settings: &SyncSettings) -> Option<offers::Offer> {
        offers::waiting(&settings.agreed(), &self.offered)
    }

    /// One listed device (an own one or a guest) as the screen shows it.
    fn device_view(
        &self,
        (id, name, paused, address): (&str, &str, bool, &str),
        guest: Option<guests::Guest>,
    ) -> DeviceView {
        let parsed = DeviceId::parse(id).ok();
        let state = parsed.map_or_else(DeviceState::default, |id| self.peers.get(id));
        let why = match parsed {
            Some(id) if self.running.is_some() && !paused && state.link == peers::Link::Offline => {
                self.reach
                    .device_lines(id, &self.network, self.config.ios, SystemTime::now())
            }
            _ => Vec::new(),
        };
        let name = if name.is_empty() {
            state.announced.clone()
        } else {
            name.to_owned()
        };
        let theirs = guest.as_ref().map_or_else(Vec::new, |g| {
            offers::theirs(g, self.offered.get(&g.id).map_or(&[], Vec::as_slice))
        });
        DeviceView {
            theirs,
            roles_differ: None,
            id: id.to_owned(),
            name,
            paused,
            address: address.to_owned(),
            state,
            why,
            guest,
        }
    }

    pub fn view(&self, settings: &SyncSettings) -> View {
        let devices =
            settings
                .devices
                .iter()
                .map(|d| self.device_view((&d.id, &d.name, d.paused, &d.address), None))
                .chain(settings.listed_guests().map(|g| {
                    self.device_view((&g.id, &g.name, g.paused, &g.address), Some(g.clone()))
                }))
                .map(|d| DeviceView {
                    roles_differ: settings.roles_differ(&d.id),
                    ..d
                })
                .collect::<Vec<DeviceView>>();
        let connected = devices
            .iter()
            .filter(|d| !d.paused && d.state.link != peers::Link::Offline)
            .count();
        View {
            ios: self.config.ios,
            id: self
                .identity
                .as_ref()
                .map(|i| i.device_id().to_string())
                .map_err(Clone::clone),
            devices,
            running: self.running.is_some(),
            listen_port: self.running.as_ref().and_then(|r| r.node.listen_port()),
            progress: self.progress.clone(),
            round: self.round.is_some(),
            last_round: self.last_round.clone(),
            confirm: self.confirm.clone(),
            error: self.error.clone(),
            this_device: if self.running.is_some() {
                self.reach
                    .this_device_lines(&self.network, SystemTime::now())
            } else {
                Vec::new()
            },
            audio: if self.running.is_some() {
                self.audio_lines.clone()
            } else {
                Vec::new()
            },
            // Emptied whenever the node stops.
            transfers: self.transfers.clone(),
            moving: self.traffic.shown(),
            connected,
            requests: self.requests.waiting().to_vec(),
            waiting: self
                .wifi
                .waiting
                .then_some("Waiting for Wi-Fi: cellular data is off for Sync."),
        }
    }

    /// Whether the screen is to be kept on: a phone or tablet transferring,
    /// with its switch on.
    pub fn keeps_awake(&self, settings: &SyncSettings) -> bool {
        self.config.ios && settings.mobile.keep_awake && self.transferring()
    }

    /// A phone or a tablet.
    pub fn on_mobile(&self) -> bool {
        self.config.ios
    }

    /// As if on a phone or a tablet, or not (tests).
    #[cfg(test)]
    pub fn pretend_mobile(&mut self, on: bool) {
        self.config.ios = on;
    }

    /// Audio files move with another device now.
    pub fn copying_audio(&self) -> bool {
        self.traffic.copying_audio()
    }

    /// Something is on its way: a round runs, or audio files are coming.
    pub fn transferring(&self) -> bool {
        self.running.is_some()
            && (self.round.is_some() || self.audio_lines.iter().any(|a| a.have < a.total))
    }

    /// Nothing of it works on the files now: no round, nothing that is being
    /// put in its place, and no folder still to join its collection.
    pub fn files_at_rest(&self) -> bool {
        self.round.is_none()
            && self.placing.running.is_none()
            && self.placing.joined.is_empty()
            && !self.moving.state.works()
    }

    /// What it remembers of the files shared (`removals`).
    pub fn leaving_file(&self) -> Option<PathBuf> {
        self.config.dir.as_deref().map(removals::state_file)
    }

    /// A round is running.
    pub fn busy(&self) -> bool {
        self.round.is_some()
    }

    /// Stops everything (the app is closing).
    pub fn shutdown(&mut self) {
        use crate::bounded::{QUIT_WAIT, run_within};
        if let Some(round) = self.round.take() {
            round.handle.cancel();
            run_within("sync round", QUIT_WAIT, move || {
                drop(round.handle.join());
            });
        }
        self.end_placing();
        self.peers.touch(SystemTime::now());
        if let Some(path) = seen_path(&self.config) {
            self.peers.save_seen(&path);
        }
        if let Some(running) = self.running.take() {
            run_within("sync node", QUIT_WAIT, move || drop(running));
        }
    }
}

impl Drop for SyncHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Whether a round changed rows of the library.
fn changed_library(summary: &SyncSummary) -> bool {
    if summary
        .shares_back
        .iter()
        .any(IntakeReport::changed_library)
    {
        return true;
    }
    matches!(&summary.import, Some(ImportOutcome::Applied(r)) if r.registers_changed > 0)
        || summary.export.sounds.taken > 0
        || summary
            .shares_in
            .iter()
            .any(|o| {
                matches!(o, ImportOutcome::Applied(r) if r.registers_changed > 0 || r.shares_changed)
            })
}

/// A round in a few words.
pub(crate) fn summary_text(summary: &SyncSummary) -> String {
    match &summary.import {
        Some(ImportOutcome::Applied(r)) if r.registers_changed > 0 => {
            format!("{} changes taken in", r.registers_changed)
        }
        Some(ImportOutcome::NeedsConfirm(_)) => "Waiting for your answer".to_owned(),
        _ if summary.settings_changes > 0 => {
            format!("{} settings taken in", summary.settings_changes)
        }
        _ => "Up to date".to_owned(),
    }
}

#[cfg(test)]
mod tests;
