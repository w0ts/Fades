//! One synced folder: its settings and the engine's index of it (our file
//! records with sequence numbers, and what each peer announced).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rand::Rng as _;

use crate::Result;
use crate::device_id::DeviceId;
use crate::ignore::Ignore;
use crate::proto::{FileInfo, FolderType};
use crate::state::{FolderState, PeerState, StateStore};

/// How a folder is synced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderConfig {
    pub id: String,
    pub label: String,
    /// The directory on this device.
    pub path: PathBuf,
    /// `SendReceive` (two-way), `SendOnly` (never takes changes) or
    /// `ReceiveOnly` (never announces changes; takes the peers' state).
    pub kind: FolderType,
    /// Ignore patterns (see [`crate::ignore`]).
    pub ignore: Vec<String>,
    /// The peers this folder is shared with; empty means every peer.
    pub devices: Vec<DeviceId>,
    /// Keep a `.stfolder` marker in the directory and refuse to scan when
    /// it vanished while the index holds files (an unmounted disk looks like
    /// an empty folder; without the check everything would be "deleted").
    pub marker: bool,
    /// New versions are derived from the file's modification time instead of
    /// a growing counter, so a send-only snapshot needs no state between
    /// runs (an unchanged file always has the same version).
    pub stateless_versions: bool,
    /// A mapped folder (send-only): its files are these names, each read
    /// from its own path anywhere on this device, never written, moved or
    /// deleted. `path` is not scanned. A name that leaves the map is
    /// announced as deleted (a peer that keeps deletions keeps its copy).
    pub mapped: Option<BTreeMap<String, PathBuf>>,
    /// Deletions the peers announce are not applied: a file that arrived
    /// stays until this device's own user removes it.
    pub keep_deleted: bool,
    /// A file a peer announces larger than this is not fetched.
    pub max_file: Option<u64>,
}

impl FolderConfig {
    pub fn new(id: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        let id = id.into();
        Self {
            label: id.clone(),
            id,
            path: path.into(),
            kind: FolderType::SendReceive,
            ignore: Vec::new(),
            devices: Vec::new(),
            marker: true,
            stateless_versions: false,
            mapped: None,
            keep_deleted: false,
            max_file: None,
        }
    }

    /// A mapped send-only folder (see [`FolderConfig::mapped`]).
    pub fn mapped(
        id: impl Into<String>,
        path: impl Into<PathBuf>,
        files: BTreeMap<String, PathBuf>,
    ) -> Self {
        let mut cfg = Self::new(id, path).with_kind(FolderType::SendOnly);
        cfg.mapped = Some(files);
        cfg.marker = false;
        cfg
    }

    #[must_use]
    pub fn with_kind(mut self, kind: FolderType) -> Self {
        self.kind = kind;
        self
    }

    pub(crate) fn offered_to(&self, peer: DeviceId) -> bool {
        self.devices.is_empty() || self.devices.contains(&peer)
    }
}

/// What a peer announced for one folder.
#[derive(Debug, Clone, Default)]
pub(crate) struct PeerView {
    pub index_id: u64,
    /// The highest sequence taken from this peer.
    pub max_sequence: i64,
    pub files: HashMap<String, FileInfo>,
}

#[derive(Debug, Default)]
pub(crate) struct Db {
    pub index_id: u64,
    pub max_sequence: i64,
    pub files: HashMap<String, FileInfo>,
    pub peers: HashMap<DeviceId, PeerView>,
    pub dirty: bool,
}

impl Db {
    fn fresh() -> Self {
        Self {
            index_id: rand::thread_rng().r#gen::<u64>().max(1),
            ..Self::default()
        }
    }

    fn from_state(state: FolderState) -> Self {
        let mut db = Self {
            index_id: if state.index_id == 0 {
                rand::thread_rng().r#gen::<u64>().max(1)
            } else {
                state.index_id
            },
            ..Self::default()
        };
        for f in state.files {
            db.max_sequence = db.max_sequence.max(f.sequence);
            db.files.insert(f.name.clone(), f);
        }
        for p in state.peers {
            if let Some(device) = p.device {
                let mut view = PeerView {
                    index_id: p.index_id,
                    max_sequence: p.max_sequence,
                    files: HashMap::new(),
                };
                for f in p.files {
                    view.files.insert(f.name.clone(), f);
                }
                db.peers.insert(device, view);
            }
        }
        db
    }

