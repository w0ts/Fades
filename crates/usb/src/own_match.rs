//! Which track of the user's collection each track of one of our keys was exported from, so
//! the key shows as the user's own on any computer with the same music, whatever its paths.
//!
//! Per track, cheapest first: (a) the record's source path is one of the collection's;
//! (b) the record's content hash is one the collection already stores; (c) a collection file
//! with the same name and the same size as the source is read and its content hash compared.
//! Only tracks (a) and (b) leave unmatched are read for, a few candidates each, within a byte
//! budget for the whole key: a key never makes the whole library be read.

use std::collections::{BTreeMap, HashMap, HashSet};

use fades_library::storage::parse_hash;
use unicode_normalization::UnicodeNormalization;

use crate::manifest::{AUDIO_FIELD, HASH_FIELD, Manifest, SOURCE_FIELD, size_of_audio};

/// One track's entry in our record.
type Entry = BTreeMap<String, String>;

/// At most this many same-named, same-sized collection files are read for one track.
pub const MOST_CANDIDATES: usize = 4;
/// At most this many bytes of the collection's files are read for one key (4 GiB).
pub const MOST_BYTES_READ: u64 = 4 << 30;

/// The user's collection as a key's record is matched against it.
#[derive(Debug, Clone, Default)]
pub struct CollectionIndex {
    paths: HashSet<String>,
    by_hash: HashMap<[u32; 4], String>,
    by_name: HashMap<String, Vec<String>>,
}

impl CollectionIndex {
    /// The collection's track `paths`, and the content hashes it stores (by path). Only
    /// file-based hashes compare with a record's: the library stores no other kind.
    pub fn new(
        paths: impl IntoIterator<Item = String>,
        hashes: impl IntoIterator<Item = (String, [u32; 4])>,
    ) -> Self {
        let paths: HashSet<String> = paths.into_iter().collect();
        let by_hash = hashes
            .into_iter()
            .filter(|(p, _)| paths.contains(p))
            .map(|(p, h)| (h, p))
            .collect();
        let mut by_name: HashMap<String, Vec<String>> = HashMap::new();
        for p in &paths {
            let file = fades_library::paths::local_file(p);
            if let Some(name) = file.and_then(|f| name_key(&f.to_string_lossy())) {
                by_name.entry(name).or_default().push(p.clone());
            }
        }
        for same in by_name.values_mut() {
            same.sort();
        }
        Self {
            paths,
            by_hash,
            by_name,
        }
    }
}

/// A file's name as names compare: the path's last part (after either separator, so a
/// Windows path reads the same on any system), composed and in lower case.
pub fn name_key(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?;
    (!name.is_empty()).then(|| name.nfc().collect::<String>().to_lowercase())
}

/// What matching reads from disk.
pub trait Probe {
    /// The size of the collection's file at `path`.
    fn size(&mut self, path: &str) -> Option<u64>;
    /// The content hash of the collection's file at `path`.
    fn hash(&mut self, path: &str) -> Option<[u32; 4]>;
    /// The size of the copy on the key at `device_path`.
    fn key_size(&mut self, device_path: &str) -> Option<u64>;
}

/// The collection's track by path (a) or by stored hash (b): no file is read.
fn known(entry: &Entry, index: &CollectionIndex) -> Option<String> {
    if let Some(source) = entry.get(SOURCE_FIELD).filter(|s| index.paths.contains(*s)) {
        return Some(source.clone());
    }
    let hash = parse_hash(entry.get(HASH_FIELD)?)?;
    index.by_hash.get(&hash).cloned()
}

/// The collection's file with the same name, size and content as the source (c); `budget`
/// is what may still be read, and is spent by each file read.
fn same_content(
    device_path: &str,
    entry: &Entry,
    index: &CollectionIndex,
    probe: &mut dyn Probe,
    budget: &mut u64,
) -> Option<String> {
    let hash = parse_hash(entry.get(HASH_FIELD)?)?;
    let name = entry
        .get(SOURCE_FIELD)
        .and_then(|s| name_key(s))
        .or_else(|| name_key(device_path))?;
    let named = index.by_name.get(&name)?;
    let size = entry
        .get(AUDIO_FIELD)
        .and_then(|a| size_of_audio(a))
        .or_else(|| probe.key_size(device_path))?;
    let same_size: Vec<&String> = named
        .iter()
        .filter(|p| probe.size(p) == Some(size))
        .take(MOST_CANDIDATES)
        .collect();
    for candidate in same_size {
        if size > *budget {
            return None;
        }
        *budget -= size;
        if probe.hash(candidate) == Some(hash) {
            return Some(candidate.clone());
        }
    }
    None
}

/// For each of the key's tracks (by device path), the collection's track it was exported
/// from, as our record (`manifest`) tells. `None` when no track is: the key is not the
/// user's own. At most `budget` bytes of the collection's files are read.
pub fn own_rows<'a>(
    device_paths: impl IntoIterator<Item = &'a str>,
    manifest: &Manifest,
    index: &CollectionIndex,
    probe: &mut dyn Probe,
    budget: u64,
) -> Option<Vec<Option<String>>> {
    let entries: Vec<(&str, Option<&Entry>)> = device_paths
        .into_iter()
        .map(|d| (d, manifest.get(d)))
        .collect();
    let mut rows: Vec<Option<String>> = entries
        .iter()
        .map(|(_, e)| e.and_then(|e| known(e, index)))
        .collect();
    let mut budget = budget;
    for (row, (device_path, entry)) in rows.iter_mut().zip(&entries) {
        if row.is_some() {
            continue;
        }
        if let Some(entry) = entry {
            *row = same_content(device_path, entry, index, probe, &mut budget);
        }
    }
    rows.iter().any(Option::is_some).then_some(rows)
}

#[cfg(test)]
#[path = "own_match_tests.rs"]
mod tests;
