//! Putting a file in the trash because its track left a shared collection on
//! another device, in this order:
//!
//! 1. what the library holds about it is read, and on computers remembered
//!    (`trash::Memory`), so that the file put back is the whole track;
//! 2. what is about to be done is written down;
//! 3. the file goes to the trash, on the round's thread;
//! 4. only then its row goes, without a word to the other devices
//!    (`fades_syncdata::let_go`).
//!
//! When the trash does not take it nothing changes, and the next round tries
//! again. A stop between 3 and 4 is finished by the next round ([`resume`]).

use std::path::{Path, PathBuf};

use fades_library::Library;
use serde::{Deserialize, Serialize};

use crate::trash::{self, Identity, MEMORY_FOLDER, Memory, Put, Reason, Trash};

/// The trash of this device, and where a computer remembers the tracks of
/// the files in it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bin {
    pub trash: Trash,
    pub memory: Option<Memory>,
}

impl Bin {
    pub fn of_this_device() -> Self {
        let trash = Trash::of_this_device();
        let memory = || Memory::new(crate::dirs::data().join(MEMORY_FOLDER));
        Self {
            memory: trash.own().is_none().then(memory),
            trash,
        }
    }
}

/// A file on its way to the trash, whose row goes after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Intent {
    row: i64,
    uid: String,
    file: PathBuf,
}

/// A file to put in the trash.
pub(super) struct Doomed<'a> {
    pub uid: &'a str,
    pub file: &'a Path,
    pub row: i64,
    /// The name of the device that removed it.
    pub by: String,
}

/// How a round does it: this device's ID, its trash, and where what is
/// under way is written down.
pub(super) struct Way<'a> {
    pub device: &'a str,
    pub bin: &'a Bin,
    pub intent: &'a Path,
}

/// Puts `doomed` in the trash and its row out of the library (see the
/// module). An error: the file and the library are as they were.
pub(super) fn put(lib: &mut Library, way: &Way<'_>, doomed: &Doomed<'_>) -> Result<(), String> {
    let kept = lib.keep_track(doomed.row).map_err(|e| e.to_string())?;
    let intent = Intent {
        row: doomed.row,
        uid: doomed.uid.to_owned(),
        file: doomed.file.to_owned(),
    };
    let text = serde_json::to_string(&intent).map_err(|e| e.to_string())?;
    fades_syncdata::scope_file::replace(way.intent, &text).map_err(|e| e.to_string())?;
    let remembered = remember(way.bin, doomed.file, kept.as_ref());
    let put = Put {
        file: doomed.file.to_owned(),
        reason: Reason::Sharing {
            device: doomed.by.clone(),
        },
        kept,
        ..Put::default()
    };
    if let Err(why) = way.bin.trash.put(&put) {
        if let (Some(memory), Some(name)) = (&way.bin.memory, remembered) {
            memory.forget(&name);
        }
        done(way.intent);
        return Err(why);
    }
    // (An error: the next round finds it written down.)
    fades_syncdata::let_go::let_go(lib, way.device, doomed.row).map_err(|e| e.to_string())?;
    done(way.intent);
    Ok(())
}

/// Remembers the track of `file` where the trash keeps only files; the name
/// it goes by there.
fn remember(bin: &Bin, file: &Path, kept: Option<&fades_library::KeptTrack>) -> Option<String> {
    let (memory, kept) = (bin.memory.as_ref()?, kept?);
    let who = Identity::of(file, kept)?;
    memory
        .remember(&who, kept, trash::now_ms())
        .map_err(|e| log::warn!("trash: {} is not remembered: {e}", file.display()))
        .ok()
}

/// What was written down in `intent` is over.
fn done(intent: &Path) {
    if let Err(e) = std::fs::remove_file(intent)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("fades sync: {} stays: {e}", intent.display());
    }
}

/// After a stop halfway: the row of a file that went to the trash goes too.
/// One whose file is still there stays as it is.
pub(super) fn resume(lib: &mut Library, device: &str, intent: &Path) {
    let read = std::fs::read(intent).ok();
    let Some(i) = read.and_then(|t| serde_json::from_slice::<Intent>(&t).ok()) else {
        return;
    };
    let folder_there = i
        .file
        .parent()
        .is_some_and(|d| std::fs::read_dir(d).is_ok());
    if !folder_there {
        // A drive that is not connected: not known yet.
        return;
    }
    let row = lib.row_at_path(&i.file.to_string_lossy()).ok().flatten();
    let same = row.is_some_and(|(id, uid)| id == i.row && uid.as_deref() == Some(&*i.uid));
    if same
        && !i.file.exists()
        && let Err(e) = fades_syncdata::let_go::let_go(lib, device, i.row)
    {
        return log::warn!("fades sync: {} stays listed: {e}", i.file.display());
    }
    done(intent);
}
