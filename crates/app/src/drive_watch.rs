//! Watches the drives the collection and the music folders live on, the
//! music folders themselves and the drives mounted (for guests), from a
//! thread of its own: the UI only reads what the thread last found, never
//! the disk.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fades_library::drives::{self, Availability, DriveRoot};

use kind::KindCache;
pub use kind::{DriveKind, device_of};

mod kind;

/// What the drive mounted at `mount` is, asked of the system once per mount
/// (and again when another disk takes the place). Blocks on the first ask of
/// a mount: call it from a thread, or rarely.
pub fn kind_of(mount: &Path) -> DriveKind {
    static CACHE: Mutex<Option<KindCache>> = Mutex::new(None);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .get_or_insert_with(KindCache::default)
        .kinds(&[mount.to_path_buf()], kind::probe)
        .pop()
        .unwrap_or(DriveKind::Unknown)
}

/// How often the drives are looked at.
const INTERVAL: Duration = Duration::from_secs(3);

type RootOf = Arc<dyn Fn(&str) -> Option<DriveRoot> + Send + Sync>;
type Probe = Arc<dyn Fn(&Path) -> bool + Send + Sync>;
type Lister = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;
type Classifier = Arc<dyn Fn(&[PathBuf]) -> Vec<DriveKind> + Send + Sync>;

/// Which drive a path is on, and whether a drive is connected.
#[derive(Clone)]
pub struct Mounts {
    root_of: RootOf,
    root_present: Probe,
    /// The drives mounted now, but the system's own. Reads the disk.
    list: Lister,
    /// What each of the drives listed is. Asks the system once per mount.
    kinds: Classifier,
}

impl std::fmt::Debug for Mounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mounts").finish_non_exhaustive()
    }
}

impl Mounts {
    /// The system's drives.
    pub fn system() -> Self {
        Self {
            root_of: Arc::new(drives::drive_root),
            root_present: Arc::new(drives::root_present),
            list: Arc::new(system_mounts),
            kinds: {
                let cache = Arc::new(Mutex::new(KindCache::default()));
                Arc::new(move |mounts| {
                    cache.lock().map_or_else(
                        |_| vec![DriveKind::Unknown; mounts.len()],
                        |mut cache| cache.kinds(mounts, kind::probe),
                    )
                })
            },
        }
    }

    /// Every folder inside `base` counts as a drive (for tests: a drive is
    /// a temporary folder that comes and goes), of a kind not known.
    #[cfg(test)]
    pub fn under(base: &Path) -> Self {
        let parent = base.to_path_buf();
        let under = parent.clone();
        Self {
            // Whole path components, so that `\` on Windows counts as the
            // separator it is there.
            root_of: Arc::new(move |path| {
                let first = Path::new(path)
                    .strip_prefix(&under)
                    .ok()?
                    .components()
                    .next()?;
                let name = first.as_os_str().to_string_lossy().into_owned();
                Some(DriveRoot {
                    path: under.join(&name).display().to_string(),
                    name,
                })
            }),
            root_present: Arc::new(drives::root_present),
            list: Arc::new(move || {
                std::fs::read_dir(&parent).map_or_default(|entries| {
                    entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir() && !hidden(p))
                        .collect()
                })
            }),
            kinds: Arc::new(|mounts| vec![DriveKind::Unknown; mounts.len()]),
        }
    }

    /// The same drives, each of the kind `kind_of` says (tests).
    #[cfg(test)]
    pub fn of_kinds(self, kind_of: impl Fn(&Path) -> DriveKind + Send + Sync + 'static) -> Self {
        Self {
            kinds: Arc::new(move |mounts| mounts.iter().map(|m| kind_of(m)).collect()),
            ..self
        }
    }

    pub fn root_of(&self, path: &str) -> Option<DriveRoot> {
        (self.root_of)(path)
    }

    /// Whether `root` is connected. Reads the disk.
    pub fn present(&self, root: &str) -> bool {
        (self.root_present)(Path::new(root))
    }

    /// The roots of the drives mounted now that may open as guests: not the
    /// system's own, and external or removable (or of a kind the system
    /// cannot tell). Reads the disk; asks the system about new mounts.
    pub fn mounted(&self) -> BTreeSet<String> {
        let mounts = (self.list)();
        let kinds = (self.kinds)(&mounts);
        mounts
            .iter()
            .zip(kinds)
            .filter(|(_, kind)| kind.may_be_guest())
            .map(|(p, _)| p.display().to_string())
            .collect()
    }

    /// Whether the file at `path` can be played now. Reads the disk.
    pub fn availability_now(&self, path: &str) -> Availability {
        drives::availability(
            || drives::file_of(path).is_file(),
            self.root_of(path),
            |root| self.present(&root.path),
        )
    }
}

