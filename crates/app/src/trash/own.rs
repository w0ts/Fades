//! Fades' own trash: a folder in the app's data, hidden from every scan and
//! on the same volume as the music, with a folder per deleted file:
//!
//! ```text
//! .trash/keep.json            how long it keeps them
//!       /<item>/record.json   where it was, when it was deleted
//!              /track.json    the library's rows of the track
//!              /files/…       the file, and those that go with it; of a
//!                             drum kit, its folder under this name
//! ```
//!
//! Only files a readable record names are ever deleted, and no link is
//! followed. The record is written before the file is moved, so a file in
//! the trash always has one.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fades_library::KeptTrack;

use super::keep::{self, Kept};
use super::record::{self, Reason, Record, What};
use super::rules::{self, KeepFor, Look};
use super::{Put, companions, is_folder};
use crate::i18n::tr;
use crate::received::placer::move_file;

/// The trash's name in the app's data folder.
pub const FOLDER: &str = ".trash";
const FILES: &str = "files";

/// One change at a time, whichever thread asks, and per trash the date of
/// the last deletion.
static TURN: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());

fn turn() -> MutexGuard<'static, BTreeMap<PathBuf, u64>> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Own {
    root: PathBuf,
}

/// A deleted file, as the Trash page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub deleted_ms: Option<u64>,
    pub bytes: u64,
    pub reason: Reason,
}

/// What is in the trash, the last deleted first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub items: Vec<Item>,
    /// Items whose record cannot be read: left as they are.
    pub unreadable: usize,
    pub keep: KeepFor,
}

impl Listing {
    pub fn bytes(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }
}

/// What deleting for good did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Emptied {
    pub files: usize,
    pub bytes: u64,
    /// What could not be deleted, and why.
    pub problems: Vec<String>,
}

/// A file back from the trash.
#[derive(Debug, Clone, PartialEq)]
pub struct Returned {
    pub id: String,
    pub path: PathBuf,
    pub kept: Option<KeptTrack>,
    pub what: What,
}

impl Own {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Moves `put` in: a rename on the same volume. From another one it is
    /// copied whole first; when there is no room for the copy nothing
    /// changes.
    pub(crate) fn put(&self, put: &Put, now_ms: u64) -> Result<(), String> {
        let mut newest = turn();
        let last = newest.get(&self.root).copied().or_else(|| self.last());
        let deleted_ms = rules::stamp(now_ms, last);
        let id = format!("{deleted_ms:013}-{}", uuid::Uuid::new_v4().simple());
        let dir = self.root.join(id);
        let done = put_in(&dir, put, deleted_ms);
        if done.is_ok() {
            newest.insert(self.root.clone(), deleted_ms);
        } else {
            discard_unfilled(&dir);
        }
        done
    }

    /// When the last file in the trash was deleted.
    fn last(&self) -> Option<u64> {
        self.ids()
            .iter()
            .filter_map(|id| id.split_once('-')?.0.parse().ok())
            .max()
    }

    /// The folders in the trash, links left out.
    fn ids(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect()
    }

    /// The folder of item `id`: none unless it is one of the trash's own.
    fn dir(&self, id: &str) -> Option<PathBuf> {
        let dir = self.root.join(id);
        (rules::plain_name(id) && is_folder(&dir)).then_some(dir)
    }

    pub fn list(&self) -> Listing {
        let mut listing = Listing {
            keep: self.kept().keep,
            ..Listing::default()
        };
        for id in self.ids() {
            let dir = self.root.join(&id);
            let Some(record) = Record::read(&dir) else {
                listing.unreadable += 1;
                continue;
            };
            // Its file is gone (put back, or the app stopped in between).
            if !holds_file(&dir, &record) {
                continue;
            }
            listing.items.push(Item {
                id,
                name: record.name,
                deleted_ms: record.deleted_ms,
                bytes: record.bytes,
                reason: record.reason,
            });
        }
        listing
            .items
            .sort_by(|a, b| (b.deleted_ms, &b.id).cmp(&(a.deleted_ms, &a.id)));
        listing
    }

