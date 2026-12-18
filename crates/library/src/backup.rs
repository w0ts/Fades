//! The backup: one ZIP file per device and day, holding a consistent copy of
//! the library database and the app's settings files, with a manifest that
//! lists every other entry with its SHA-256 and size.
//!
//! The file is named `Fades Backup <device> <YYYY-MM-DD>.zip`. It is written
//! to `<name>.part`, read back and checked entry by entry, and only then
//! renamed over the name (a second backup on the same day replaces that
//! day's file, after it verified). The manifest is the LAST entry: a zip
//! without a valid one, or with an entry that does not match it, is never a
//! backup: never listed, never restored, never counted by the retention.
//!
//! The manifest is read field by field: unknown fields are ignored, fields an
//! older one lacks take defaults, and a newer `format` is read as far as it is
//! understood. Entry names are checked as plain relative names, links are
//! refused, and the number and size of entries are capped (a zip bomb).

mod restore;
mod retention;
mod time;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub use restore::{
    Counts, Live, LiveTrack, Plan, audio_exists, remove_library_files, replace_damaged,
};
pub use retention::{DAYS_KEPT, MONTHS_KEPT, Pruned, apply_retention, to_delete};
pub use time::Day;

/// Whether this build makes copies of the library database (daily, before a
/// restore, before a sync changes it). Not on iOS. The one place that says
/// so: everything else is handed this value.
pub const KEEPS_BACKUPS: bool = !cfg!(target_os = "ios");

pub const MANIFEST: &str = "manifest.json";
pub const FORMAT: u32 = 1;
/// The entry that holds the library database.
pub const LIBRARY_ENTRY: &str = "library.sqlite";

const PREFIX: &str = "Fades Backup ";
const SUFFIX: &str = ".zip";
const MAX_ENTRIES: usize = 20_000;
const MAX_TOTAL: u64 = 64 * 1024 * 1024 * 1024;
const MAX_MANIFEST: u64 = 64 * 1024 * 1024;
const MAX_READ: u64 = 256 * 1024 * 1024;
const MAX_NAME: usize = 240;
const LARGE: u64 = 3 * 1024 * 1024 * 1024;

/// What can go wrong with a backup, in words a person reads.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("this file is not a finished backup (it has no manifest)")]
    NoManifest,
    #[error("the backup's manifest cannot be read: {0}")]
    BadManifest(String),
    #[error("the backup is damaged: {0} does not match its checksum")]
    Damaged(String),
    #[error("the backup holds an entry with an unsafe name: {0}")]
    Unsafe(String),
    #[error("the backup is not complete: it has no {0}")]
    Incomplete(String),
    #[error("the backup is far too big to be a Fades backup")]
    TooBig,
    #[error("cannot read or write {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}")]
    Library(String),
}

impl From<crate::Error> for BackupError {
    fn from(e: crate::Error) -> Self {
        Self::Library(e.to_string())
    }
}

impl From<rusqlite::Error> for BackupError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Library(e.to_string())
    }
}

