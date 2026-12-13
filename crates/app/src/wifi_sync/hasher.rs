//! Gives every track of the library its identity, a few files at a time, in
//! the background, while sync is on. A track without an identity is not sent
//! to the other device, so this is what fills the iPad's view of the library.
//!
//! The identity is written into the file's own tags (`Library::burn_uid`)
//! while the setting `burn_identity` is on, at a few files a second at most;
//! a file that cannot be written (or with the setting off) gets the hash of
//! its audio bytes instead (`Library::track_uid`). Only tracks not burned
//! yet are touched, so a pass stopped half way goes on where it was.
//!
//! One worker thread. It never runs while a deck plays, it reads one file at
//! a time with a pause between files, and it stores each result as it goes,
//! so closing the app loses nothing. It has a library handle of its own (a
//! second connection to the same file) so reading a file never holds the
//! app's library.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use fades_library::{BurnOutcome, Library};

use super::LibrarySource;

/// Files taken per round before the deck and the stop flag are looked at again.
const ROUND: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    /// Between two files.
    pub between_files: Duration,
    /// After a file was written to: at most a few a second, so a library of
    /// thousands does not hammer the disk.
    pub between_burns: Duration,
    /// While a deck plays.
    pub paused: Duration,
    /// After a pass that identified everything it could and found nothing missing.
    pub idle: Duration,
    /// After a pass that left some files unreadable (a drive away).
    pub retry: Duration,
}

