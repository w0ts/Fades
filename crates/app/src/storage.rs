//! The app's own storage for music brought in from a USB key or the Files
//! app on a touch device: where it lives and copying a picked folder into
//! it. On the iPad the folder is in the app's Documents, so the Files app
//! shows it too.

mod carry;
pub(crate) mod folders;
pub(crate) mod layout;
pub(crate) mod move_begin;
pub(crate) mod move_check;
pub(crate) mod move_folders;
pub(crate) mod move_log;
pub(crate) mod move_plan;
#[cfg(all(test, unix))]
mod move_rehearsal;
pub(crate) mod move_run;
pub(crate) mod mover;
pub(crate) mod root;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::transfer_list::{TransferList, display_name};

/// The folder the imported music is copied into.
pub fn imports_dir() -> PathBuf {
    crate::dirs::home().join("Documents").join("Imported")
}

/// How an import stands, shared between the worker thread that copies and
/// the screen that shows it.
#[derive(Default)]
pub struct Progress {
    /// The Files sheet is closed and the copy has begun.
    started: AtomicBool,
    cancelled: AtomicBool,
    finished: AtomicBool,
    /// The files, one by one: every file is counted before the first is
    /// copied (until then its total is 0).
    files: Mutex<TransferList>,
}

impl Progress {
    pub fn started(&self) -> bool {
        self.started.load(Ordering::Relaxed)
    }

    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }

    /// Stops the copy after the file it is on; what was copied is removed.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// The files as they stand now.
    pub fn snapshot(&self) -> TransferList {
        self.files().clone()
    }

    fn files(&self) -> MutexGuard<'_, TransferList> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The files are counted: `total` of them are to be copied.
    fn counted(&self, total: usize) {
        *self.files() = TransferList::new(total);
    }

    /// The file `path` is being copied: it heads the files to come.
    fn copying(&self, path: &Path) {
        let mut files = self.files();
        let left = files
            .total()
            .saturating_sub(files.arrived() + files.failed());
        let shown = (key_of(path), name_of(path));
        files.set_waiting([shown], left);
    }

    fn copied(&self, path: &Path) {
        self.files().arrive(&key_of(path), &name_of(path));
    }

    fn failed(&self, path: &Path, reason: &str) {
        self.files().fail(&key_of(path), &name_of(path), reason);
    }
}

/// What the list of an import knows a file by, and calls it.
fn key_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn name_of(path: &Path) -> String {
    display_name(&path.file_name().unwrap_or_default().to_string_lossy())
}

/// What picks the folders the library adds: the system's picker, and on a
/// touch device a copy of each picked folder into the folder for imports of
/// `place` (a USB key may be unplugged, and only copied files can be cleaned
/// up later). `progress` follows the copy and ends finished, however it ends.
pub fn pick_music_folders(progress: &Progress, place: &folders::Chosen) -> Option<Vec<PathBuf>> {
    let answer = pick_and_copy(progress, place);
    progress.finished.store(true, Ordering::Relaxed);
    answer
}

fn pick_and_copy(progress: &Progress, place: &folders::Chosen) -> Option<Vec<PathBuf>> {
    let picked = crate::native_dialog::FileDialog::new().pick_folders()?;
    // Given up while the Files app was open: nothing is copied.
    if progress.cancelled() {
        return None;
    }
    if !cfg!(target_os = "ios") {
        return Some(picked);
    }
    if let Err(e) = place.ready() {
        crate::toast::error(e);
        return None;
    }
    progress.started.store(true, Ordering::Relaxed);
    let total: usize = picked.iter().map(|f| count_files(f)).sum();
    progress.counted(total);
    let root = place.imports();
    let mut copied = Vec::new();
    for folder in &picked {
        match copy_folder_with(folder, &root, progress) {
            Ok(to) => copied.push(to),
            Err(e) => crate::toast::error(format!("Cannot import {}: {e}", folder.display())),
        }
        if progress.cancelled() {
            return None;
        }
    }
    let failed = progress.snapshot().failed();
    if failed > 0 {
        crate::toast::warning(format!("{failed} files could not be copied"));
    }
    (!copied.is_empty()).then_some(copied)
}

/// How many files a folder holds, hidden ones left out.
fn count_files(folder: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                count_files(&e.path())
            } else {
                1
            }
        })
        .sum()
}

