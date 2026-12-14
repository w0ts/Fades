//! The app's own storage for music brought in from a USB key or the Files
//! app on a touch device: where it lives, copying a picked folder into it,
//! and which of its files are old enough to clean up. On the iPad the
//! folder is in the app's Documents, so the Files app shows it too.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

/// A month for the cleanup's age: 30 days.
const MONTH: Duration = Duration::from_hours(30 * 24);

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
    /// Every file is counted before the first is copied.
    total: AtomicUsize,
    copied: AtomicUsize,
    failed: AtomicUsize,
    cancelled: AtomicBool,
    finished: AtomicBool,
    current: Mutex<String>,
}

/// What the screen shows of a [`Progress`] at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub copied: usize,
    pub total: usize,
    pub failed: usize,
    pub current: String,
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

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            copied: self.copied.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            current: self
                .current
                .lock()
                .map_or_else(|_| String::new(), |c| c.clone()),
        }
    }

    fn name(&self, name: &str) {
        if let Ok(mut current) = self.current.lock() {
            name.clone_into(&mut current);
        }
    }
}

impl Snapshot {
    /// How far the copy is, 0 to 1.
    #[allow(clippy::cast_precision_loss, reason = "a file count shown as a bar")]
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.copied + self.failed) as f32 / self.total as f32
        }
    }
}

/// What picks the folders the library adds: the system's picker, and on a
/// touch device a copy of each picked folder into [`imports_dir`] (a USB
/// key may be unplugged, and only copied files can be cleaned up later).
/// `progress` follows the copy and ends finished, however it ends.
pub fn pick_music_folders(progress: &Progress) -> Option<Vec<PathBuf>> {
    let answer = pick_and_copy(progress);
    progress.finished.store(true, Ordering::Relaxed);
    answer
}

fn pick_and_copy(progress: &Progress) -> Option<Vec<PathBuf>> {
    let picked = crate::native_dialog::FileDialog::new().pick_folders()?;
    if !cfg!(target_os = "ios") {
        return Some(picked);
    }
    progress.started.store(true, Ordering::Relaxed);
    progress.name("Counting the files…");
    let total: usize = picked.iter().map(|f| count_files(f)).sum();
    progress.total.store(total, Ordering::Relaxed);
    let root = imports_dir();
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
    let failed = progress.snapshot().failed;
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
        progress.name(&name.to_string_lossy());
        match std::fs::copy(entry.path(), target) {
            Ok(_) => progress.copied.fetch_add(1, Ordering::Relaxed),
            Err(e) if e.kind() == io::ErrorKind::StorageFull => return Err(e),
            Err(e) => {
                log::warn!("{}: not copied: {e}", entry.path().display());
                progress.failed.fetch_add(1, Ordering::Relaxed)
            }
        };
    }
    Ok(())
}

/// Whether `name`, a folder in the imports folder, holds music received
/// from another device (where earlier versions put it: `Fades Sync`,
/// `Received from <name>`). Deleting the imports never deletes it: managing
/// received music is not the imports cleanup's job.
pub fn is_received_folder(name: &str) -> bool {
    name == "Fades Sync" || name.starts_with("Received from ")
}

/// Whether the track at `path` is received music kept in the imports
/// folder `root` (see [`is_received_folder`]).
pub fn is_received_import(root: &Path, path: &str) -> bool {
    fades_library::drives::file_of(path)
        .strip_prefix(root)
        .ok()
        .and_then(|rel| rel.components().next())
        .is_some_and(|first| is_received_folder(&first.as_os_str().to_string_lossy()))
}

/// Removes everything in `root` (not `root` itself) but the received music
/// (see [`is_received_folder`]); gives how many items went.
pub fn empty_imports(root: &Path) -> io::Result<usize> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Ok(0);
    };
    let mut count = 0;
    for entry in entries {
        let entry = entry?;
        if is_received_folder(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
        count += 1;
    }
    Ok(count)
}

/// The files of `files` (path, when it was last written) older than
/// `months` months at `now`: what a cleanup offers to delete.
pub fn older_than(
    files: impl IntoIterator<Item = (PathBuf, SystemTime)>,
    now: SystemTime,
    months: u32,
) -> Vec<PathBuf> {
    let Some(cutoff) = now.checked_sub(MONTH * months) else {
        return Vec::new();
    };
    files
        .into_iter()
        .filter(|(_, written)| *written < cutoff)
        .map(|(path, _)| path)
        .collect()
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
        progress.total.store(2, Ordering::Relaxed);
        let to = copy_folder_with(&key, &base.join("Imported"), &progress).unwrap();
        let seen = progress.snapshot();
        assert_eq!((seen.copied, seen.failed), (2, 0));
        assert!((seen.fraction() - 1.0).abs() < f32::EPSILON);
        assert!(to.exists());
        let stopped = Progress::default();
        stopped.cancel();
        assert!(copy_folder_with(&key, &base.join("Imported"), &stopped).is_err());
        assert!(!base.join("Imported/Set 2").exists());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn emptying_the_imports_removes_its_content_but_not_the_folder_or_received_music() {
        let base = scratch("empty");
        std::fs::create_dir_all(base.join("Set/sub")).unwrap();
        std::fs::write(base.join("Set/sub/a.mp3"), b"a").unwrap();
        std::fs::write(base.join("loose.mp3"), b"b").unwrap();
        for kept in ["Fades Sync/abc/u1", "Received from Sam"] {
            std::fs::create_dir_all(base.join(kept)).unwrap();
            std::fs::write(base.join(kept).join("r.mp3"), b"r").unwrap();
        }
        assert_eq!(empty_imports(&base).unwrap(), 2);
        let left: Vec<String> = std::fs::read_dir(&base)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left.len(), 2, "received music is never deleted: {left:?}");
        assert!(base.join("Fades Sync/abc/u1/r.mp3").is_file());
        assert!(is_received_import(
            &base,
            &base.join("Received from Sam/r.mp3").to_string_lossy()
        ));
        assert!(!is_received_import(
            &base,
            &base.join("Set/sub/a.mp3").to_string_lossy()
        ));
        assert!(!is_received_import(&base, "/elsewhere/Fades Sync/a.mp3"));
        assert_eq!(empty_imports(&base.join("none")).unwrap(), 0);
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn only_files_older_than_the_months_are_offered() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_hours(400 * 24);
        let days = |n: u64| now - Duration::from_hours(n * 24);
        let files = vec![
            (PathBuf::from("old"), days(200)),
            (PathBuf::from("edge"), days(89)),
            (PathBuf::from("new"), days(5)),
        ];
        assert_eq!(
            older_than(files.clone(), now, 3),
            vec![PathBuf::from("old")]
        );
        assert_eq!(older_than(files, now, 12), Vec::<PathBuf>::new());
    }
}