impl From<zip::result::ZipError> for BackupError {
    fn from(e: zip::result::ZipError) -> Self {
        Self::BadManifest(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, BackupError>;

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> BackupError + '_ {
    move |source| BackupError::Io {
        path: path.to_owned(),
        source,
    }
}

/// One entry of a backup, as the manifest lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

/// The manifest of a backup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub format: u32,
    pub app_version: String,
    pub device_id: String,
    pub device_name: String,
    pub created_unix: u64,
    pub created: String,
    /// Whether the waveform data (overview, transients) is in the library.
    pub waveforms: bool,
    /// What it holds: `tracks`, `cues`, `playlists`, `history_sessions`,
    /// `sample_sets`, `settings_files`.
    pub counts: BTreeMap<String, u64>,
    pub files: Vec<FileEntry>,
}

/// Who and what, for the manifest of a backup being written.
#[derive(Debug, Clone, Default)]
pub struct Meta {
    pub app_version: String,
    pub device_id: String,
    pub device_name: String,
    pub created_unix: u64,
    pub waveforms: bool,
    pub counts: BTreeMap<String, u64>,
}

/// A device's name made safe for any file system (and for the name pattern).
pub fn device_label(name: &str, id: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean: String = clean.trim().chars().take(60).collect();
    if clean.is_empty() || clean.chars().all(|c| c == '_') {
        let id: String = id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(24)
            .collect();
        return if id.is_empty() {
            "device".to_owned()
        } else {
            id
        };
    }
    clean
}

/// `Fades Backup <device> <YYYY-MM-DD>.zip`.
pub fn file_name(device: &str, day: Day) -> String {
    format!("{PREFIX}{device} {}{SUFFIX}", day.text())
}

/// What follows the device in the name of the copy made before a restore.
const BEFORE_RESTORE: &str = " before-restore-";

/// The device label of the copy made before a restore at `at_unix`: a name of
/// its own, so it replaces no other backup.
pub fn before_restore_label(device: &str, at_unix: u64) -> String {
    format!("{device}{BEFORE_RESTORE}{at_unix}")
}

/// The device a file's label belongs to, and whether it is such a copy.
pub fn split_label(label: &str) -> (&str, bool) {
    label
        .split_once(BEFORE_RESTORE)
        .map_or((label, false), |(device, _)| (device, true))
}

/// The device and the day a file name carries, if it is one of ours.
pub fn parse_name(name: &str) -> Option<(String, Day)> {
    let middle = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (device, date) = middle.rsplit_once(' ')?;
    (!device.is_empty()).then_some((device.to_owned(), Day::parse(date)?))
}

/// Whether `rel` is an entry name a backup may hold: relative, with `/`,
/// plain parts only, not the manifest.
pub fn check_rel(rel: &str) -> Result<()> {
    let bad = rel.is_empty()
        || rel.len() > MAX_NAME
        || rel == MANIFEST
        || rel.starts_with('/')
        || rel.contains(['\\', ':'])
        || rel.chars().any(char::is_control)
        || rel
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == ".." || p.starts_with('.'));
    if bad {
        return Err(BackupError::Unsafe(rel.chars().take(80).collect()));
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The SHA-256 of `bytes`, in hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn entry_options(size: u64) -> FileOptions {
    FileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(3))
        .large_file(size > LARGE)
}

/// A backup being written. Dropped before [`finish`](Self::finish), it
/// removes its `.part` file.
pub struct BackupBuilder {
    target: PathBuf,
    part: PathBuf,
    zip: Option<ZipWriter<File>>,
    files: Vec<FileEntry>,
    total: u64,
}

impl BackupBuilder {
    /// Starts the backup of `device` for `day` in `folder` (created).
    pub fn create(folder: &Path, device: &str, day: Day) -> Result<Self> {
        std::fs::create_dir_all(folder).map_err(io(folder))?;
        let target = folder.join(file_name(device, day));
        let mut part = target.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let file = File::create(&part).map_err(io(&part))?;
        Ok(Self {
            target,
            part,
            zip: Some(ZipWriter::new(file)),
            files: Vec::new(),
            total: 0,
        })
    }

    fn start(&mut self, name: &str, size: u64) -> Result<&mut ZipWriter<File>> {
        check_rel(name)?;
        if self.files.iter().any(|f| f.path == name) || self.files.len() >= MAX_ENTRIES {
            return Err(BackupError::Unsafe(format!("{name} twice")));
        }
        self.total += size;
        if self.total > MAX_TOTAL {
            return Err(BackupError::TooBig);
        }
        let part = self.part.clone();
        let zip = self.zip.as_mut().ok_or(BackupError::TooBig)?;
        zip.start_file(name, entry_options(size))
            .map_err(|e| BackupError::Io {
                path: part,
                source: std::io::Error::other(e),
            })?;
        Ok(zip)
    }

    pub fn add_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let part = self.part.clone();
        let zip = self.start(name, bytes.len() as u64)?;
        zip.write_all(bytes).map_err(io(&part))?;
        self.files.push(FileEntry {
            path: name.to_owned(),
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
        });
        Ok(())
    }

    /// Adds a file from disk, streamed.
    pub fn add_file(&mut self, name: &str, path: &Path) -> Result<()> {
        let mut file = File::open(path).map_err(io(path))?;
        let size = file.metadata().map_err(io(path))?.len();
        let part = self.part.clone();
        let zip = self.start(name, size)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        let mut written = 0u64;
        loop {
            let n = file.read(&mut buf).map_err(io(path))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            zip.write_all(&buf[..n]).map_err(io(&part))?;
            written += n as u64;
        }
        self.files.push(FileEntry {
            path: name.to_owned(),
            sha256: hex(&hasher.finalize()),
            size: written,
        });
        Ok(())
    }

