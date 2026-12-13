//! Gives every track of the library its identity, a few files at a time, in
//! the background, while sync is on. A track without an identity is not sent
//! to the other device, so this is what fills the iPad's view of the library.
//!
//! The identity is the hash of the file's audio (`Library::track_uid`); the
//! worker only reads files, it never writes to them. Only tracks without an
//! identity are read, so a pass stopped half way goes on where it was.
//!
//! One worker thread at the lowest priority. While sound plays it follows
//! the background's pace (`background_pace`): one file at a time among the
//! other background work. It reads one file at a time with a pause between
//! files, and it stores each result as it goes,
//! so closing the app loses nothing. It has a library handle of its own (a
//! second connection to the same file) so reading a file never holds the
//! app's library.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use fades_library::Library;

use super::LibrarySource;
use crate::background_pace::{self, Pace};

/// Files taken per round before the deck and the stop flag are looked at again.
const ROUND: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    /// Between two files.
    pub between_files: Duration,
    /// While the background is paced, before the next file.
    pub paused: Duration,
    /// After a pass that identified everything it could and found nothing missing.
    pub idle: Duration,
    /// After a pass that left some files unreadable (a drive away).
    pub retry: Duration,
}

impl Timing {
    pub const USER: Self = Self {
        between_files: Duration::from_millis(25),
        paused: Duration::from_millis(500),
        idle: Duration::from_secs(10),
        retry: Duration::from_secs(120),
    };
}

/// What the worker has done, read by the screen.
#[derive(Debug, Default)]
pub(crate) struct Progress {
    pub identified: AtomicUsize,
    pub total: AtomicUsize,
    /// Files the last pass could not read.
    pub unreadable: AtomicUsize,
    pub paused: AtomicBool,
    /// Passes over the whole library finished since the worker started.
    pub passes: AtomicUsize,
}