impl Timing {
    pub const USER: Self = Self {
        between_files: Duration::from_millis(25),
        between_burns: Duration::from_millis(250),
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
    /// Starts the worker; `playing` is true while a deck plays.
    pub fn start(
        source: &LibrarySource,
        playing: Arc<AtomicBool>,
        burn: Arc<AtomicBool>,
        timing: Timing,
    ) -> Result<Self, String> {
        let mut handle = Handle::open(source)?;
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Progress::default());
        let worker = (Arc::clone(&stop), Arc::clone(&progress));
        let thread = std::thread::Builder::new()
            .name("wifisync-identify".into())
            .spawn(move || run(&mut handle, &worker.0, &worker.1, &playing, &burn, timing))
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

/// What one pass does: where it is in each list, and what went wrong.
#[derive(Default)]
struct Pass {
    after_burn: i64,
    after_hash: i64,
    unreadable: usize,
    /// Something not written this time (to try again later).
    retry: bool,
}

/// The next few tracks to work on, and whether they are to be burned (else
/// only hashed). Burning takes the tracks not burned yet; what it leaves
/// without any identity (a file that could not be read) is hashed after.
fn next_batch(handle: &mut Handle, burning: bool, pass: &Pass) -> (Vec<i64>, bool) {
    if burning {
        let ids = handle
            .with(|lib| lib.tracks_to_burn(pass.after_burn, ROUND))
            .unwrap_or_default();
        if !ids.is_empty() {
            return (ids, true);
        }
    }
    let ids = handle
        .with(|lib| lib.tracks_missing_uid(pass.after_hash, ROUND))
        .unwrap_or_default();
    (ids, false)
}

/// Works on one track; whether a file was written to.
fn work(handle: &mut Handle, id: i64, burn: bool, pass: &mut Pass) -> bool {
    let mut wrote = false;
    if burn {
        pass.after_burn = id;
        match handle.with(|lib| lib.burn_uid(id)) {
            Ok(BurnOutcome::Burned(_)) => wrote = true,
            Ok(BurnOutcome::AlreadyHad | BurnOutcome::Unsupported) => {}
            Ok(BurnOutcome::Failed(_)) | Err(_) => pass.retry = true,
        }
    }
    pass.after_hash = pass.after_hash.max(id);
    // A track that was not burned keeps (or gets) the identity of its bytes.
    if !matches!(handle.with(|lib| lib.track_uid(id)), Ok(Some(_))) {
        pass.unreadable += 1;
    }
    wrote
}

fn run(
    handle: &mut Handle,
    stop: &AtomicBool,
    progress: &Progress,
    playing: &AtomicBool,
    burn: &AtomicBool,
    timing: Timing,
) {
    let mut pass = Pass::default();
    count(handle, progress);
    while !stop.load(Ordering::Relaxed) {
        let deck = playing.load(Ordering::Relaxed);
        progress.paused.store(deck, Ordering::Relaxed);
        if deck {
            nap(timing.paused, stop);
            continue;
        }
        let (ids, burning) = next_batch(handle, burn.load(Ordering::Relaxed), &pass);
        if ids.is_empty() {
            // The pass is over: what is left could not be read or written.
            progress
                .unreadable
                .store(pass.unreadable, Ordering::Relaxed);
            count(handle, progress);
            progress.passes.fetch_add(1, Ordering::Relaxed);
            let wait = if pass.unreadable > 0 || pass.retry {
                timing.retry
            } else {
                timing.idle
            };
            nap(wait, stop);
            pass = Pass::default();
            continue;
        }
        for id in ids {
            if stop.load(Ordering::Relaxed) || playing.load(Ordering::Relaxed) {
                break;
            }
            // The next round continues after the last one tried, so a file
            // that cannot be read is not asked again in this pass.
            let wrote = work(handle, id, burning, &mut pass);
            nap(
                if wrote {
                    timing.between_burns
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
        between_burns: Duration::from_millis(1),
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
        let playing = Arc::new(AtomicBool::new(false));
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            playing,
            Arc::new(AtomicBool::new(false)),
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
    fn a_playing_deck_pauses_the_work_and_the_end_of_the_set_resumes_it() {
        let (lib, dir) = library("pause", 6, 0);
        let playing = Arc::new(AtomicBool::new(true));
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Arc::clone(&playing),
            Arc::new(AtomicBool::new(false)),
            FAST,
        )
        .unwrap();
        wait_for("the pause to show", || hasher.progress.snapshot().paused);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            lib.lock().unwrap().uid_coverage().unwrap(),
            (0, 6),
            "nothing read during a set"
        );

        playing.store(false, Ordering::Relaxed);
        wait_for("the resume", || hasher.progress.snapshot().identified == 6);
        assert!(!hasher.progress.snapshot().paused);
        hasher.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_track_added_later_is_picked_up_on_the_next_pass() {
        let (lib, dir) = library("later", 2, 0);
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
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
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(lib),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            slow,
        )
        .unwrap();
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
            std::env::temp_dir().join(format!("fades-wifi-burn-{name}-{}", std::process::id()));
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
    fn with_the_setting_on_identities_are_burned_and_unwritable_files_are_hashed() {
        let (lib, dir, files) = flac_library("on", 5);
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(true)),
            FAST,
        )
        .unwrap();
        wait_for("the pass", || {
            let p = hasher.progress.snapshot();
            p.identified == 6 && p.complete()
        });
        for file in &files[..5] {
            assert!(fades_library::tag_uid_of(file).is_some(), "{file:?}");
        }
        assert_eq!(fades_library::tag_uid_of(&files[5]), None);
        let lib = lib.lock().unwrap();
        assert_eq!(lib.tracks_to_burn(0, 10).unwrap(), Vec::<i64>::new());
        assert_eq!(lib.uid_coverage().unwrap(), (6, 6));
        let id = lib.track_by_uid(&fades_library::tag_uid_of(&files[0]).unwrap());
        assert!(id.unwrap().is_some());
        drop(lib);
        hasher.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn with_the_setting_off_no_file_is_ever_touched() {
        let (lib, dir, files) = flac_library("off", 4);
        let before: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
        let mtimes: Vec<_> = files
            .iter()
            .map(|f| std::fs::metadata(f).unwrap().modified().unwrap())
            .collect();
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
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

    #[test]
    fn a_playing_deck_stops_the_writing_too() {
        let (lib, dir, files) = flac_library("deck", 3);
        let playing = Arc::new(AtomicBool::new(true));
        let mut hasher = Hasher::start(
            &LibrarySource::Shared(Arc::clone(&lib)),
            Arc::clone(&playing),
            Arc::new(AtomicBool::new(true)),
            FAST,
        )
        .unwrap();
        wait_for("the pause to show", || hasher.progress.snapshot().paused);
        std::thread::sleep(Duration::from_millis(100));
        assert!(files.iter().all(|f| fades_library::tag_uid_of(f).is_none()));
        playing.store(false, Ordering::Relaxed);
        wait_for("the writing", || {
            fades_library::tag_uid_of(&files[0]).is_some()
        });
        hasher.stop();
        let _ = std::fs::remove_dir_all(dir);
    }
}