/// What is watched: drive roots and music folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watched {
    pub roots: BTreeSet<String>,
    pub folders: BTreeSet<PathBuf>,
}

/// What is not there: drives not connected and music folders not found;
/// and what is: the drives mounted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Absent {
    pub roots: BTreeSet<String>,
    pub folders: BTreeSet<PathBuf>,
    /// The roots of every drive mounted that may open as a guest
    /// (`Mounts::mounted`).
    pub mounted: BTreeSet<String>,
}

/// What came back since the last look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Back {
    pub roots: Vec<String>,
    pub folders: Vec<PathBuf>,
}

impl Back {
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty() && self.folders.is_empty()
    }
}

/// Looks at every watched drive and folder. Reads the disk.
pub fn probe(watched: &Watched, mounts: &Mounts) -> Absent {
    Absent {
        roots: watched
            .roots
            .iter()
            .filter(|r| !mounts.present(r))
            .cloned()
            .collect(),
        folders: watched
            .folders
            .iter()
            .filter(|f| !f.is_dir())
            .cloned()
            .collect(),
        mounted: mounts.mounted(),
    }
}

/// Whether a mount is hidden: a dot folder, or one the system keeps for
/// itself (snapshots, recovery).
fn hidden(path: &Path) -> bool {
    path.file_name()
        .map(|n| n.to_string_lossy())
        .is_none_or(|n| n.starts_with('.') || n.starts_with("com.apple.") || n == "Recovery")
}

/// Whether the drive mounted at `drive` is the system's own: it holds the
/// home folder or the app's data, or is the system drive (`system`, e.g.
/// `C:`).
pub fn system_drive(drive: &Path, home: &Path, data: &Path, system: Option<&str>) -> bool {
    let letter = system.is_some_and(|s| {
        let s = s.trim_end_matches(['\\', '/']);
        !s.is_empty()
            && drive
                .to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .eq_ignore_ascii_case(s)
    });
    letter || home.starts_with(drive) || data.starts_with(drive)
}

/// The drives mounted now, but the system's own and hidden ones. Reads the
/// disk.
fn system_mounts() -> Vec<PathBuf> {
    let (home, data) = (crate::dirs::home(), crate::dirs::data());
    let system = std::env::var("SystemDrive").ok();
    fades_library::outside::drives()
        .into_iter()
        .filter(|d| !hidden(d) && !system_drive(d, &home, &data, system.as_deref()))
        .collect()
}

/// What came back between two looks, among what is still watched.
pub fn came_back(before: &Absent, now: &Absent, watched: &Watched) -> Back {
    Back {
        roots: before
            .roots
            .difference(&now.roots)
            .filter(|r| watched.roots.contains(*r))
            .cloned()
            .collect(),
        folders: before
            .folders
            .difference(&now.folders)
            .filter(|f| watched.folders.contains(*f))
            .cloned()
            .collect(),
    }
}