    /// Moves item `id` back to where it was, beside a file that is there
    /// now. Its record stays until [`Self::forget`]: the library's rows are
    /// the caller's to bring back.
    pub fn put_back(&self, id: &str) -> Result<Returned, String> {
        let _turn = turn();
        let dir = self.dir(id).ok_or_else(|| cannot_read(id))?;
        let record = Record::read(&dir).ok_or_else(|| cannot_read(id))?;
        let (main, beside) = record.files.split_first().ok_or_else(|| cannot_read(id))?;
        let from = record.place(&crate::dirs::home());
        if !from.has_root() {
            return Err(cannot_read(&record.name));
        }
        let failed = |e: std::io::Error| format!("{}: {}", record.name, failure(&e));
        let there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
        if matches!(record.what, What::Kit { .. }) {
            let files = dir.join(FILES);
            if !is_folder(&files) {
                return Err(cannot_read(&record.name));
            }
            let to = rules::free_place(&from, &there);
            to.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(&files, &to))
                .map_err(failed)?;
            return Ok(Returned {
                id: id.to_owned(),
                path: to,
                kept: None,
                what: record.what,
            });
        }
        // What goes with it goes by its name, so that place is to be free
        // too.
        let list_of = crate::track_list::file::beside;
        let to = rules::free_place(&from, &|p| {
            there(p) || (!beside.is_empty() && there(&list_of(p)))
        });
        move_file(&dir.join(FILES).join(main), &to).map_err(failed)?;
        for name in beside {
            if let Err(e) = move_file(&dir.join(FILES).join(name), &list_of(&to)) {
                log::warn!("trash: {name} of {} did not come back: {e}", record.name);
            }
        }
        Ok(Returned {
            id: id.to_owned(),
            path: to,
            kept: record::read_track(&dir),
            what: record.what,
        })
    }

    /// Removes what is left of an item that was put back.
    pub fn forget(&self, id: &str) {
        let _turn = turn();
        if let Some(dir) = self.dir(id)
            && let Some(record) = Record::read(&dir)
            && let Err(e) = delete_item(&dir, &record)
        {
            log::warn!("trash: {e}");
        }
    }

    /// Deletes these items for good, however long they were to stay.
    pub fn delete(&self, ids: &[String]) -> Emptied {
        self.delete_where(ids, |_| true)
    }

    /// How long deleted files stay here.
    fn kept(&self) -> Kept {
        keep::read(&self.root, !self.ids().is_empty())
    }

    /// Takes the person's choice.
    pub fn keep_for(&self, keep: KeepFor) -> std::io::Result<()> {
        let _turn = turn();
        let kept = Kept {
            keep,
            ..self.kept()
        };
        keep::write(&self.root, &kept)
    }

    /// The look at the start and once a day: deletes for good the items
    /// whose time is up, when the clock can be believed.
    pub fn look(&self, now_ms: u64) -> Emptied {
        let kept = {
            let _turn = turn();
            let kept = self.kept();
            let look = rules::look(kept.looked_ms, now_ms);
            if look == Look::Wait {
                return Emptied::default();
            }
            let noted = Kept {
                looked_ms: Some(now_ms),
                ..kept
            };
            // Without the note the next look could not judge the clock.
            if let Err(e) = keep::write(&self.root, &noted) {
                log::warn!("trash: the time of the look is not noted: {e}");
                return Emptied::default();
            }
            if look == Look::Note {
                return Emptied::default();
            }
            kept
        };
        self.purge(kept.keep, now_ms)
    }

    /// Deletes for good the items whose time is up.
    pub(super) fn purge(&self, keep: KeepFor, now_ms: u64) -> Emptied {
        self.delete_where(&self.ids(), |record| {
            rules::due(record.deleted_ms, now_ms, keep)
        })
    }

    /// An item whose file is gone already goes too, uncounted. One whose
    /// record cannot be read is never touched.
    fn delete_where(&self, ids: &[String], wanted: impl Fn(&Record) -> bool) -> Emptied {
        let mut emptied = Emptied::default();
        for id in ids {
            let _turn = turn();
            let Some(dir) = self.dir(id) else { continue };
            let Some(record) = Record::read(&dir) else {
                continue;
            };
            let held = holds_file(&dir, &record);
            if held && !wanted(&record) {
                continue;
            }
            match delete_item(&dir, &record) {
                Ok(()) if held => {
                    emptied.files += 1;
                    emptied.bytes += record.bytes;
                }
                Ok(()) => {}
                Err(e) => emptied.problems.push(format!("{}: {e}", record.name)),
            }
        }
        emptied
    }
}

fn cannot_read(name: &str) -> String {
    format!("{name}: {}", tr("the Trash cannot read this item."))
}

/// Why a file could not be moved.
fn failure(e: &std::io::Error) -> String {
    if e.kind() == ErrorKind::StorageFull {
        tr("there is not enough room.").to_owned()
    } else {
        e.to_string()
    }
}

/// Whether the deleted file itself is in the item's folder.
fn holds_file(dir: &Path, record: &Record) -> bool {
    let files = dir.join(FILES);
    record
        .files
        .first()
        .is_some_and(|main| std::fs::symlink_metadata(files.join(main)).is_ok())
}

fn file_name(file: &Path) -> Option<String> {
    Some(file.file_name()?.to_string_lossy().into_owned())
}

/// The names of the files in a kit's folder, its own file first, and their
/// size. Nothing but files is ever in one: a folder with another in it is
/// not taken.
fn contents(folder: &Path) -> Result<(Vec<String>, u64), String> {
    let (mut names, mut bytes) = (Vec::new(), 0);
    for entry in std::fs::read_dir(folder).map_err(|e| failure(&e))? {
        let entry = entry.map_err(|e| failure(&e))?;
        // (Of a link, the link's.)
        let about = entry.metadata().map_err(|e| failure(&e))?;
        let name = entry.file_name().into_string().ok();
        let name = name.filter(|n| !about.is_dir() && rules::plain_name(n));
        names.push(name.ok_or_else(|| tr("there is more than files in it.").to_owned())?);
        bytes += about.len();
    }
    names.sort_by_key(|n| (n != crate::kits::KIT_FILE, n.clone()));
    Ok((names, bytes))
}

