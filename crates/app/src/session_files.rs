//! Files dropped straight on a deck, which never join the library: what
//! was found of one (its names, analysis, cues and grid) is kept in memory
//! and its stems in a folder of this run's own, until Fades closes. A run
//! that did not end well leaves its folder: the next start removes it.

use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::deck_view::{LoadRequest, Names};
use crate::guests::{GuestTrack, Whose};
use crate::single_instance::with_suffix;

/// Where the runs keep their folders, next to the settings.
pub fn root() -> PathBuf {
    crate::prefs::settings_path().with_file_name("session-files")
}

/// The files dropped on decks since the app started.
#[derive(Debug, Default)]
pub struct SessionFiles {
    /// Where this run's folder goes; none: dropped files get no stems (the
    /// tests that do not ask for them).
    root: Option<PathBuf>,
    /// Made with the first dropped file.
    folder: Option<Folder>,
    known: HashMap<PathBuf, Known>,
    /// The last file's number.
    last: u64,
}

/// What the session knows of a dropped file.
#[derive(Debug)]
struct Known {
    number: u64,
    /// The file as it was then: one written anew since is another track.
    stamp: Option<(u64, SystemTime)>,
    /// How it loads, with what was found and changed so far.
    request: LoadRequest,
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

impl SessionFiles {
    /// At the app's start: clears what ended runs left under `root`.
    pub fn start(root: PathBuf) -> Self {
        clear_leftovers(&root);
        Self {
            root: Some(root),
            ..Self::default()
        }
    }

    /// How the dropped file `path` loads: as the session knows it, or anew.
    pub fn request(&mut self, path: PathBuf) -> LoadRequest {
        self.ready_folder();
        let stamp = stamp(&path);
        if let Some(known) = self.known.get(&path).filter(|k| k.stamp == stamp) {
            return known.request.clone();
        }
        self.last += 1;
        let mut request = LoadRequest::file(path.clone());
        request.names = Names::InTags;
        request.guest = Some(GuestTrack {
            guest: Whose::Dropped(self.last),
            play: fades_library::GuestPlay::default(),
        });
        let known = Known {
            number: self.last,
            stamp,
            request: request.clone(),
        };
        self.known.insert(path, known);
        request
    }

    /// Takes `request`, a dropped file as a deck has it now, for its next
    /// load.
    pub fn keep(&mut self, request: LoadRequest) {
        let Some(Whose::Dropped(number)) = request.guest.as_ref().map(|g| g.guest) else {
            return;
        };
        if let Some(known) = self.known.get_mut(&request.path)
            && known.number == number
        {
            known.request = request;
        }
    }

    /// The stem file of dropped file `number`; none without a folder.
    pub fn stem_file(&self, number: u64) -> Option<PathBuf> {
        let name = format!("{number}.{}", fades_formats::bstem::EXTENSION);
        Some(self.folder.as_ref()?.dir.join(name))
    }

    /// Forgets every file and removes this run's folder (at quit).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn ready_folder(&mut self) {
        if self.folder.is_some() {
            return;
        }
        let Some(root) = &self.root else { return };
        match Folder::make(root) {
            Ok(folder) => self.folder = Some(folder),
            Err(e) => log::warn!(
                "session files: no folder in {}, dropped files get no stems: {e}",
                root.display()
            ),
        }
    }
}

/// A run's folder. The lock file beside it is held from before the folder
/// is there until the run ends, so a folder whose lock is free (or gone)
/// belongs to no running Fades. Dropping it removes both.
#[derive(Debug)]
struct Folder {
    dir: PathBuf,
    lock: PathBuf,
    _held: File,
}

impl Folder {
    fn make(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        if !is_real_folder(root) {
            return Err(io::Error::other("it is a link"));
        }
        let mut n = 0_u32;
        let (dir, lock, held) = loop {
            let dir = root.join(format!("{}-{n}", std::process::id()));
            let lock = lock_of(&dir);
            match File::options().write(true).create_new(true).open(&lock) {
                Ok(held) => break (dir, lock, held),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e),
            }
        };
        let made = held
            .try_lock()
            .map_err(io::Error::from)
            .and_then(|()| fs::create_dir(&dir));
        if let Err(e) = made {
            drop(fs::remove_file(&lock));
            return Err(e);
        }
        Ok(Self {
            dir,
            lock,
            _held: held,
        })
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        remove(&self.dir, &self.lock);
    }
}

fn lock_of(dir: &Path) -> PathBuf {
    with_suffix(dir, ".lock")
}

/// Whether `path` is a folder itself, not a link to one.
fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Removes a run's folder (links in it go, never what they point to), then
/// its lock file.
fn remove(dir: &Path, lock: &Path) {
    for (path, result) in [
        (dir, fs::remove_dir_all(dir)),
        (lock, fs::remove_file(lock)),
    ] {
        if let Err(e) = result
            && e.kind() != ErrorKind::NotFound
        {
            log::warn!("session files: cannot remove {}: {e}", path.display());
        }
    }
}