pub struct DriveWatch {
    mounts: Mounts,
    watched: Watched,
    shared: Arc<Mutex<Watched>>,
    /// Wakes the thread; `None` until it runs.
    wake: Option<Sender<()>>,
    /// Whether a thread looks at the drives (not in tests).
    background: bool,
    found_tx: Sender<Absent>,
    found: Receiver<Absent>,
    absent: Absent,
    /// Whether the drives were looked at once.
    known: bool,
}

impl std::fmt::Debug for DriveWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriveWatch")
            .field("watched", &self.watched)
            .field("absent", &self.absent)
            .field("known", &self.known)
            .finish_non_exhaustive()
    }
}

impl DriveWatch {
    /// Watches the system's drives from a thread of its own.
    pub fn system() -> Self {
        Self::new(Mounts::system(), true)
    }

    /// Looks only when asked (`probe_now`), and counts everything as there
    /// until then: for the tests, which never read real drives.
    pub fn offline(mounts: Mounts) -> Self {
        let mut watch = Self::new(mounts, false);
        watch.known = true;
        watch
    }

    fn new(mounts: Mounts, background: bool) -> Self {
        let (found_tx, found) = mpsc::channel();
        Self {
            mounts,
            watched: Watched::default(),
            shared: Arc::default(),
            wake: None,
            background,
            found_tx,
            found,
            absent: Absent::default(),
            known: false,
        }
    }

    pub fn mounts(&self) -> &Mounts {
        &self.mounts
    }

    pub fn absent(&self) -> &Absent {
        &self.absent
    }

    /// What is watched: the user's own drives and music folders.
    pub fn watched(&self) -> &Watched {
        &self.watched
    }

    /// The roots of the drives mounted at the last look.
    pub fn mounted(&self) -> &BTreeSet<String> {
        &self.absent.mounted
    }

    /// Whether the drives were looked at once since the start.
    pub fn known(&self) -> bool {
        self.known
    }

    /// The name of the drive `path` is on when it is not connected.
    pub fn away(&self, path: &str) -> Option<String> {
        let root = self.mounts.root_of(path)?;
        self.absent.roots.contains(&root.path).then_some(root.name)
    }

    /// Watches `watched` from now on; looks at once when it changed.
    pub fn watch(&mut self, watched: Watched) {
        if watched == self.watched {
            return;
        }
        self.watched = watched.clone();
        if let Ok(mut shared) = self.shared.lock() {
            *shared = watched;
        }
        if let Some(wake) = &self.wake {
            // A thread that ended looks no more: nothing to wake.
            let _ = wake.send(());
        }
    }

    /// Takes what the thread found; returns what came back since the last
    /// look (nothing on the first look: that one only says how things are).
    pub fn poll(&mut self, ctx: &eframe::egui::Context) -> Back {
        if self.background && self.wake.is_none() {
            self.spawn(ctx.clone());
        }
        let Some(now) = self.found.try_iter().last() else {
            return Back::default();
        };
        let back = if self.known {
            came_back(&self.absent, &now, &self.watched)
        } else {
            Back::default()
        };
        self.absent = now;
        self.known = true;
        back
    }

    /// Looks at the drives on this thread (tests).
    #[cfg(test)]
    pub fn probe_now(&self) {
        drop(self.found_tx.send(probe(&self.watched, &self.mounts)));
    }

