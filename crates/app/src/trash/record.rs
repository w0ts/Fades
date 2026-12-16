//! What Fades' own trash writes beside a deleted file: where it was, when
//! it was deleted and which files are its own. Read field by field: what
//! cannot be read is left at its default, what is not known is ignored.

use std::path::{Path, PathBuf};

use fades_library::KeptTrack;
use serde::{Deserialize, Serialize};

use super::rules::plain_name;
use crate::kits::KitSound;
use crate::set_file::tolerant;

/// The record's file, in an item's folder.
pub const FILE: &str = "record.json";
/// The library's rows of the track, beside the record: read only to put it
/// back.
const TRACK: &str = "track.json";

/// Why a file went to the trash.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    #[default]
    Deleted,
    /// Another device removed it by sharing.
    Sharing { device: String },
}

/// What was deleted, where that decides how it comes back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum What {
    #[default]
    File,
    /// A drum kit: its folder, with the files in it.
    Kit { name: String },
    /// A sound of a drum kit.
    KitSound(Box<LostSound>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LostSound {
    /// The name of the kit it was in.
    pub kit: String,
    pub sound: KitSound,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// Where the file was; of a kit, its folder.
    pub from: String,
    /// The files in the item's folder: the one deleted, then those that go
    /// with it; of a kit, each file in it.
    pub files: Vec<String>,
    /// When it was deleted, in milliseconds since 1970.
    pub deleted_ms: Option<u64>,
    pub bytes: u64,
    /// What its row shows.
    pub name: String,
    pub reason: Reason,
    pub what: What,
}

impl Record {
    /// The record of the item in `dir`: none unless it can be read, says
    /// what it is of (a later version may know more) and names its files by
    /// plain names.
    pub fn read(dir: &Path) -> Option<Self> {
        let bytes = std::fs::read(dir.join(FILE)).ok()?;
        let fields: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        if let Some(what) = fields.get("what") {
            What::deserialize(what).ok()?;
        }
        let record: Self = tolerant(&bytes);
        let sound = !record.files.is_empty() && record.files.iter().all(|f| plain_name(f));
        sound.then_some(record)
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        write_whole(&dir.join(FILE), &serde_json::to_vec_pretty(self)?)
    }

    /// Where the file was. An iPad app's folder has another name after a
    /// reinstall: a place in it is given under today's, `home`.
    pub fn place(&self, home: &Path) -> PathBuf {
        PathBuf::from(crate::dirs::rebase_container(
            &self.from,
            &home.to_string_lossy(),
        ))
    }
}

pub fn write_track(dir: &Path, kept: &KeptTrack) -> std::io::Result<()> {
    write_whole(&dir.join(TRACK), &serde_json::to_vec(kept)?)
}

/// The library's rows of the item in `dir`; none when there are none, or
/// they cannot be read.
pub fn read_track(dir: &Path) -> Option<KeptTrack> {
    let bytes = std::fs::read(dir.join(TRACK)).ok()?;
    serde_json::from_slice(&bytes)
        .map_err(|e| log::warn!("trash: {}: {e}", dir.join(TRACK).display()))
        .ok()
}

/// Removes what this module writes in `dir`.
pub fn remove(dir: &Path) -> std::io::Result<()> {
    for name in [TRACK, FILE] {
        match std::fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Through a file beside it, renamed once it is whole and on the disk.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let temporary = path.with_extension("writing");
    let written = std::fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    });
    if written.is_err() {
        drop(std::fs::remove_file(&temporary));
    }
    written
}
