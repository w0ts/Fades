//! The two-way sync engine: a [`ConnectionHandler`] that keeps folders in
//! step with the peers of a [`crate::Node`]. It exchanges indexes (full the
//! first time, only what changed after a reconnect), keeps real per-file
//! version vectors, reports conflicts to a caller-supplied
//! [`ConflictResolver`], serves block requests and pulls what the peers have
//! newer through a verified, resumable pipeline (temporary file, SHA-256 per
//! block, atomic rename, modification time set). A scanner thread of the
//! engine finds local changes (size and time first, then hashes).
//!
//! ```no_run
//! use std::sync::Arc;
//! use fades_bep::engine::{ConflictCopyResolver, EngineConfig, FolderConfig, SyncEngine};
//! use fades_bep::state::FileState;
//! # fn demo(identity: fades_bep::Identity, dir: &std::path::Path) -> fades_bep::Result<()> {
//! let engine = SyncEngine::new(
//!     identity.device_id(),
//!     Arc::new(FileState::new(dir.join("sync-state"))),
//!     Arc::new(ConflictCopyResolver),
//!     EngineConfig::new("My Mac"),
//! );
//! engine.add_folder(FolderConfig::new("fades-library", dir.join("library")))?;
//! // let node = Node::start(config, engine.clone())?;   // engine is the handler
//! # Ok(()) }
//! ```

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use crate::config::CancelToken;
use crate::device_id::DeviceId;
use crate::folder::Folder;
pub use crate::folder::FolderConfig;
pub use crate::folder_scan::ScanReport;
use crate::node::{ConnectionHandler, PeerConnection};
use crate::proto::{self, Compression, Device, FileInfo, FileInfoType};
use crate::state::StateStore;
use crate::{Error, Result};

/// How a conflict is settled. The engine acts on the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Our version wins: its vector is raised above both, so the peers take it.
    KeepLocal,
    /// The peer's version wins: ours is overwritten (or deleted).
    TakeRemote,
    /// Our version is copied to `name.sync-conflict-<date>-<device>.ext`, then
    /// the peer's is taken.
    KeepBoth,
    /// The app merged the two: these bytes become the file, with a vector
    /// above both.
    Merged(Vec<u8>),
    /// Do nothing now. The other device is expected to settle it (the
    /// deterministic default rule: the older edit yields).
    Defer,
}

/// One side of a conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMeta {
    pub deleted: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_s: i64,
    pub modified_ns: i32,
    /// The short ID of the device that changed it last.
    pub modified_by: u64,
    /// The version vector as (device short ID, counter) pairs.
    pub version: Vec<(u64, u64)>,
}

impl FileMeta {
    pub(crate) fn of(info: &FileInfo) -> Self {
        Self {
            deleted: info.deleted,
            is_dir: info.r#type == FileInfoType::Directory as i32,
            size: u64::try_from(info.size).unwrap_or(0),
            modified_s: info.modified_s,
            modified_ns: info.modified_ns,
            modified_by: info.modified_by,
            version: info.version.as_ref().map_or_else(Vec::new, |v| {
                v.counters.iter().map(|c| (c.id, c.value)).collect()
            }),
        }
    }
}

/// Both devices changed `name` without knowing of each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub folder: String,
    pub name: String,
    pub local: FileMeta,
    pub remote: FileMeta,
    pub remote_device: DeviceId,
    /// Where our copy is on disk.
    pub local_path: PathBuf,
    /// Our own device's short ID (to tell the sides apart in `modified_by`).
    pub local_device: u64,
}

/// Decides conflicts. Runs on a connection's thread: keep it quick.
pub trait ConflictResolver: Send + Sync + fmt::Debug {
    fn resolve(&self, conflict: &Conflict) -> Resolution;
}

/// The default: a deleted-versus-changed conflict keeps the change; otherwise
/// the newer edit wins (ties go to the higher device ID, the same on both
/// sides), and the loser's device keeps a conflict copy of its version.
#[derive(Debug, Default, Clone, Copy)]
pub struct ConflictCopyResolver;

impl ConflictResolver for ConflictCopyResolver {
    fn resolve(&self, c: &Conflict) -> Resolution {
        if c.remote.deleted {
            return Resolution::KeepLocal;
        }
        let key = |m: &FileMeta| (m.modified_s, m.modified_ns, m.modified_by);
        if key(&c.remote) > key(&c.local) {
            Resolution::KeepBoth
        } else {
            Resolution::Defer
        }
    }
}