    fn spawn(&mut self, ctx: eframe::egui::Context) {
        let (wake, woken) = mpsc::channel();
        let (shared, mounts, found) = (
            Arc::clone(&self.shared),
            self.mounts.clone(),
            self.found_tx.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("drives".into())
            .spawn(move || look_until_dropped(&woken, &shared, &mounts, &found, &ctx));
        match spawned {
            Ok(_) => self.wake = Some(wake),
            Err(e) => {
                log::warn!("drives: cannot start the watcher: {e}");
                self.background = false;
            }
        }
    }
}

/// The watcher's loop: looks now, then every `INTERVAL` or when woken, and
/// says when something changed; ends when the watch is dropped.
fn look_until_dropped(
    woken: &Receiver<()>,
    shared: &Mutex<Watched>,
    mounts: &Mounts,
    found: &Sender<Absent>,
    ctx: &eframe::egui::Context,
) {
    let mut last = None;
    loop {
        let watched = shared.lock().map_or_default(|w| w.clone());
        let now = probe(&watched, mounts);
        if last.as_ref() != Some(&now) {
            if found.send(now.clone()).is_err() {
                return;
            }
            last = Some(now);
            ctx.request_repaint();
        }
        match woken.recv_timeout(INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set<T: Ord + Clone>(items: &[T]) -> BTreeSet<T> {
        items.iter().cloned().collect()
    }

    #[test]
    fn only_what_is_still_watched_comes_back() {
        let watched = Watched {
            roots: set(&["/Volumes/A".to_owned(), "/Volumes/B".to_owned()]),
            folders: set(&[PathBuf::from("/m")]),
        };
        let before = Absent {
            roots: set(&[
                "/Volumes/A".to_owned(),
                "/Volumes/B".to_owned(),
                "/Volumes/Old".to_owned(),
            ]),
            folders: set(&[PathBuf::from("/m")]),
            mounted: BTreeSet::new(),
        };
        let now = Absent {
            roots: set(&["/Volumes/B".to_owned()]),
            folders: BTreeSet::new(),
            mounted: BTreeSet::new(),
        };
        let back = came_back(&before, &now, &watched);
        assert_eq!(back.roots, ["/Volumes/A"], "Old is no longer watched");
        assert_eq!(back.folders, [PathBuf::from("/m")]);
    }

    #[test]
    fn the_first_look_says_how_things_are_and_later_ones_what_came_back() {
        let base = std::env::temp_dir().join(format!("fades-watch-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&base));
        std::fs::create_dir_all(&base).unwrap();
        let ctx = eframe::egui::Context::default();
        let mut watch = DriveWatch::new(Mounts::under(&base), false);
        let drive = base.join("USB");
        let root = drive.display().to_string();
        assert_eq!(
            watch
                .mounts()
                .root_of(&format!("{root}/a.wav"))
                .unwrap()
                .name,
            "USB"
        );
        watch.watch(Watched {
            roots: set(std::slice::from_ref(&root)),
            folders: BTreeSet::new(),
        });
        assert!(!watch.known());
        watch.probe_now();
        assert!(watch.poll(&ctx).is_empty(), "the first look");
        assert_eq!(watch.away(&format!("{root}/a.wav")).as_deref(), Some("USB"));
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("a.wav"), b"x").unwrap();
        watch.probe_now();
        assert_eq!(watch.poll(&ctx).roots, std::slice::from_ref(&root));
        assert_eq!(watch.away(&format!("{root}/a.wav")), None);
        assert_eq!(*watch.mounted(), set(std::slice::from_ref(&root)));
        std::fs::create_dir_all(base.join(".hidden")).unwrap();
        assert_eq!(watch.mounts().mounted(), set(std::slice::from_ref(&root)));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_systems_own_drives_are_no_guests() {
        let home = Path::new("/Volumes/Work/Users/me");
        let data = Path::new("/Users/me/Library/Fades");
        let system_drive = |d: &str, letter| super::system_drive(Path::new(d), home, data, letter);
        assert!(system_drive("/Volumes/Work", None), "the home folder's");
        assert!(!system_drive("/Volumes/USB", None));
        assert!(system_drive("C:\\", Some("C:")));
        assert!(system_drive("c:/", Some("C:")));
        assert!(!system_drive("E:\\", Some("C:")));
        assert!(hidden(Path::new("/Volumes/.timemachine")));
        assert!(hidden(Path::new(
            "/Volumes/com.apple.TimeMachine.localsnapshots"
        )));
        assert!(!hidden(Path::new("/Volumes/DJ KEY")));
    }
}
