//! What the engine remembers between runs, behind a small trait so the
//! caller decides where it lives: per folder our `index_id`, our file
//! records (with their sequence numbers), and for each peer its index ID,
//! the highest sequence taken from it, and the records it sent. With that a
//! reconnect exchanges only what changed (delta indexes).

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::path::PathBuf;
use std::sync::Mutex;

use prost::Message as _;
use sha2::{Digest, Sha256};

use crate::device_id::DeviceId;
use crate::proto::FileInfo;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PeerState {
    pub device: Option<DeviceId>,
    pub index_id: u64,
    pub max_sequence: i64,
    pub files: Vec<FileInfo>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderState {
    pub index_id: u64,
    pub files: Vec<FileInfo>,
    pub peers: Vec<PeerState>,
}

pub trait StateStore: Send + Sync + fmt::Debug {
    fn load(&self, folder: &str) -> Result<Option<FolderState>>;
    fn save(&self, folder: &str, state: &FolderState) -> Result<()>;
}

#[derive(Clone, PartialEq, prost::Message)]
struct StoredPeer {
    #[prost(bytes = "vec", tag = "1")]
    device: Vec<u8>,
    #[prost(uint64, tag = "2")]
    index_id: u64,
    #[prost(int64, tag = "3")]
    max_sequence: i64,
    #[prost(message, repeated, tag = "4")]
    files: Vec<FileInfo>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct StoredFolder {
    #[prost(uint64, tag = "1")]
    index_id: u64,
    #[prost(message, repeated, tag = "2")]
    files: Vec<FileInfo>,
    #[prost(message, repeated, tag = "3")]
    peers: Vec<StoredPeer>,
}

const MAGIC: &[u8; 4] = b"FBS1";

pub fn encode(state: &FolderState) -> Vec<u8> {
    let stored = StoredFolder {
        index_id: state.index_id,
        files: state.files.clone(),
        peers: state
            .peers
            .iter()
            .filter_map(|p| {
                Some(StoredPeer {
                    device: p.device?.as_bytes().to_vec(),
                    index_id: p.index_id,
                    max_sequence: p.max_sequence,
                    files: p.files.clone(),
                })
            })
            .collect(),
    };
    let mut out = MAGIC.to_vec();
    out.extend(stored.encode_to_vec());
    out
}

pub fn decode(bytes: &[u8]) -> Result<FolderState> {
    let body = bytes
        .strip_prefix(MAGIC)
        .ok_or_else(|| Error::Protocol("the sync state file is not one of ours".into()))?;
    let stored = StoredFolder::decode(body)?;
    Ok(FolderState {
        index_id: stored.index_id,
        files: stored.files,
        peers: stored
            .peers
            .into_iter()
            .filter_map(|p| {
                let id: [u8; 32] = p.device.as_slice().try_into().ok()?;
                Some(PeerState {
                    device: Some(DeviceId::from_bytes(id)),
                    index_id: p.index_id,
                    max_sequence: p.max_sequence,
                    files: p.files,
                })
            })
            .collect(),
    })
}

/// Keeps everything in memory: for one-shot runs and tests.
#[derive(Debug, Default)]
pub struct MemoryState {
    folders: Mutex<HashMap<String, Vec<u8>>>,
}

impl StateStore for MemoryState {
    fn load(&self, folder: &str) -> Result<Option<FolderState>> {
        let map = self
            .folders
            .lock()
            .map_err(|_| Error::Config("state lock poisoned".into()))?;
        map.get(folder).map(|b| decode(b)).transpose()
    }

    fn save(&self, folder: &str, state: &FolderState) -> Result<()> {
        self.folders
            .lock()
            .map_err(|_| Error::Config("state lock poisoned".into()))?
            .insert(folder.to_string(), encode(state));
        Ok(())
    }
}

/// One file per folder in a directory, written to a temporary file and
/// renamed, so a crash never leaves half a state. A damaged file is an
/// error (the caller decides), never silently replaced.
#[derive(Debug)]
pub struct FileState {
    dir: PathBuf,
}

impl FileState {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, folder: &str) -> PathBuf {
        let digest = Sha256::digest(folder.as_bytes());
        let mut name = String::new();
        for b in &digest[..8] {
            let _ = write!(name, "{b:02x}");
        }
        self.dir.join(format!("{name}.bepstate"))
    }
}

impl StateStore for FileState {
    fn load(&self, folder: &str) -> Result<Option<FolderState>> {
        match std::fs::read(self.path(folder)) {
            Ok(bytes) => decode(&bytes).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::Io(e)),
        }
    }

    fn save(&self, folder: &str, state: &FolderState) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.path(folder);
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, encode(state))?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> FolderState {
        FolderState {
            index_id: 9,
            files: vec![FileInfo {
                name: "a".into(),
                sequence: 3,
                ..FileInfo::default()
            }],
            peers: vec![PeerState {
                device: Some(DeviceId::from_bytes([4; 32])),
                index_id: 5,
                max_sequence: 12,
                files: Vec::new(),
            }],
        }
    }

    #[test]
    fn state_round_trips_in_memory_and_on_disk() {
        let mem = MemoryState::default();
        assert_eq!(mem.load("f").unwrap(), None);
        mem.save("f", &sample()).unwrap();
        assert_eq!(mem.load("f").unwrap(), Some(sample()));
        let dir = tempfile::tempdir().unwrap();
        let disk = FileState::new(dir.path().join("state"));
        assert_eq!(disk.load("f/odd name").unwrap(), None);
        disk.save("f/odd name", &sample()).unwrap();
        assert_eq!(disk.load("f/odd name").unwrap(), Some(sample()));
    }

    #[test]
    fn a_damaged_state_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let disk = FileState::new(dir.path());
        std::fs::write(disk.path("f"), b"junk").unwrap();
        assert!(disk.load("f").is_err());
        std::fs::write(disk.path("f"), b"FBS1\xff\xff\xff").unwrap();
        assert!(disk.load("f").is_err());
    }
}