/// What the engine reports, in plain words through [`SyncEvent::message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEvent {
    Scanned {
        folder: String,
        changed: usize,
    },
    FolderError {
        folder: String,
        reason: String,
    },
    Pulled {
        folder: String,
        name: String,
        bytes: u64,
    },
    Removed {
        folder: String,
        name: String,
    },
    PullFailed {
        folder: String,
        name: String,
        reason: String,
    },
    Skipped {
        folder: String,
        name: String,
        reason: String,
    },
    Conflict {
        folder: String,
        name: String,
        how: String,
    },
    /// Nothing left to fetch from this peer for the folder.
    UpToDate {
        folder: String,
        peer: DeviceId,
    },
}

impl SyncEvent {
    pub fn message(&self) -> String {
        match self {
            Self::Scanned { folder, changed } => format!("{folder}: {changed} local changes found"),
            Self::FolderError { folder, reason } => format!("{folder}: {reason}"),
            Self::Pulled { folder, name, .. } => format!("{folder}: received {name}"),
            Self::Removed { folder, name } => format!("{folder}: removed {name}"),
            Self::PullFailed {
                folder,
                name,
                reason,
            } => {
                format!("{folder}: could not receive {name}: {reason}")
            }
            Self::Skipped {
                folder,
                name,
                reason,
            } => {
                format!("{folder}: left out {name}: {reason}")
            }
            Self::Conflict { folder, name, how } => format!("{folder}: conflict on {name}: {how}"),
            Self::UpToDate { folder, peer } => {
                format!("{folder}: up to date with {}", peer.short_text())
            }
        }
    }
}

type Listener = Arc<dyn Fn(SyncEvent) + Send + Sync>;

#[derive(Clone)]
pub struct EngineConfig {
    /// The name announced for this device.
    pub device_name: String,
    /// How often the scanner looks at each folder.
    pub rescan_interval: Duration,
    /// Block requests in flight per connection.
    pub window_requests: usize,
    /// Files fetched at the same time per folder and connection.
    pub max_active_files: usize,
    /// The index is written out at most this often.
    pub save_gap: Duration,
    /// A pull round that would need more than this many bytes is refused.
    pub max_pull_bytes: u64,
    /// How long a failed file waits before it is tried again.
    pub retry_after: Duration,
    /// Ask the peer to compress file data too (index messages are always
    /// compressed). Costs CPU on both sides; worth it on slow links.
    pub compress_data: bool,
    pub on_event: Option<Listener>,
    /// Taken before each piece of work: a folder's scan, a message of a
    /// peer and what follows it (see `pace`). `None`: never paced.
    pub pacer: Option<crate::pace::Pacer>,
}

impl EngineConfig {
    pub fn new(device_name: impl Into<String>) -> Self {
        Self {
            device_name: device_name.into(),
            rescan_interval: Duration::from_secs(60),
            window_requests: 16,
            max_active_files: 8,
            save_gap: Duration::from_secs(2),
            max_pull_bytes: 1 << 40,
            retry_after: Duration::from_secs(5),
            compress_data: false,
            on_event: None,
            pacer: None,
        }
    }

    /// The engine with its work taken at the pace of `pacer`.
    #[must_use]
    pub fn with_pacer(mut self, pacer: crate::pace::Pacer) -> Self {
        self.pacer = Some(pacer);
        self
    }

    #[must_use]
    pub fn on_event(mut self, f: impl Fn(SyncEvent) + Send + Sync + 'static) -> Self {
        self.on_event = Some(Arc::new(f));
        self
    }
}

impl fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineConfig")
            .field("device_name", &self.device_name)
            .field("rescan_interval", &self.rescan_interval)
            .finish_non_exhaustive()
    }
}

/// A snapshot of one folder for the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderStatus {
    pub id: String,
    pub index_id: u64,
    pub max_sequence: i64,
    /// Live (not deleted) files, and their total size.
    pub files: usize,
    pub bytes: u64,
    pub directories: usize,
}

/// What a folder still has to fetch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Need {
    pub files: usize,
    pub bytes: u64,
}

pub struct SyncEngine {
    pub(crate) me: DeviceId,
    pub(crate) store: Arc<dyn StateStore>,
    pub(crate) resolver: Arc<dyn ConflictResolver>,
    pub(crate) cfg: EngineConfig,
    folders: Mutex<Vec<Arc<Folder>>>,
    generation: AtomicU64,
    pub(crate) cancel: CancelToken,
    /// The block bytes moved with each peer.
    pub(crate) traffic: crate::traffic::Traffic,
}