    /// Writes the manifest as the last entry, reads the whole file back
    /// against it, and renames it into place.
    pub fn finish(mut self, meta: Meta) -> Result<Listed> {
        let mut files = std::mem::take(&mut self.files);
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let manifest = Manifest {
            format: FORMAT,
            app_version: meta.app_version,
            device_id: meta.device_id,
            device_name: meta.device_name,
            created_unix: meta.created_unix,
            created: time::iso(meta.created_unix),
            waveforms: meta.waveforms,
            counts: meta.counts,
            files,
        };
        let text = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| BackupError::BadManifest(e.to_string()))?;
        let part = self.part.clone();
        let mut zip = self.zip.take().ok_or(BackupError::TooBig)?;
        zip.start_file(MANIFEST, entry_options(0))
            .map_err(|e| BackupError::Io {
                path: part.clone(),
                source: std::io::Error::other(e),
            })?;
        zip.write_all(&text).map_err(io(&part))?;
        let file = zip.finish().map_err(|e| BackupError::Io {
            path: part.clone(),
            source: std::io::Error::other(e),
        })?;
        file.sync_all().map_err(io(&part))?;
        drop(file);
        let archive = Archive::open(&self.part)?;
        std::fs::rename(&self.part, &self.target).map_err(io(&self.target))?;
        let name = self
            .target
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let (device, day) = parse_name(&name).ok_or(BackupError::NoManifest)?;
        Ok(Listed::of(&self.target, &archive.manifest, device, day))
    }
}

impl Drop for BackupBuilder {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.part);
    }
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>> {
    let file = File::open(path).map_err(io(path))?;
    ZipArchive::new(file).map_err(|_| BackupError::NoManifest)
}

/// Reads the manifest and checks the zip's entries against it: names, links,
/// counts, sizes as the zip declares them. Hashes are not read.
fn inspect(zip: &mut ZipArchive<File>) -> Result<Manifest> {
    let count = zip.len();
    if count == 0 || count > MAX_ENTRIES + 1 {
        return Err(BackupError::TooBig);
    }
    let mut declared: BTreeMap<String, u64> = BTreeMap::new();
    let mut manifest_last = false;
    for i in 0..count {
        let entry = zip.by_index_raw(i)?;
        let name = entry.name().to_owned();
        if name == MANIFEST {
            manifest_last = i == count - 1;
            continue;
        }
        let link = entry
            .unix_mode()
            .is_some_and(|m| m & 0o170_000 == 0o120_000);
        if entry.is_dir() || link {
            return Err(BackupError::Unsafe(name));
        }
        check_rel(&name)?;
        if declared.insert(name.clone(), entry.size()).is_some() {
            return Err(BackupError::Unsafe(format!("{name} twice")));
        }
    }
    if !manifest_last {
        return Err(BackupError::NoManifest);
    }
    let mut text = Vec::new();
    {
        let entry = zip.by_name(MANIFEST)?;
        if entry.size() > MAX_MANIFEST {
            return Err(BackupError::BadManifest("it is far too big".to_owned()));
        }
        entry
            .take(MAX_MANIFEST)
            .read_to_end(&mut text)
            .map_err(|e| BackupError::BadManifest(e.to_string()))?;
    }
    let manifest: Manifest =
        serde_json::from_slice(&text).map_err(|e| BackupError::BadManifest(e.to_string()))?;
    if manifest.format == 0 {
        return Err(BackupError::BadManifest("it names no format".to_owned()));
    }
    let mut listed = BTreeSet::new();
    let mut total = 0u64;
    for f in &manifest.files {
        check_rel(&f.path)?;
        if !listed.insert(f.path.as_str()) {
            return Err(BackupError::Unsafe(format!("{} twice", f.path)));
        }
        match declared.get(&f.path) {
            Some(size) if *size == f.size => {}
            _ => return Err(BackupError::Damaged(f.path.clone())),
        }
        total = total.saturating_add(f.size);
    }
    if listed.len() != declared.len() {
        return Err(BackupError::Unsafe(
            "an entry the manifest does not list".to_owned(),
        ));
    }
    if total > MAX_TOTAL {
        return Err(BackupError::TooBig);
    }
    Ok(manifest)
}

/// Reads an entry to the end against its manifest line: the size counted as
/// it is read (never more than listed), and the SHA-256. `sink` gets the
/// bytes.
fn stream_entry(
    zip: &mut ZipArchive<File>,
    entry: &FileEntry,
    sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<()> {
    let damaged = || BackupError::Damaged(entry.path.clone());
    let file = zip.by_name(&entry.path).map_err(|_| damaged())?;
    let mut reader = file.take(entry.size.saturating_add(1));
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut size = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|_| damaged())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        sink(&buf[..n]).map_err(|e| BackupError::Library(e.to_string()))?;
        size += n as u64;
    }
    if size != entry.size || !hex(&hasher.finalize()).eq_ignore_ascii_case(&entry.sha256) {
        return Err(damaged());
    }
    Ok(())
}

/// A backup that was checked.
#[derive(Debug, Clone)]
pub struct Archive {
    pub path: PathBuf,
    pub manifest: Manifest,
}

