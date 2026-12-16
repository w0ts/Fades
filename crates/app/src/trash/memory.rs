//! What a computer remembers of tracks whose files went to the system's
//! Trash, which keeps only the files: a file per track in the app's data,
//!
//! ```text
//! .deleted/<when>-<audio bytes>-<identity>.json
//! ```
//!
//! so that the same audio, put back or added again under any name, is the
//! track it was. The system says nothing when it empties its Trash, so the
//! oldest go when there are too many. Nothing here deletes or moves any
//! other file. It reads whole files: never on the interface's thread.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use fades_library::storage::hash_text;
use fades_library::{KeptTrack, audio_hash, file_hashes, tag_uid_of};

use super::record::write_whole;

/// The folder's name in the app's data folder.
pub const FOLDER: &str = ".deleted";
const EXTENSION: &str = "json";
/// How much the tracks remembered may take.
const MOST_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Memory {
    root: PathBuf,
}

/// What a file is known by, whatever its name, place or tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// How many bytes of it are audio: cheap to read, so that only files
    /// that can be one of those remembered are read whole.
    audio_len: u64,
    uid: String,
}

/// A remembered track whose audio was found.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub kept: KeptTrack,
    pub uid: String,
    /// Its file here, for [`Memory::forget`].
    pub name: String,
}

impl Identity {
    /// The identity of `file`, the one of track `kept`. The file is read
    /// whole when the library has not worked it out yet.
    pub fn of(file: &Path, kept: &KeptTrack) -> Option<Self> {
        let audio_len = fades_library::audio_hash::audio_len(file).ok()?;
        let known = Some(kept.uid())
            .filter(|uid| is_uid(uid))
            .map(str::to_owned);
        let uid = known.or_else(|| audio_hash(file).ok().map(hash_text))?;
        Some(Self { audio_len, uid })
    }
}

/// Whether `uid` can be part of a file's name.
fn is_uid(uid: &str) -> bool {
    !uid.is_empty() && uid.len() <= 64 && uid.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The identity in the name of a file here.
fn named(name: &str) -> Option<Identity> {
    let (stem, _) = name.rsplit_once('.').filter(|(_, e)| *e == EXTENSION)?;
    let mut parts = stem.splitn(3, '-');
    let (_when, audio_len, uid) = (parts.next()?, parts.next()?, parts.next()?);
    Some(Identity {
        audio_len: audio_len.parse().ok()?,
        uid: Some(uid).filter(|uid| is_uid(uid))?.to_owned(),
    })
}

impl Memory {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Remembers `kept`, the track of `who`, whose file is deleted; its file
    /// here, for [`Memory::forget`].
    pub fn remember(
        &self,
        who: &Identity,
        kept: &KeptTrack,
        now_ms: u64,
    ) -> std::io::Result<String> {
        std::fs::create_dir_all(&self.root)?;
        let name = format!("{now_ms:013}-{}-{}.{EXTENSION}", who.audio_len, who.uid);
        write_whole(&self.root.join(&name), &serde_json::to_vec(kept)?)?;
        Ok(name)
    }

    /// The names of the tracks here, the first deleted first, and their
    /// sizes.
    fn names(&self) -> Vec<(String, u64)> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut names: Vec<(String, u64)> = entries
            .flatten()
            .filter_map(|e| {
                let about = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
                Some((e.file_name().into_string().ok()?, about.len()))
            })
            .filter(|(name, _)| named(name).is_some())
            .collect();
        names.sort();
        names
    }

    /// Forgets the oldest until the rest fits. No clock has a say.
    pub fn prune(&self) {
        self.prune_to(MOST_BYTES);
    }

    fn prune_to(&self, most: u64) {
        let names = self.names();
        let mut bytes: u64 = names.iter().map(|(_, b)| b).sum();
        for (name, size) in names {
            if bytes <= most {
                return;
            }
            self.forget(&name);
            bytes -= size;
        }
    }

    /// Forgets a track: its file is back.
    pub fn forget(&self, name: &str) {
        if named(name).is_some()
            && let Err(e) = std::fs::remove_file(self.root.join(name))
        {
            log::warn!("deleted tracks: {name} stays: {e}");
        }
    }

    /// The tracks remembered now, to look files up in.
    pub fn index(&self) -> Index {
        let mut by_len: HashMap<u64, Vec<(String, String)>> = HashMap::new();
        // The last deleted first.
        for (name, _) in self.names().into_iter().rev() {
            if let Some(who) = named(&name) {
                by_len
                    .entry(who.audio_len)
                    .or_default()
                    .push((who.uid, name));
            }
        }
        Index {
            root: self.root.clone(),
            by_len,
            taken: Mutex::default(),
        }
    }
}

/// The remembered tracks as one look at many files sees them, from several
/// threads: each is given once.
pub struct Index {
    root: PathBuf,
    /// Identity and name, by the length of the audio.
    by_len: HashMap<u64, Vec<(String, String)>>,
    taken: Mutex<BTreeSet<String>>,
}

impl Index {
    /// The track `file` was, when it is one of those remembered: the one
    /// deleted from this very place before the last one deleted.
    pub fn find(&self, file: &Path) -> Option<Found> {
        if self.by_len.is_empty() {
            return None;
        }
        let audio_len = fades_library::audio_hash::audio_len(file).ok()?;
        let candidates = self.by_len.get(&audio_len)?;
        let hashes = file_hashes(file).ok()?;
        // The identities a track can go by: see `Library::uid_still_holds`.
        let mut uids = vec![hash_text(hashes.audio), hash_text(hashes.whole)];
        uids.extend(tag_uid_of(file));
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let free = candidates
            .iter()
            .filter(|(uid, name)| uids.contains(uid) && !taken.contains(name));
        let mut found: Vec<Found> = free
            .filter_map(|(uid, name)| {
                Some(Found {
                    kept: self.read(name)?,
                    uid: uid.clone(),
                    name: name.clone(),
                })
            })
            .collect();
        let place = file.to_string_lossy();
        let here = found
            .iter()
            .position(|f| fades_library::drives::file_part(f.kept.path()) == place);
        let found = (!found.is_empty()).then(|| found.swap_remove(here.unwrap_or(0)))?;
        taken.insert(found.name.clone());
        Some(found)
    }

    fn read(&self, name: &str) -> Option<KeptTrack> {
        let bytes = std::fs::read(self.root.join(name)).ok()?;
        serde_json::from_slice(&bytes)
            .map_err(|e| log::warn!("deleted tracks: {name}: {e}"))
            .ok()
    }
}

#[cfg(test)]
mod tests;