impl fmt::Debug for SyncEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SyncEngine({})", self.me)
    }
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.cancel.cancel();
        let _ = self.flush();
    }
}

impl SyncEngine {
    /// Creates the engine and starts its scanner thread (it ends when the
    /// engine is dropped or [`SyncEngine::stop`] is called).
    pub fn new(
        me: DeviceId,
        store: Arc<dyn StateStore>,
        resolver: Arc<dyn ConflictResolver>,
        cfg: EngineConfig,
    ) -> Arc<Self> {
        let engine = Arc::new(Self {
            me,
            store,
            resolver,
            cfg,
            folders: Mutex::new(Vec::new()),
            generation: AtomicU64::new(1),
            cancel: CancelToken::new(),
            traffic: crate::traffic::Traffic::default(),
        });
        let weak: Weak<Self> = Arc::downgrade(&engine);
        let cancel = engine.cancel.clone();
        // The thread only holds the engine while it works, so dropping the
        // last handle ends it.
        let spawned = std::thread::Builder::new()
            .name("bep-scanner".into())
            .spawn(move || {
                while !cancel.is_cancelled() {
                    let Some(engine) = weak.upgrade() else { return };
                    engine.scan_due();
                    drop(engine);
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
        if let Err(e) = spawned {
            engine.emit(SyncEvent::FolderError {
                folder: String::new(),
                reason: format!("could not start the scanner: {e}"),
            });
        }
        engine
    }

    /// Stops the scanner and writes the index out.
    pub fn stop(&self) {
        self.cancel.cancel();
        let _ = self.flush();
    }

    pub(crate) fn emit(&self, event: SyncEvent) {
        if let Some(listener) = &self.cfg.on_event {
            listener(event);
        }
    }

    fn list(&self) -> Vec<Arc<Folder>> {
        self.folders
            .lock()
            .map_or_else(|_| Vec::new(), |f| f.clone())
    }

    pub(crate) fn find_folder(&self, id: &str) -> Option<Arc<Folder>> {
        self.list().into_iter().find(|f| f.cfg.id == id)
    }

    /// Adds a folder (or replaces the one with the same ID) while running:
    /// connected peers hear about it at once. The index saved for it before
    /// is loaded.
    pub fn add_folder(&self, cfg: FolderConfig) -> Result<()> {
        let folder = Arc::new(Folder::open(cfg, self.me, self.store.as_ref())?);
        if let Ok(mut list) = self.folders.lock() {
            match list.iter_mut().find(|f| f.cfg.id == folder.cfg.id) {
                Some(slot) => {
                    let _ = slot.save(self.store.as_ref(), Duration::ZERO, true);
                    *slot = folder;
                }
                None => list.push(folder),
            }
            // Before the list is let go: whoever finds the folder in it also
            // sees that the peers have not heard of it yet.
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Stops syncing a folder (its files and its saved index stay).
    pub fn remove_folder(&self, id: &str) {
        if let Ok(mut list) = self.folders.lock()
            && let Some(at) = list.iter().position(|f| f.cfg.id == id)
        {
            let _ = list[at].save(self.store.as_ref(), Duration::ZERO, true);
            list.remove(at);
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn folder_configs(&self) -> Vec<FolderConfig> {
        self.list().iter().map(|f| f.cfg.clone()).collect()
    }

    pub fn status(&self, id: &str) -> Option<FolderStatus> {
        let folder = self.find_folder(id)?;
        Some(folder.with_db(|db| {
            let live = db.files.values().filter(|f| !f.deleted);
            let (mut files, mut bytes, mut directories) = (0, 0u64, 0);
            for f in live {
                if f.r#type == FileInfoType::Directory as i32 {
                    directories += 1;
                } else {
                    files += 1;
                    bytes += u64::try_from(f.size).unwrap_or(0);
                }
            }
            FolderStatus {
                id: id.to_string(),
                index_id: db.index_id,
                max_sequence: db.max_sequence,
                files,
                bytes,
                directories,
            }
        }))
    }

    /// Scans a folder now (the scanner also does it every
    /// `rescan_interval`) and returns what changed. A receive-only folder
    /// never announces local changes, so it is not scanned.
    /// What is kept of a peer's index for a folder: its index ID and the
    /// highest sequence taken from it. `None` when nothing is known.
    pub fn peer_progress(&self, id: &str, peer: DeviceId) -> Option<(u64, i64)> {
        let folder = self.find_folder(id)?;
        folder.with_db(|db| db.peers.get(&peer).map(|v| (v.index_id, v.max_sequence)))
    }

    /// The block bytes received from and sent to `peer` since the engine
    /// started, over all its connections and folders (cheap: for a screen
    /// that works out speeds from it).
    pub fn transferred(&self, peer: DeviceId) -> crate::traffic::Transferred {
        self.traffic.read(peer)
    }

    /// [`SyncEngine::transferred`], folder by folder (by folder ID).
    pub fn transferred_by_folder(
        &self,
        peer: DeviceId,
    ) -> std::collections::BTreeMap<String, crate::traffic::Transferred> {
        self.traffic.by_folder(peer)
    }

    /// Whether `peer` said it holds the file `name` of the folder as this
    /// device has it now.
    pub fn peer_has(&self, id: &str, name: &str, peer: DeviceId) -> bool {
        let Some(folder) = self.find_folder(id) else {
            return false;
        };
        folder.with_db(|db| {
            let theirs = db.peers.get(&peer).and_then(|view| view.files.get(name));
            db.files
                .get(name)
                .zip(theirs)
                .is_some_and(|(mine, theirs)| {
                    theirs.deleted == mine.deleted && theirs.version == mine.version
                })
        })
    }

    /// What the peers offer of a folder that this device has not got yet:
    /// files and bytes, the folder's ignore patterns applied (or `ignore`
    /// instead, to ask what other patterns would let in). Deletions are not
    /// counted. `None` for a folder that is not shared.
    pub fn needed(&self, id: &str, ignore: Option<&[String]>) -> Option<Need> {
        self.with_wanted(id, ignore, |wanted| Need {
            files: wanted.len(),
            bytes: wanted.values().sum(),
        })
    }

    /// The files [`SyncEngine::needed`] counts, by name with their size,
    /// sorted by name: what is still to come of a folder, with its own
    /// ignore patterns. `None` for a folder that is not shared.
    pub fn needed_files(&self, id: &str) -> Option<Vec<(String, u64)>> {
        self.with_wanted(id, None, |wanted| {
            let mut files: Vec<(String, u64)> = wanted
                .iter()
                .map(|(name, size)| ((*name).to_owned(), *size))
                .collect();
            files.sort();
            files
        })
    }

    /// Gives `f` the files the peers offer of a folder that this device
    /// has not got yet, by name with their largest size (see `needed`).
    fn with_wanted<R>(
        &self,
        id: &str,
        ignore: Option<&[String]>,
        f: impl FnOnce(&HashMap<&str, u64>) -> R,
    ) -> Option<R> {
        let folder = self.find_folder(id)?;
        let other = ignore.map(crate::ignore::Ignore::parse);
        let rules = other.as_ref().unwrap_or(&folder.ignore);
        Some(folder.with_db(|db| {
            let mut wanted: HashMap<&str, u64> = HashMap::new();
            for view in db.peers.values() {
                for r in view.files.values() {
                    let is_dir = r.r#type == FileInfoType::Directory as i32;
                    if r.deleted
                        || is_dir
                        || rules.is_ignored(&r.name, false)
                        || crate::needs::decide(r, db.files.get(&r.name))
                            == crate::needs::Decision::Skip
                    {
                        continue;
                    }
                    let size = u64::try_from(r.size).unwrap_or(0);
                    let slot = wanted.entry(r.name.as_str()).or_insert(0);
                    *slot = (*slot).max(size);
                }
            }
            f(&wanted)
        }))
    }

    /// The live files this device holds in a folder (for a receive-only
    /// folder: the ones that arrived), by name.
    pub fn local_files(&self, id: &str) -> Vec<String> {
        self.find_folder(id).map_or_else(Vec::new, |folder| {
            folder.with_db(|db| {
                let mut names: Vec<String> = db
                    .files
                    .values()
                    .filter(|f| !f.deleted && f.r#type == FileInfoType::File as i32)
                    .map(|f| f.name.clone())
                    .collect();
                names.sort();
                names
            })
        })
    }

    /// Forgets the files `names` of a folder this device holds (they were
    /// removed or moved away by the app): with no record of them left, a
    /// receive-only folder, which is never scanned, fetches them again when
    /// its patterns let them in. Names not held are ignored.
    pub fn forget(&self, id: &str, names: &[String]) {
        if let Some(folder) = self.find_folder(id) {
            folder.with_db(|db| {
                for name in names {
                    if db.files.remove(name).is_some() {
                        db.dirty = true;
                    }
                }
            });
            let _ = folder.save(self.store.as_ref(), Duration::ZERO, true);
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn rescan(&self, id: &str) -> Result<ScanReport> {
        let folder = self
            .find_folder(id)
            .ok_or_else(|| Error::Config(format!("no folder \"{id}\"")))?;
        self.scan_folder(&folder)
    }

    fn scan_folder(&self, folder: &Folder) -> Result<ScanReport> {
        if folder.cfg.kind == proto::FolderType::ReceiveOnly {
            return Ok(ScanReport::default());
        }
        let report = folder.scan(&self.cancel)?;
        if !report.changed.is_empty() {
            self.emit(SyncEvent::Scanned {
                folder: folder.cfg.id.clone(),
                changed: report.changed.len(),
            });
        }
        folder.save(self.store.as_ref(), self.cfg.save_gap, false)?;
        Ok(report)
    }

    fn scan_due(&self) {
        for folder in self.list() {
            // Whatever a pull, a delete or an index changed is written within
            // `save_gap`, scan or not: before, a file received just before a
            // crash had no record on restart, came back as a new local file
            // and beat the peer's later deletion (seen against the other
            // program on 2026-12-08).
            let _ = folder.save(self.store.as_ref(), self.cfg.save_gap, false);
            let due = folder
                .last_scan
                .lock()
                .is_ok_and(|t| t.is_none_or(|t| t.elapsed() >= self.cfg.rescan_interval));
            if !due || folder.cfg.kind == proto::FolderType::ReceiveOnly {
                continue;
            }
            let turn = self.turn();
            let scanned = self.scan_folder(&folder);
            drop(turn);
            if let Err(e) = scanned {
                if !matches!(e, Error::Cancelled) {
                    self.emit(SyncEvent::FolderError {
                        folder: folder.cfg.id.clone(),
                        reason: e.to_string(),
                    });
                }
                if let Ok(mut t) = folder.last_scan.lock() {
                    *t = Some(std::time::Instant::now());
                }
            }
            let _ = folder.save(self.store.as_ref(), self.cfg.save_gap, false);
        }
    }

    /// A turn of the application's pace, held for one piece of work.
    pub(crate) fn turn(&self) -> Option<Box<dyn std::any::Any>> {
        crate::pace::turn(self.cfg.pacer.as_ref())
    }

    /// Writes every changed index out now.
    pub fn flush(&self) -> Result<()> {
        let mut first = None;
        for folder in self.list() {
            if let Err(e) = folder.save(self.store.as_ref(), Duration::ZERO, true) {
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }

    /// The folders announced to `peer`.
    fn cluster_folders(&self, peer: DeviceId) -> Vec<proto::Folder> {
        let compression = (if self.cfg.compress_data {
            Compression::Always
        } else {
            Compression::Metadata
        }) as i32;
        self.list()
            .iter()
            .filter(|f| f.cfg.offered_to(peer))
            .map(|f| {
                let (index_id, max_sequence, theirs) = f.with_db(|db| {
                    let view = db.peers.get(&peer);
                    (
                        db.index_id,
                        db.max_sequence,
                        view.map_or((0, 0), |v| (v.index_id, v.max_sequence)),
                    )
                });
                proto::Folder {
                    id: f.cfg.id.clone(),
                    label: f.cfg.label.clone(),
                    r#type: f.cfg.kind as i32,
                    stop_reason: 0,
                    devices: vec![
                        Device {
                            id: self.me.as_bytes().to_vec(),
                            name: self.cfg.device_name.clone(),
                            compression,
                            index_id,
                            max_sequence,
                            ..Device::default()
                        },
                        Device {
                            id: peer.as_bytes().to_vec(),
                            compression,
                            index_id: theirs.0,
                            max_sequence: theirs.1,
                            ..Device::default()
                        },
                    ],
                }
            })
            .collect()
    }
}

impl ConnectionHandler for SyncEngine {
    fn handle(&self, connection: &mut PeerConnection) -> Result<()> {
        crate::sync_session::run(self, connection)
    }

    fn folders_for(&self, peer: DeviceId) -> Option<Vec<proto::Folder>> {
        Some(self.cluster_folders(peer))
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
}
