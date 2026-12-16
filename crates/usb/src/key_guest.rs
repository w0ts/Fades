//! A players' USB key plugged in as a guest: its `export.pdb` read as a guest library (tracks
//! where they are on the key, the playlist tree, BPM, key, rating, colour), and each track's
//! cues and grid read from its analysis files when it loads.
//!
//! A key this export (or an earlier app of ours) wrote carries our record of where each file came
//! from. When those library tracks are in the user's collection, the key is the user's own
//! ("Your key"): its rows load the collection's tracks. They are found by path, or by content
//! on another computer ([`crate::own_match`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fades_formats::nml::MusicalKey;
use fades_library::external::{self, ExternalLibrary, ExternalNode, ExternalTrack};
use fades_library::outside::guest::{GuestMarks, GuestRead, GuestReader};
use fades_library::outside::onelibrary;

use crate::export::pdb_path;
use crate::key_files::KeyFiles;
use crate::key_read::{KeyLibrary, KeyPlaylist, KeyTrack};
use crate::manifest::{audio_fingerprint, read_manifest};
use crate::own_match::{CollectionIndex, MOST_BYTES_READ, Probe, own_rows};

/// The user's collection now, as a key is matched against it.
pub type CollectionSource = Arc<dyn Fn() -> CollectionIndex + Send + Sync>;

/// Content hashes of the collection's files read before, by path and audio fingerprint: a
/// key read again does not read them again while they are unchanged.
type HashCache = Mutex<HashMap<(String, String), [u32; 4]>>;

/// The files of the collection and of the key at `root`, as matching reads them.
struct DiskProbe<'a> {
    root: &'a Path,
    cache: &'a HashCache,
}

impl Probe for DiskProbe<'_> {
    fn size(&mut self, path: &str) -> Option<u64> {
        let file = fades_library::paths::local_file(path)?;
        let meta = std::fs::metadata(file).ok()?;
        meta.is_file().then_some(meta.len())
    }

    fn hash(&mut self, path: &str) -> Option<[u32; 4]> {
        let file = fades_library::paths::local_file(path)?;
        let key = (path.to_owned(), audio_fingerprint(&file));
        if let Some(hash) = self.cache.lock().ok()?.get(&key) {
            return Some(*hash);
        }
        let hash = fades_library::storage::track_hash(None, &file)
            .inspect_err(|e| log::warn!("cannot hash {}: {e}", file.display()))
            .ok()?;
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(key, hash);
        }
        Some(hash)
    }

    fn key_size(&mut self, device_path: &str) -> Option<u64> {
        let meta = std::fs::metadata(file_on_key(self.root, device_path)).ok()?;
        meta.is_file().then_some(meta.len())
    }
}

/// Where the file at `device_path` is on the key mounted at `root`.
pub fn file_on_key(root: &Path, device_path: &str) -> PathBuf {
    root.join(device_path.trim_start_matches(['/', '\\']))
}

/// The path a player sees for `file` on the key mounted at `root`: `/Contents/…`.
pub fn device_path_of(root: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?;
    Some(rel.components().fold(String::new(), |mut out, c| {
        out.push('/');
        out.push_str(&c.as_os_str().to_string_lossy());
        out
    }))
}

/// A track of the key as a guest's row.
pub fn guest_track(root: &Path, t: &KeyTrack) -> ExternalTrack {
    ExternalTrack {
        path: file_on_key(root, &t.device_path)
            .to_string_lossy()
            .into_owned(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        genre: t.genre.clone(),
        label: t.label.clone(),
        comment: t.comment.clone(),
        key_text: t
            .key
            .map_or_else(|| t.key_name.clone(), MusicalKey::open_key),
        musical_key: t.key.map(MusicalKey::value),
        bpm: t.bpm,
        duration_s: (t.duration_s > 0).then(|| f64::from(t.duration_s)),
        rating: i64::from(t.rating()),
        import_date: external::date(&t.date_added),
        bitrate: (t.bitrate_kbps > 0).then(|| i64::from(t.bitrate_kbps) * 1000),
        filesize_kib: (t.file_size > 0).then(|| i64::from(t.file_size / 1024)),
        color: onelibrary::colour(i64::from(t.color_id)),
        ..ExternalTrack::default()
    }
}

/// The folder called `name` in `level`, made when it is not there.
fn folder<'a>(level: &'a mut Vec<ExternalNode>, name: &str) -> &'a mut Vec<ExternalNode> {
    let at = level
        .iter()
        .position(|n| matches!(n, ExternalNode::Folder { name: n, .. } if n == name))
        .unwrap_or_else(|| {
            level.push(ExternalNode::Folder {
                name: name.to_owned(),
                children: Vec::new(),
            });
            level.len() - 1
        });
    match &mut level[at] {
        ExternalNode::Folder { children, .. } => children,
        ExternalNode::Playlist { .. } => unreachable!("only a folder is found or made"),
    }
}