impl Archive {
    /// Opens the backup and checks everything, every entry's hash included
    /// (this reads the whole file: run it off the screen's thread).
    pub fn open(path: &Path) -> Result<Self> {
        let mut zip = open_zip(path)?;
        let manifest = inspect(&mut zip)?;
        for entry in &manifest.files {
            stream_entry(&mut zip, entry, &mut |_| Ok(()))?;
        }
        Ok(Self {
            path: path.to_owned(),
            manifest,
        })
    }

    /// The manifest only, with the entries' names and declared sizes
    /// checked, not their hashes (for a quick look).
    pub fn open_quick(path: &Path) -> Result<Self> {
        let mut zip = open_zip(path)?;
        let manifest = inspect(&mut zip)?;
        Ok(Self {
            path: path.to_owned(),
            manifest,
        })
    }

    pub fn entry(&self, name: &str) -> Option<&FileEntry> {
        self.manifest.files.iter().find(|f| f.path == name)
    }

    /// The names of the entries under a folder of the backup, sorted.
    pub fn under(&self, folder: &str) -> Vec<&str> {
        let prefix = format!("{folder}/");
        let mut names: Vec<&str> = self
            .manifest
            .files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| p.starts_with(&prefix))
            .collect();
        names.sort_unstable();
        names
    }

    /// A small entry's bytes, checked as they are read.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let entry = self
            .entry(name)
            .ok_or_else(|| BackupError::Incomplete(name.to_owned()))?;
        if entry.size > MAX_READ {
            return Err(BackupError::TooBig);
        }
        let mut zip = open_zip(&self.path)?;
        let mut out = Vec::new();
        stream_entry(&mut zip, entry, &mut |b| {
            out.extend_from_slice(b);
            Ok(())
        })?;
        Ok(out)
    }

    /// Writes an entry to `dest` (`<dest>.part`, then renamed), checked as
    /// it is read.
    pub fn extract(&self, name: &str, dest: &Path) -> Result<()> {
        let entry = self
            .entry(name)
            .ok_or_else(|| BackupError::Incomplete(name.to_owned()))?;
        let mut part = dest.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let mut zip = open_zip(&self.path)?;
        let result = (|| {
            let mut file = File::create(&part).map_err(io(&part))?;
            stream_entry(&mut zip, entry, &mut |b| file.write_all(b))?;
            file.sync_all().map_err(io(&part))?;
            drop(file);
            std::fs::rename(&part, dest).map_err(io(dest))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result
    }
}

/// A backup as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    /// The device as the file name carries it.
    pub device: String,
    pub day: Day,
    pub device_name: String,
    pub device_id: String,
    pub created_unix: u64,
    pub created: String,
    pub app_version: String,
    pub waveforms: bool,
    pub counts: BTreeMap<String, u64>,
    /// The size of the zip file.
    pub bytes: u64,
}

impl Listed {
    fn of(path: &Path, m: &Manifest, device: String, day: Day) -> Self {
        Self {
            path: path.to_owned(),
            device,
            day,
            device_name: m.device_name.clone(),
            device_id: m.device_id.clone(),
            created_unix: m.created_unix,
            created: m.created.clone(),
            app_version: m.app_version.clone(),
            waveforms: m.waveforms,
            counts: m.counts.clone(),
            bytes: std::fs::metadata(path).map_or(0, |m| m.len()),
        }
    }
}

/// What a look at the backup folder found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    /// Files that carry our name and a valid manifest, newest first.
    pub backups: Vec<Listed>,
    /// Files with our name that are not valid (never offered).
    pub ignored: usize,
}

/// The backups in `folder`: regular files with our name and a valid
/// manifest. With `verify`, every hash is checked too (slow).
pub fn list(folder: &Path, verify: bool) -> Listing {
    let mut listing = Listing::default();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return listing;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((device, day)) = parse_name(&name) else {
            continue;
        };
        if !kind.is_file() {
            continue;
        }
        let path = entry.path();
        let opened = if verify {
            Archive::open(&path)
        } else {
            Archive::open_quick(&path)
        };
        match opened {
            Ok(a) => listing
                .backups
                .push(Listed::of(&path, &a.manifest, device, day)),
            Err(_) => listing.ignored += 1,
        }
    }
    listing
        .backups
        .sort_by(|a, b| b.day.cmp(&a.day).then(b.path.cmp(&a.path)));
    listing
}

impl std::fmt::Debug for BackupBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupBuilder")
            .field("target", &self.target)
            .field("entries", &self.files.len())
            .finish_non_exhaustive()
    }
}
