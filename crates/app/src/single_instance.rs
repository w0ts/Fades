//! One Fades per library. The first start holds a lock next to the
//! library; a second start leaves the files it was opened with in a wake-up
//! note, and the running copy comes to the front and loads them.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui::{Context, ViewportCommand};

/// How often the running copy looks for a wake-up note.
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// What a start found.
pub enum Start {
    /// No other copy uses this library: this one holds the lock.
    First(Lock),
    /// Another copy runs and was asked to come forward.
    Running,
}

/// The held lock (released when the process ends) and where the wake-up
/// notes land.
pub struct Lock {
    _file: Option<File>,
    note: PathBuf,
}

/// Files handed over by later starts, read on the window's thread.
pub struct Wakes(Receiver<Vec<PathBuf>>);

impl Wakes {
    /// The files of every later start since the last call.
    pub fn take(&self) -> Vec<PathBuf> {
        self.0.try_iter().flatten().collect()
    }
}

/// The lock file of `library`.
pub fn lock_path(library: &Path) -> PathBuf {
    with_suffix(library, ".running")
}

/// The wake-up note of `library`.
pub fn note_path(library: &Path) -> PathBuf {
    with_suffix(library, ".wake")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The note's text: one path a line (an empty note only wakes).
pub fn encode(files: &[PathBuf]) -> String {
    let mut text = String::new();
    for file in files.iter().filter_map(|f| f.to_str()) {
        text.push_str(file);
        text.push('\n');
    }
    text
}

pub fn decode(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Takes the lock of `library`, or hands `files` to the copy that holds it.
/// A lock that cannot be taken for another reason (a disk that does not
/// lock) lets this start go on, as before the guard.
pub fn claim(library: &Path, files: &[PathBuf]) -> Start {
    let lock = lock_path(library);
    let note = note_path(library);
    if let Some(dir) = lock.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let file = match File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock)
    {
        Ok(file) => file,
        Err(e) => {
            log::warn!("cannot open {}: {e}; no single-copy guard", lock.display());
            return Start::First(Lock { _file: None, note });
        }
    };
    match file.try_lock() {
        Ok(()) => {
            // A note left while no copy ran is stale.
            let _ = fs::remove_file(&note);
            Start::First(Lock {
                _file: Some(file),
                note,
            })
        }
        Err(TryLockError::WouldBlock) => {
            leave_note(&note, files);
            Start::Running
        }
        Err(TryLockError::Error(e)) => {
            log::warn!("cannot lock {}: {e}; no single-copy guard", lock.display());
            Start::First(Lock { _file: None, note })
        }
    }
}

fn leave_note(note: &Path, files: &[PathBuf]) {
    let part = with_suffix(note, ".part");
    let written = fs::write(&part, encode(files)).and_then(|()| fs::rename(&part, note));
    if let Err(e) = written {
        log::warn!("cannot wake the running copy: {e}");
    }
}

impl Lock {
    /// Watches for wake-up notes: each one brings the window forward and
    /// its files arrive through the returned [`Wakes`]. The lock stays held
    /// as long as the watcher runs.
    pub fn watch(self, ctx: Context) -> Wakes {
        let (tx, rx) = channel();
        let started = std::thread::Builder::new()
            .name("wake-up notes".into())
            .spawn(move || watch(&self, &ctx, &tx));
        if let Err(e) = started {
            log::warn!("wake-up notes not watched: {e}");
        }
        Wakes(rx)
    }
}

fn watch(lock: &Lock, ctx: &Context, tx: &Sender<Vec<PathBuf>>) {
    loop {
        std::thread::sleep(LOOK_EVERY);
        let Ok(text) = fs::read_to_string(&lock.note) else {
            continue;
        };
        let _ = fs::remove_file(&lock.note);
        if tx.send(decode(&text)).is_err() {
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-single-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("library.sqlite")
    }

    #[test]
    fn paths_sit_next_to_the_library() {
        let lib = Path::new("/data/Fades/library.sqlite");
        assert_eq!(
            lock_path(lib),
            Path::new("/data/Fades/library.sqlite.running")
        );
        assert_eq!(note_path(lib), Path::new("/data/Fades/library.sqlite.wake"));
    }

    #[test]
    fn a_note_carries_the_files() {
        let files = vec![PathBuf::from("/m/a b.mp3"), PathBuf::from("/m/c.flac")];
        assert_eq!(decode(&encode(&files)), files);
        assert!(decode(&encode(&[])).is_empty(), "an empty note only wakes");
    }

    #[test]
    fn a_second_start_leaves_its_files_for_the_first() {
        let lib = library("second");
        let Start::First(first) = claim(&lib, &[]) else {
            panic!("the first start holds the lock");
        };
        let files = vec![PathBuf::from("/m/track.mp3")];
        assert!(matches!(claim(&lib, &files), Start::Running));
        let note = fs::read_to_string(note_path(&lib)).unwrap();
        assert_eq!(decode(&note), files);
        drop(first);
        assert!(
            matches!(claim(&lib, &[]), Start::First(_)),
            "the lock goes with the copy that held it"
        );
        assert!(!note_path(&lib).exists(), "a stale note is cleared");
        let _ = fs::remove_dir_all(lib.parent().unwrap());
    }
}
