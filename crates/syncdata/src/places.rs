//! Where each track's file sits in its sender's music folder (its place,
//! `Techno/2024/track.mp3`), so a receiver can file it the same way.
//!
//! One small file, `places.json`, beside the other files of a sender:
//! `records/<device dir>/places.json` in the library folder for the own
//! devices, the root of a cut for playlists shared with someone else, the
//! back folder for audio a guest brings. Only the tracks whose audio is
//! offered are listed. Earlier versions read neither the name nor the
//! shape (they read `*.jsonl` and `catalog.json` by name): to them it is
//! not there, and a receiver without it files by name alone.
//!
//! ```json
//! {"fades_sync_places": 1, "places": {"<uid>": "Techno/2024/track.mp3"}}
//! ```
//!
//! Places are cleaned by the receiver whatever they hold
//! (`fades_library::received::safe_place`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::error::Result;
use crate::shard::{self, RECORDS_DIR};

/// The file's name.
pub const PLACES_FILE: &str = "places.json";
/// The shape written now.
pub const PLACES_FORMAT: u32 = 1;
/// A larger file is not read (a sender lists one line per track).
const MAX_PLACES_BYTES: u64 = 64 << 20;

/// Track identity → place.
pub type Places = BTreeMap<String, String>;

/// The directory of a device's places file in the library folder `root`.
pub fn records_dir(root: &Path, device: &str) -> PathBuf {
    root.join(RECORDS_DIR).join(shard::device_dir(device))
}

/// Writes `places` into `dir` when they differ from the file there (never
/// half written). `true` when written.
pub fn write_at(dir: &Path, places: &Places) -> Result<bool> {
    let text = json!({ "fades_sync_places": PLACES_FORMAT, "places": places }).to_string();
    crate::scope_file::replace(&dir.join(PLACES_FILE), &text)
}

/// The places in `dir`, as far as they can be read: none when the file is
/// missing, too big or not JSON; an entry that is not text is skipped. A
/// later shape keeps whatever it still holds in `places`.
pub fn read_at(dir: &Path) -> Places {
    let path = dir.join(PLACES_FILE);
    let readable = fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_PLACES_BYTES);
    let Some(value) = readable
        .then(|| fs::read(&path).ok())
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Places::new();
    };
    value
        .get("places")
        .and_then(Value::as_object)
        .map_or_else(Map::new, Clone::clone)
        .into_iter()
        .filter_map(|(uid, place)| Some((uid, place.as_str()?.to_owned())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_written_once_and_read_back_tolerantly() {
        let dir = tempfile::tempdir().expect("dir");
        assert!(read_at(dir.path()).is_empty(), "no file: no places");
        let places: Places = [
            ("u1".to_owned(), "Techno/a.mp3".to_owned()),
            ("u2".to_owned(), "b.flac".to_owned()),
        ]
        .into();
        assert!(write_at(dir.path(), &places).expect("write"));
        assert!(!write_at(dir.path(), &places).expect("again"), "unchanged");
        assert_eq!(read_at(dir.path()), places);
        let later = r#"{"fades_sync_places": 9, "places": {"u1": "a.mp3", "u2": 7}, "more": 1}"#;
        fs::write(dir.path().join(PLACES_FILE), later).expect("later");
        assert_eq!(
            read_at(dir.path()),
            Places::from([("u1".to_owned(), "a.mp3".to_owned())])
        );
        fs::write(dir.path().join(PLACES_FILE), "not json").expect("broken");
        assert!(read_at(dir.path()).is_empty());
        let hidden: Vec<String> = fs::read_dir(dir.path())
            .expect("dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(hidden, [PLACES_FILE], "no part file left");
    }
}