/// Removes the folders under `root` of runs that ended without doing so. A
/// folder whose lock is held (another Fades runs), or cannot be asked for,
/// stays.
fn clear_leftovers(root: &Path) {
    if !is_real_folder(root) {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let folders = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    for dir in folders.map(|e| e.path()) {
        let lock = lock_of(&dir);
        let held = match File::options().write(true).open(&lock) {
            Ok(file) => match file.try_lock() {
                Ok(()) => Some(file),
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(e)) => {
                    log::warn!("session files: cannot lock {}: {e}", lock.display());
                    continue;
                }
            },
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => {
                log::warn!("session files: cannot open {}: {e}", lock.display());
                continue;
            }
        };
        remove(&dir, &lock);
        drop(held);
        log::info!("session files: removed {} of an earlier run", dir.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-session-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A session under `root` with one dropped file and its stems.
    fn session(root: &Path, file: &Path) -> (SessionFiles, PathBuf) {
        let mut files = SessionFiles::start(root.to_path_buf());
        fs::write(file, b"audio").unwrap();
        files.request(file.to_path_buf());
        let stems = files.stem_file(1).unwrap();
        fs::write(&stems, b"stems").unwrap();
        (files, stems)
    }

    #[test]
    fn what_a_deck_changed_is_there_at_the_next_drop_until_the_file_changes() {
        let dir = scratch("keep");
        let file = dir.join("a.wav");
        fs::write(&file, b"one").unwrap();
        let mut files = SessionFiles::default();
        let mut request = files.request(file.clone());
        assert_eq!(request.names, Names::InTags);
        request.lufs = Some(-9.0);
        request.names = Names::Given;
        files.keep(request.clone());
        let again = files.request(file.clone());
        assert_eq!((again.lufs, again.names), (Some(-9.0), Names::Given));
        assert_eq!(again.guest, request.guest, "the same stems");
        assert_eq!(files.stem_file(1), None, "no folder was asked for");

        fs::write(&file, b"another bounce").unwrap();
        let anew = files.request(file.clone());
        assert_eq!(anew.lufs, None);
        assert_ne!(anew.guest, request.guest, "stems of its own");
        files.keep(request);
        assert_eq!(
            files.request(file).lufs,
            None,
            "a deck still on the earlier one changes nothing"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_that_ends_removes_its_folder_and_nothing_else() {
        let dir = scratch("quit");
        let root = dir.join("session-files");
        let file = dir.join("a.wav");
        let (mut files, stems) = session(&root, &file);
        assert!(stems.starts_with(&root));
        files.clear();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        assert_eq!(fs::read(&file).unwrap(), b"audio");
        assert_eq!(files.stem_file(1), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_start_removes_what_a_killed_run_left_but_not_a_running_ones() {
        let dir = scratch("killed");
        let root = dir.join("session-files");
        let (running, stems) = session(&root, &dir.join("a.wav"));
        // Killed: the folder and its lock file, which nobody holds.
        let left = root.join("1-0");
        fs::create_dir(&left).unwrap();
        fs::write(left.join("1.fstem"), b"stems").unwrap();
        fs::write(lock_of(&left), b"").unwrap();
        // Written by a worker while its run ended: no lock file.
        let late = root.join("2-0");
        fs::create_dir(&late).unwrap();
        fs::write(late.join("1.saving"), b"stems").unwrap();

        let mut next = SessionFiles::start(root.clone());
        assert!(!left.exists() && !lock_of(&left).exists() && !late.exists());
        assert!(stems.is_file(), "the running one's stay");
        next.request(dir.join("a.wav"));
        assert_ne!(next.stem_file(1), running.stem_file(1), "a folder each");
        drop(running);
        assert!(!stems.exists());
        assert!(next.stem_file(1).unwrap().parent().unwrap().is_dir());
        drop(next);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let dir = scratch("links");
        let music = dir.join("Music");
        fs::create_dir(&music).unwrap();
        let song = music.join("song.wav");
        fs::write(&song, b"audio").unwrap();
        let root = dir.join("session-files");
        let left = root.join("1-0");
        fs::create_dir_all(&left).unwrap();
        symlink(&music, left.join("music")).unwrap();
        symlink(&music, root.join("2-0")).unwrap();
        clear_leftovers(&root);
        assert!(!left.exists());
        assert!(song.is_file(), "what the links point to stays");

        let linked = dir.join("linked");
        symlink(&music, &linked).unwrap();
        let mut files = SessionFiles::start(linked);
        files.request(song.clone());
        assert_eq!(files.stem_file(1), None, "no folder behind a link");
        assert_eq!(fs::read_dir(&music).unwrap().count(), 1);
        let _ = fs::remove_dir_all(dir);
    }
}