/// Moves a kit's folder in as it is, in one rename: it is here whole or it
/// is where it was.
fn put_kit_in(dir: &Path, put: &Put, deleted_ms: u64) -> Result<(), String> {
    if !is_folder(&put.file) {
        return Err(tr("it is not a folder.").to_owned());
    }
    let (files, bytes) = contents(&put.file)?;
    let record = Record {
        from: put.file.to_string_lossy().into_owned(),
        files,
        deleted_ms: Some(deleted_ms),
        bytes,
        name: shown_name(put, ""),
        reason: put.reason.clone(),
        what: put.what.clone(),
    };
    std::fs::create_dir_all(dir)
        .and_then(|()| record.write(dir))
        .and_then(|()| std::fs::rename(&put.file, dir.join(FILES)))
        .map_err(|e| failure(&e))
}

fn put_in(dir: &Path, put: &Put, deleted_ms: u64) -> Result<(), String> {
    if matches!(put.what, What::Kit { .. }) {
        return put_kit_in(dir, put, deleted_ms);
    }
    let size = |p: &Path| std::fs::symlink_metadata(p).map(|m| m.len());
    let mut bytes = size(&put.file).map_err(|e| failure(&e))?;
    let main = file_name(&put.file).ok_or_else(|| tr("it has no name.").to_owned())?;
    let beside: Vec<(PathBuf, String)> = companions(put)
        .into_iter()
        .filter_map(|c| Some((c.clone(), file_name(&c)?)))
        .collect();
    for (companion, _) in &beside {
        bytes += size(companion).unwrap_or_default();
    }
    let names = std::iter::once(main.clone()).chain(beside.iter().map(|(_, n)| n.clone()));
    let record = Record {
        from: put.file.to_string_lossy().into_owned(),
        files: names.collect(),
        deleted_ms: Some(deleted_ms),
        bytes,
        name: shown_name(put, &main),
        reason: put.reason.clone(),
        what: put.what.clone(),
    };
    let files = dir.join(FILES);
    std::fs::create_dir_all(&files)
        .and_then(|()| record.write(dir))
        .and_then(|()| {
            put.kept
                .as_ref()
                .map_or(Ok(()), |k| record::write_track(dir, k))
        })
        .and_then(|()| move_file(&put.file, &files.join(&main)))
        .map_err(|e| failure(&e))?;
    if std::fs::symlink_metadata(&put.file).is_ok() {
        // Copied from another volume, and the original could not be
        // removed: it stays deleted nowhere.
        return Err(tr("the file cannot be removed from its place.").to_owned());
    }
    for (companion, name) in beside {
        if let Err(e) = move_file(&companion, &files.join(name)) {
            log::warn!("trash: {} stays: {e}", companion.display());
        }
    }
    Ok(())
}

/// The item's name in the list: the track's, the kit's, or the file's.
fn shown_name(put: &Put, file: &str) -> String {
    match &put.what {
        What::Kit { name } => return format!("{name} ({})", tr("drum kit")),
        What::KitSound(lost) => return format!("{} ({})", lost.sound.name, lost.kit),
        What::File => {}
    }
    let (artist, title) = put
        .kept
        .as_ref()
        .map_or(("", ""), |k| (k.artist(), k.title()));
    match (artist.is_empty(), title.is_empty()) {
        (_, true) => file.to_owned(),
        (true, false) => title.to_owned(),
        (false, false) => format!("{artist} - {title}"),
    }
}

/// Takes back what a move that failed made: its file is still where it was.
fn discard_unfilled(dir: &Path) {
    if let Some(record) = Record::read(dir) {
        if let Err(e) = delete_item(dir, &record) {
            log::warn!("trash: {e}");
        }
    } else {
        // Nothing but empty folders can be there without a record.
        drop(std::fs::remove_dir(dir.join(FILES)));
        drop(std::fs::remove_dir(dir));
    }
}

/// Deletes the files `record` names in `dir`, then the record and the empty
/// folder. The record stays while a file does.
fn delete_item(dir: &Path, record: &Record) -> Result<(), String> {
    let files = dir.join(FILES);
    // (A kit that was put back took the folder of the files with it.)
    let gone = std::fs::symlink_metadata(&files).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    if !is_folder(dir) || !(gone || is_folder(&files)) {
        return Err(tr("its folder in the Trash is not one.").to_owned());
    }
    for name in &record.files {
        // What a copy that was cut short left is the file's too.
        for name in [name.clone(), format!(".{name}.part")] {
            let path = files.join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => return Err(tr("it is a folder.").to_owned()),
                // (Of a link, the link alone goes.)
                Ok(_) => std::fs::remove_file(&path).map_err(|e| failure(&e))?,
                Err(_) => {}
            }
        }
    }
    let emptied = if gone {
        Ok(())
    } else {
        std::fs::remove_dir(&files)
    };
    emptied
        .and_then(|()| record::remove(dir))
        .and_then(|()| std::fs::remove_dir(dir))
        .map_err(|e| failure(&e))
}
