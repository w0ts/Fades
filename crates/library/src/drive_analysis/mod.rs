//! A drive's analysis file: what Next ranks a drive's tracks on (tempo and
//! key, the measures, the sound vector, the tags), kept on the drive itself
//! in a Fades folder at its root, so a drive that is not in the library can
//! still be suggested from. Each track is known by its path from the drive's
//! root, with its file's size and modified time: a file that changed since
//! is not trusted. The format, its writer and its reader live here, for the
//! app and the add-ons alike.

pub mod codec;
mod of_library;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub use codec::Decoded;
pub use of_library::from_library;

/// The folder at the drive's root that holds the file.
pub const FOLDER: &str = "Fades";
/// The file's name in [`FOLDER`].
pub const FILE_NAME: &str = "analysis.fanalysis";

/// A sound vector and the model that made it (vectors of different models
/// are never compared).
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub model: String,
    pub vector: Vec<f32>,
}

/// What Next ranks one track on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackAnalysis {
    pub bpm: Option<f64>,
    /// 0..24, majors then minors.
    pub key: Option<u8>,
    /// The genre as matching reads it.
    pub genre: String,
    /// The record label, tidied as matching reads it.
    pub label: String,
    /// The styles the similarity model hears, with their odds.
    pub styles: Vec<(String, f64)>,
    /// The scalar measures, by their stored name (`matching::DIMS`).
    pub measures: Vec<(String, f64)>,
    pub sound: Option<Sound>,
}

/// One track of the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// From the drive's root, `/` between folders.
    pub path: String,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: i64,
    pub analysis: TrackAnalysis,
}

/// Where a drive's file is.
pub fn file(root: &Path) -> PathBuf {
    root.join(FOLDER).join(FILE_NAME)
}

/// `path` from the drive's `root`, `/` between folders; `None` when it is
/// not on that drive.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rest
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// A file's size and modified time (seconds since 1970).
pub fn file_facts(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    let modified = meta.modified().ok()?;
    let seconds = match modified.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).ok()?,
        Err(before) => -i64::try_from(before.duration().as_secs()).ok()?,
    };
    Some((meta.len(), seconds))
}

/// The entry of the file at `path` on the drive at `root`, with
/// `analysis`; `None` when it is not on that drive or cannot be read.
pub fn entry_for(root: &Path, path: &Path, analysis: TrackAnalysis) -> Option<Entry> {
    let (size, modified) = file_facts(path)?;
    Some(Entry {
        path: relative(root, path)?,
        size,
        modified,
        analysis,
    })
}

/// Whether `entry` still describes the file of `facts` (size, modified).
pub fn still_true(entry: &Entry, facts: Option<(u64, i64)>) -> bool {
    facts == Some((entry.size, entry.modified))
}

/// The drive's file as written; `Ok(None)` when there is none.
pub fn read(root: &Path) -> Result<Option<Decoded>, String> {
    match std::fs::read(file(root)) {
        Ok(bytes) => codec::decode(&bytes).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// `decoded` without the entries whose file on the drive at `root` is gone
/// or changed since.
pub fn trusted(root: &Path, decoded: Decoded) -> Decoded {
    let entries = decoded
        .entries
        .into_iter()
        .filter(|e| still_true(e, file_facts(&root.join(&e.path))))
        .collect();
    Decoded { entries, ..decoded }
}

/// The drive's file, its changed entries left out; `Ok(None)` when there
/// is none.
pub fn read_trusted(root: &Path) -> Result<Option<Decoded>, String> {
    Ok(read(root)?.map(|d| trusted(root, d)))
}

/// `older` with `newer` in place of the entries of the same path.
pub fn merged(older: Vec<Entry>, newer: Vec<Entry>) -> Vec<Entry> {
    let fresh: HashSet<&str> = newer.iter().map(|e| e.path.as_str()).collect();
    let kept: Vec<Entry> = older
        .into_iter()
        .filter(|e| !fresh.contains(e.path.as_str()))
        .collect();
    kept.into_iter().chain(newer).collect()
}

/// Writes `entries` as the drive's file, whole or not at all.
pub fn write(root: &Path, entries: &[Entry]) -> Result<(), String> {
    let bytes = codec::encode(entries)?;
    let folder = root.join(FOLDER);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let target = file(root);
    let partial = folder.join(format!("{FILE_NAME}.part"));
    std::fs::write(&partial, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&partial, &target).map_err(|e| {
        drop(std::fs::remove_file(&partial));
        e.to_string()
    })
}

/// Writes `entries` merged into what the drive's file holds and still
/// trusts: `entries` win.
pub fn write_merged(root: &Path, entries: Vec<Entry>) -> Result<Decoded, String> {
    let older = read_trusted(root).ok().flatten().unwrap_or_default();
    let all = merged(older.entries, entries);
    write(root, &all)?;
    Ok(Decoded {
        entries: all,
        skipped: Vec::new(),
    })
}

#[cfg(test)]
mod tests;