    pub fn to_state(&self) -> FolderState {
        let mut files: Vec<FileInfo> = self.files.values().cloned().collect();
        files.sort_by_key(|f| f.sequence);
        FolderState {
            index_id: self.index_id,
            files,
            peers: self
                .peers
                .iter()
                .map(|(device, view)| PeerState {
                    device: Some(*device),
                    index_id: view.index_id,
                    max_sequence: view.max_sequence,
                    files: view.files.values().cloned().collect(),
                })
                .collect(),
        }
    }

    /// Stores a record as ours, giving it the next sequence number.
    pub fn put_local(&mut self, mut info: FileInfo) {
        self.max_sequence += 1;
        info.sequence = self.max_sequence;
        self.files.insert(info.name.clone(), info);
        self.dirty = true;
    }

    /// What a peer that holds our records up to `after` is sent next, oldest
    /// first, and what it holds once it has them: the last record sent. A
    /// record forgotten before it went out leaves a number nobody is told
    /// of, so the next update follows the last record sent, not the highest
    /// number given out.
    pub fn news_after(&self, after: i64) -> (Vec<FileInfo>, i64) {
        let files = self.files_after(after);
        let held = files.last().map_or(after, |f| f.sequence);
        (files, held)
    }

    /// Our records with a sequence above `after`, oldest first.
    pub fn files_after(&self, after: i64) -> Vec<FileInfo> {
        let mut list: Vec<FileInfo> = self
            .files
            .values()
            .filter(|f| f.sequence > after)
            .cloned()
            .collect();
        list.sort_by_key(|f| f.sequence);
        list
    }
}

pub(crate) struct Folder {
    pub cfg: FolderConfig,
    pub ignore: Ignore,
    pub me: DeviceId,
    pub db: Mutex<Db>,
    /// Names being written by a pull right now (a scan leaves them alone).
    pub claims: Mutex<HashSet<String>>,
    pub last_scan: Mutex<Option<Instant>>,
    pub last_save: Mutex<Instant>,
}

impl std::fmt::Debug for Folder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Folder({})", self.cfg.id)
    }
}

impl Folder {
    pub fn open(cfg: FolderConfig, me: DeviceId, store: &dyn StateStore) -> Result<Self> {
        if cfg.mapped.is_some() && cfg.kind != FolderType::SendOnly {
            return Err(crate::Error::Config(format!(
                "the mapped folder \"{}\" must be send-only",
                cfg.id
            )));
        }
        let db = match store.load(&cfg.id)? {
            Some(state) => Db::from_state(state),
            None => Db::fresh(),
        };
        Ok(Self {
            ignore: Ignore::parse(&cfg.ignore),
            cfg,
            me,
            db: Mutex::new(db),
            claims: Mutex::new(HashSet::new()),
            last_scan: Mutex::new(None),
            last_save: Mutex::new(Instant::now()),
        })
    }

    pub fn with_db<T>(&self, f: impl FnOnce(&mut Db) -> T) -> T {
        let mut guard = self
            .db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    pub fn claim(&self, name: &str) -> bool {
        self.claims
            .lock()
            .is_ok_and(|mut c| c.insert(name.to_string()))
    }

    pub fn release(&self, name: &str) {
        if let Ok(mut c) = self.claims.lock() {
            c.remove(name);
        }
    }

    pub fn is_claimed(&self, name: &str) -> bool {
        self.claims.lock().is_ok_and(|c| c.contains(name))
    }

    /// Writes the index out when it changed and `min_gap` passed (or `force`).
    pub fn save(&self, store: &dyn StateStore, min_gap: Duration, force: bool) -> Result<()> {
        let due = self.last_save.lock().is_ok_and(|t| t.elapsed() >= min_gap);
        if !(force || due) {
            return Ok(());
        }
        let state = self.with_db(|db| {
            if db.dirty {
                db.dirty = false;
                Some(db.to_state())
            } else {
                None
            }
        });
        if let Some(state) = state {
            if let Ok(mut t) = self.last_save.lock() {
                *t = Instant::now();
            }
            if let Err(e) = store.save(&self.cfg.id, &state) {
                self.with_db(|db| db.dirty = true);
                return Err(e);
            }
        }
        Ok(())
    }
}