impl Progress {
    pub fn snapshot(&self) -> HashProgress {
        HashProgress {
            identified: self.identified.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            unreadable: self.unreadable.load(Ordering::Relaxed),
            paused: self.paused.load(Ordering::Relaxed),
            passes: self.passes.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HashProgress {
    pub identified: usize,
    pub total: usize,
    pub unreadable: usize,
    pub paused: bool,
    pub passes: usize,
}

impl HashProgress {
    pub fn complete(self) -> bool {
        self.identified + self.unreadable >= self.total
    }
}

#[derive(Debug)]
pub(crate) struct Hasher {
    stop: Arc<AtomicBool>,
    pub progress: Arc<Progress>,
    thread: Option<JoinHandle<()>>,
}

/// The library the worker reads and writes: a connection of its own, or (in
/// tests) the shared in-memory one.
enum Handle {
    Own(Box<Library>),
    Shared(Arc<Mutex<Library>>),
}

impl Handle {
    fn open(source: &LibrarySource) -> Result<Self, String> {
        match source {
            LibrarySource::File(path) => Library::open(path)
                .map(|l| Self::Own(Box::new(l)))
                .map_err(|e| e.to_string()),
            LibrarySource::Shared(shared) => Ok(Self::Shared(Arc::clone(shared))),
        }
    }

    fn with<T>(&mut self, f: impl FnOnce(&mut Library) -> T) -> T {
        match self {
            Self::Own(lib) => f(lib),
            Self::Shared(shared) => f(&mut shared.lock().unwrap_or_else(PoisonError::into_inner)),
        }
    }
}

impl Hasher {
    /// Starts the worker, at the background's `pace`.
    pub fn start(source: &LibrarySource, pace: Pace, timing: Timing) -> Result<Self, String> {
        let mut handle = Handle::open(source)?;
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Progress::default());
        let worker = (Arc::clone(&stop), Arc::clone(&progress));
        let thread = std::thread::Builder::new()
            .name("wifisync-identify".into())
            .spawn(move || {
                background_pace::lowest_priority();
                run(&mut handle, &worker.0, &worker.1, &pace, timing);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop,
            progress,
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Sleeps `total` in small steps, so a stop is heard quickly.
fn nap(total: Duration, stop: &AtomicBool) {
    let step = Duration::from_millis(20);
    let mut left = total;
    while !left.is_zero() && !stop.load(Ordering::Relaxed) {
        let now = step.min(left);
        std::thread::sleep(now);
        left -= now;
    }
}

fn count(handle: &mut Handle, progress: &Progress) {
    if let Ok((with, total)) = handle.with(|lib| lib.uid_coverage()) {
        progress.identified.store(with, Ordering::Relaxed);
        progress.total.store(total, Ordering::Relaxed);
    }
}

/// What one pass does: where it is, and what it could not read.
#[derive(Default)]
struct Pass {
    after: i64,
    unreadable: usize,
}

/// Works on one track: reads its file for its identity.
fn work(handle: &mut Handle, id: i64, pass: &mut Pass) {
    pass.after = pass.after.max(id);
    if !matches!(handle.with(|lib| lib.track_uid(id)), Ok(Some(_))) {
        pass.unreadable += 1;
    }
}

fn run(handle: &mut Handle, stop: &AtomicBool, progress: &Progress, pace: &Pace, timing: Timing) {
    let mut pass = Pass::default();
    count(handle, progress);
    while !stop.load(Ordering::Relaxed) {
        let ids = handle
            .with(|lib| lib.tracks_missing_uid(pass.after, ROUND))
            .unwrap_or_default();
        if ids.is_empty() {
            // The pass is over: what is left could not be read.
            progress
                .unreadable
                .store(pass.unreadable, Ordering::Relaxed);
            count(handle, progress);
            progress.passes.fetch_add(1, Ordering::Relaxed);
            let wait = if pass.unreadable > 0 {
                timing.retry
            } else {
                timing.idle
            };
            nap(wait, stop);
            pass = Pass::default();
            continue;
        }
        for id in ids {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let paced = pace.is_paced();
            progress.paused.store(paced, Ordering::Relaxed);
            // One file per turn while paced; the next round continues after
            // the last one tried, so a file that cannot be read is not asked
            // again in this pass.
            let turn = pace.turn();
            work(handle, id, &mut pass);
            drop(turn);
            nap(
                if paced {
                    timing.paused
                } else {
                    timing.between_files
                },
                stop,
            );
        }
        count(handle, progress);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fades_library::FileFacts;

    use super::*;

    const FAST: Timing = Timing {
        between_files: Duration::from_millis(1),
        paused: Duration::from_millis(5),
        idle: Duration::from_millis(20),
        retry: Duration::from_millis(20),
    };

    /// A library of `files` real small files and `missing` that are not there.
    fn library(name: &str, files: usize, missing: usize) -> (Arc<Mutex<Library>>, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("fades-wifi-hash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for i in 0..files {
            let file = dir.join(format!("Synthetic {i}.wav"));
            std::fs::write(&file, format!("synthetic audio bytes {i}")).unwrap();
            paths.push((file, FileFacts::default()));
        }
        for i in 0..missing {
            paths.push((dir.join(format!("Absent {i}.wav")), FileFacts::default()));
        }
        let mut lib = Library::open_in_memory().unwrap();
        lib.add_read_files(paths).unwrap();
        (Arc::new(Mutex::new(lib)), dir)
    }

    fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
        for _ in 0..500 {
            if ready() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}");
    }

    #[test]
    fn every_readable_track_gets_its_identity_and_the_unreadable_are_counted() {
        let (lib, dir) = library("all", 9, 2);
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Pace::default(),
            FAST,
        )
        .unwrap();
        wait_for("the pass", || {
            let p = hasher.progress.snapshot();
            p.identified == 9 && p.unreadable == 2
        });
        let p = hasher.progress.snapshot();
        assert_eq!((p.identified, p.total, p.unreadable), (9, 11, 2));
        assert!(p.complete());
        assert_eq!(
            lib.lock().unwrap().uid_coverage().unwrap(),
            (9, 11),
            "stored as it went"
        );
        hasher.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn while_sound_plays_the_work_waits_its_turn_and_goes_on() {
        let (lib, dir) = library("pause", 6, 0);
        let pace = Pace::default();
        pace.set(true);
        // Other background work holds the one turn: no file is read.
        let other = pace.turn();
        let mut hasher =
            Hasher::start(&LibrarySource::Shared(Arc::clone(&lib)), pace.clone(), FAST).unwrap();
        wait_for("the pace to show", || hasher.progress.snapshot().paused);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            lib.lock().unwrap().uid_coverage().unwrap(),
            (0, 6),
            "nothing read while another track has the turn"
        );
        // Its turn comes during the set: the work goes on, one at a time.
        drop(other);
        wait_for("the work during the set", || {
            hasher.progress.snapshot().identified == 6
        });
        assert!(pace.is_paced(), "still during the set");
        hasher.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_track_added_later_is_picked_up_on_the_next_pass() {
        let (lib, dir) = library("later", 2, 0);
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Pace::default(),
            FAST,
        )
        .unwrap();
        wait_for("the first two", || {
            hasher.progress.snapshot().identified == 2
        });
        let file = dir.join("Synthetic late.wav");
        std::fs::write(&file, "late bytes").unwrap();
        lib.lock()
            .unwrap()
            .add_read_files(vec![(file, FileFacts::default())])
            .unwrap();
        wait_for("the third", || hasher.progress.snapshot().identified == 3);
        hasher.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_worker_stops_promptly() {
        let (lib, dir) = library("stop", 3, 0);
        let slow = Timing {
            idle: Duration::from_secs(60),
            ..FAST
        };
        let mut hasher = Hasher::start(&LibrarySource::Shared(lib), Pace::default(), slow).unwrap();
        wait_for("the pass", || hasher.progress.snapshot().identified == 3);
        let begun = std::time::Instant::now();
        hasher.stop();
        assert!(begun.elapsed() < Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The smallest FLAC file the tag reader accepts, distinct per `n`.
    fn flac(n: u8) -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend_from_slice(&[0x80, 0, 0, 34]);
        out.extend_from_slice(&4096u16.to_be_bytes());
        out.extend_from_slice(&4096u16.to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let packed: u64 = (0xAC44u64 << 44) | (1u64 << 41) | (15u64 << 36) | 0xAC44;
        out.extend_from_slice(&packed.to_be_bytes());
        out.extend_from_slice(&[n; 16]);
        out.extend_from_slice(&[0xff, 0xf8, 0, 0, 0, 0, 0, n]);
        out
    }

    /// `flacs` real FLAC files and one that is not audio, in a library.
    fn flac_library(name: &str, flacs: u8) -> (Arc<Mutex<Library>>, PathBuf, Vec<PathBuf>) {
        let dir =
            std::env::temp_dir().join(format!("fades-wifi-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for n in 0..flacs {
            let file = dir.join(format!("Synthetic {n}.flac"));
            std::fs::write(&file, flac(n)).unwrap();
            files.push(file);
        }
        let other = dir.join("Not audio.mp3");
        std::fs::write(&other, b"not audio").unwrap();
        files.push(other);
        let mut lib = Library::open_in_memory().unwrap();
        lib.add_read_files(
            files
                .iter()
                .map(|f| (f.clone(), FileFacts::default()))
                .collect(),
        )
        .unwrap();
        (Arc::new(Mutex::new(lib)), dir, files)
    }

    #[test]
    fn no_file_is_ever_written_to() {
        let (lib, dir, files) = flac_library("off", 4);
        let before: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
        let mtimes: Vec<_> = files
            .iter()
            .map(|f| std::fs::metadata(f).unwrap().modified().unwrap())
            .collect();
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Pace::default(),
            FAST,
        )
        .unwrap();
        wait_for("the pass", || hasher.progress.snapshot().identified == 5);
        hasher.stop();
        for (n, file) in files.iter().enumerate() {
            assert_eq!(std::fs::read(file).unwrap(), before[n]);
            assert_eq!(
                std::fs::metadata(file).unwrap().modified().unwrap(),
                mtimes[n]
            );
            assert_eq!(fades_library::tag_uid_of(file), None);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