/// Copies the folder `from` into `root` under its own name (a number after
/// it when that name is taken), files inside it only, never the hidden ones,
/// reporting to `progress`. A cancel stops it and removes its copy. Gives the
/// new folder.
fn copy_folder_with(from: &Path, root: &Path, progress: &Progress) -> io::Result<PathBuf> {
    let name = from
        .file_name()
        .map_or_else(|| "Music".to_owned(), |n| n.to_string_lossy().into_owned());
    let to = free_name(root, &name);
    if let Err(e) = copy_tree(from, &to, progress) {
        // A copy that stopped half way (the device is full) is no use and
        // takes the space it has left: remove it.
        std::fs::remove_dir_all(&to).ok();
        return Err(e);
    }
    if progress.cancelled() {
        std::fs::remove_dir_all(&to).ok();
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    Ok(to)
}

/// `root/name`, or `root/name 2`, `root/name 3`, ... the first not there yet.
fn free_name(root: &Path, name: &str) -> PathBuf {
    let first = root.join(name);
    if !first.exists() {
        return first;
    }
    (2..=u32::MAX)
        .map(|n| root.join(format!("{name} {n}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Copies what is in `from` into `to`. A file that fails is counted and
/// skipped, so one bad file does not stop a whole key.
fn copy_tree(from: &Path, to: &Path, progress: &Progress) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        if progress.cancelled() {
            return Ok(());
        }
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let target = to.join(&name);
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target, progress)?;
            continue;
        }
        let source = entry.path();
        progress.copying(&source);
        match std::fs::copy(&source, target) {
            Ok(_) => progress.copied(&source),
            Err(e) if e.kind() == io::ErrorKind::StorageFull => return Err(e),
            Err(e) => {
                log::warn!("{}: not copied: {e}", source.display());
                progress.failed(&source, &e.to_string());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy_folder(from: &Path, root: &Path) -> io::Result<PathBuf> {
        copy_folder_with(from, root, &Progress::default())
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-storage-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_is_copied_with_its_files_but_not_the_hidden_ones() {
        let base = scratch("copy");
        let key = base.join("KEY/Set");
        std::fs::create_dir_all(key.join("sub")).unwrap();
        std::fs::write(key.join("a.mp3"), b"a").unwrap();
        std::fs::write(key.join("sub/b.mp3"), b"b").unwrap();
        std::fs::write(key.join(".Trashes"), b"x").unwrap();
        let to = copy_folder(&key, &base.join("Imported")).unwrap();
        assert_eq!(to, base.join("Imported/Set"));
        assert_eq!(std::fs::read(to.join("a.mp3")).unwrap(), b"a");
        assert_eq!(std::fs::read(to.join("sub/b.mp3")).unwrap(), b"b");
        assert!(!to.join(".Trashes").exists());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_second_copy_of_the_same_folder_gets_a_number() {
        let base = scratch("again");
        let key = base.join("Set");
        std::fs::create_dir_all(&key).unwrap();
        std::fs::write(key.join("a.mp3"), b"a").unwrap();
        let root = base.join("Imported");
        copy_folder(&key, &root).unwrap();
        let second = copy_folder(&key, &root).unwrap();
        assert_eq!(second, root.join("Set 2"));
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_copy_reports_its_files_and_a_cancel_removes_it() {
        let base = scratch("progress");
        let key = base.join("Set");
        std::fs::create_dir_all(key.join("sub")).unwrap();
        std::fs::write(key.join("a.mp3"), b"a").unwrap();
        std::fs::write(key.join("sub/b.mp3"), b"b").unwrap();
        assert_eq!(count_files(&key), 2);
        let progress = Progress::default();
        progress.counted(2);
        let to = copy_folder_with(&key, &base.join("Imported"), &progress).unwrap();
        let seen = progress.snapshot();
        assert_eq!((seen.arrived(), seen.failed(), seen.waiting()), (2, 0, 0));
        assert!((seen.fraction() - 1.0).abs() < f32::EPSILON);
        let mut names: Vec<&str> = seen.rows().map(|e| e.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["a", "b"], "each file by its name");
        assert!(to.exists());
        let stopped = Progress::default();
        stopped.cancel();
        assert!(copy_folder_with(&key, &base.join("Imported"), &stopped).is_err());
        assert!(!base.join("Imported/Set 2").exists());
        std::fs::remove_dir_all(&base).ok();
    }
}