/// The key's playlists (in tree order) as a tree of folders and playlists. Folders of the
/// same name under one parent read as one.
pub fn playlist_tree(lists: &[KeyPlaylist]) -> Vec<ExternalNode> {
    let mut root = Vec::new();
    for list in lists {
        let level = list
            .key
            .folders
            .iter()
            .fold(&mut root, |level, name| folder(level, name));
        level.push(ExternalNode::Playlist {
            name: list.key.name.clone(),
            tracks: list.tracks.clone(),
        });
    }
    root
}

/// What a read of one key keeps for its tracks' marks.
#[derive(Debug)]
struct ReadKey {
    files: KeyFiles,
    /// By track index: its device path and its row's analyze path.
    tracks: Vec<(String, String)>,
}

/// The reader of players' keys.
pub struct PlayersKey {
    name: String,
    collection: CollectionSource,
    read: Mutex<HashMap<PathBuf, Arc<ReadKey>>>,
    hashed: HashCache,
}

impl std::fmt::Debug for PlayersKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayersKey")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PlayersKey {
    /// A reader called `name` (as the user sees it), checking our keys' tracks against
    /// `collection`.
    pub fn new(name: impl Into<String>, collection: CollectionSource) -> Self {
        Self {
            name: name.into(),
            collection,
            read: Mutex::new(HashMap::new()),
            hashed: Mutex::new(HashMap::new()),
        }
    }

    fn remembered(&self, root: &Path) -> Option<Arc<ReadKey>> {
        self.read.lock().ok()?.get(root).cloned()
    }
}

impl GuestReader for PlayersKey {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn detect(&self, root: &Path) -> bool {
        pdb_path(root).is_file()
    }

    fn read(&self, root: &Path) -> Result<GuestRead, String> {
        let lib = KeyLibrary::read(&pdb_path(root)).map_err(|e| e.to_string())?;
        let manifest = read_manifest(root);
        let own = if manifest.is_empty() {
            None
        } else {
            let mut probe = DiskProbe {
                root,
                cache: &self.hashed,
            };
            own_rows(
                lib.tracks.iter().map(|t| t.device_path.as_str()),
                &manifest,
                &(self.collection)(),
                &mut probe,
                MOST_BYTES_READ,
            )
        };
        let kept = ReadKey {
            files: KeyFiles::new(root, &manifest),
            tracks: lib
                .tracks
                .iter()
                .map(|t| (t.device_path.clone(), t.analyze_path.clone()))
                .collect(),
        };
        if let Ok(mut read) = self.read.lock() {
            read.insert(root.to_path_buf(), Arc::new(kept));
        }
        Ok(GuestRead {
            library: ExternalLibrary {
                tracks: lib.tracks.iter().map(|t| guest_track(root, t)).collect(),
                playlists: playlist_tree(&lib.playlists),
            },
            own,
        })
    }

    fn marks(&self, root: &Path, index: usize, track: &ExternalTrack) -> Option<GuestMarks> {
        let kept = self.remembered(root);
        let listed = kept
            .as_ref()
            .and_then(|k| k.tracks.get(index))
            .filter(|(device, _)| {
                file_on_key(root, device).to_string_lossy() == track.path.as_str()
            });
        let (device, analyze) = match listed {
            Some((device, analyze)) => (device.clone(), analyze.clone()),
            None => (device_path_of(root, Path::new(&track.path))?, String::new()),
        };
        let unread;
        let files = if let Some(k) = &kept {
            &k.files
        } else {
            unread = KeyFiles::new(root, &read_manifest(root));
            &unread
        };
        let marks = files.marks(&device, &analyze);
        (!marks.is_empty()).then(|| marks.guest_marks(files.offset(&device)))
    }
}

#[cfg(test)]
#[path = "key_guest_tests.rs"]
mod tests;
