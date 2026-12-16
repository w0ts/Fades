//! Finds out what would move into a root, off the interface: reads the
//! folders of Fades' own and the library, then `move_plan` decides. Reads
//! only; nothing is made, moved or written.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use fades_library::Library;

use super::layout::{Layout, TrackTags, path_key, same_content};
use super::move_plan::{Found, Places, Plan, Row, Sources, World, plan, sources};
use crate::prefs::Settings;

/// Folders inside folders, at most: a loop of links ends here.
const MAX_DEPTH: usize = 24;

/// What a check looks at.
#[derive(Debug, Clone)]
pub(crate) struct Ask {
    pub places: Places,
    /// The library's file; `None`, or no file there: no track is known.
    pub library: Option<PathBuf>,
    pub settings: Box<Settings>,
    pub root: PathBuf,
    /// The files the decks have loaded.
    pub loaded: BTreeSet<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Checked {
    pub plan: Plan,
    /// The bytes free on the root's disk, when the system says.
    pub free: Option<u64>,
}

/// A check under way, or its result.
#[derive(Debug)]
pub(crate) enum Check {
    Looking(Receiver<Checked>),
    Done(Checked),
    /// It could not run: what the log says.
    Failed,
}

impl Check {
    /// Starts looking, on a thread of its own.
    pub fn start(ask: Ask) -> Self {
        let (send, receive) = channel();
        let started = std::thread::Builder::new()
            .name("move-check".to_owned())
            .spawn(move || {
                // Nobody waits any more when another root was picked.
                let _ = send.send(check(&ask));
            });
        match started {
            Ok(_) => Self::Looking(receive),
            Err(e) => {
                log::error!("setup: the files cannot be looked at: {e}");
                Self::Failed
            }
        }
    }

    /// Takes the result once it is there.
    pub fn poll(&mut self) {
        if let Self::Looking(receive) = self {
            match receive.try_recv() {
                Ok(checked) => *self = Self::Done(checked),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    log::error!("setup: looking at the files stopped early");
                    *self = Self::Failed;
                }
            }
        }
    }

    pub fn done(&self) -> Option<&Checked> {
        match self {
            Self::Done(checked) => Some(checked),
            Self::Looking(_) | Self::Failed => None,
        }
    }
}

fn check(ask: &Ask) -> Checked {
    look(ask).0
}

/// What would move, from which folders, and the files of every track of the
/// library.
pub(crate) fn look(ask: &Ask) -> (Checked, Sources, Vec<PathBuf>) {
    let collections = super::folders::homed(&ask.settings.collections, &ask.root);
    let settings = Settings {
        collections: collections.unwrap_or_else(|| ask.settings.collections.clone()),
        ..(*ask.settings).clone()
    };
    let from = sources(&ask.places, &settings, &folders_in(&ask.places.imports));
    let mut found = Vec::new();
    let inner: BTreeSet<&Path> = from.own.iter().map(|s| s.folder.as_path()).collect();
    for source in &from.own {
        walk(&source.folder, &inner, 0, &mut found);
    }
    let (rows, files) = rows(ask.library.as_deref(), &from, &found);
    let there = nearest(&ask.root);
    let disk = there.and_then(disk_of);
    // Every file of a source is on one disk, but for a folder mounted in it.
    let disks = std::cell::RefCell::new(BTreeMap::new());
    let disk_of_file = |path: &Path| {
        let folder = path.parent().unwrap_or(path).to_path_buf();
        let mut disks = disks.borrow_mut();
        disks
            .entry(folder)
            .or_insert_with_key(|f| disk_of(f))
            .clone()
    };
    let made = plan(
        &from,
        &settings.collections,
        &Layout::new(ask.root.clone()),
        &World {
            found: &found,
            rows: &rows,
            loaded: &ask.loaded,
            exists: &|path| fs::symlink_metadata(path).is_ok(),
            same: &|a, b| {
                same_content(a, b).unwrap_or_else(|e| {
                    log::warn!("setup: cannot compare two files of one name: {e}");
                    false
                })
            },
            elsewhere: &|path| disk_of_file(path) != disk,
        },
    );
    let checked = Checked {
        plan: made,
        free: there.and_then(crate::wifi_sync::space::free_bytes),
    };
    (checked, from, files)
}

/// Whether `dir` is gone, or has no file that is not hidden. Not known to
/// be so while its drive is away.
pub(crate) fn holds_nothing(dir: &Path) -> bool {
    use crate::music_folders::{FolderState, state_now};
    if let FolderState::DriveAway(_) = state_now(dir, &crate::drive_watch::Mounts::system()) {
        return false;
    }
    let mut found = Vec::new();
    walk(dir, &BTreeSet::new(), 0, &mut found);
    found.is_empty()
}

/// `path`, or the first folder above it that exists.
pub(crate) fn nearest(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| p.is_dir())
}

/// What tells the disk of `path` from another: the device, or the drive
/// letter where the system gives none.
fn disk_of(path: &Path) -> Option<String> {
    crate::drive_watch::device_of(path)
        .map(|d| d.to_string())
        .or_else(|| {
            path.components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().to_uppercase())
        })
}

/// The entries of `dir`, sorted, without the hidden ones. A folder that is
/// not there has none.
fn entries(dir: &Path) -> Vec<fs::DirEntry> {
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("setup: cannot read {}: {e}", dir.display());
            }
            return Vec::new();
        }
    };
    let mut all: Vec<fs::DirEntry> = read
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    all.sort_by_key(fs::DirEntry::file_name);
    all
}

fn folders_in(dir: &Path) -> Vec<String> {
    entries(dir)
        .iter()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// The files in `dir`, links left out. A folder that is one of `others` is
/// looked at on its own.
fn walk(dir: &Path, others: &BTreeSet<&Path>, depth: usize, out: &mut Vec<Found>) {
    for entry in entries(dir) {
        let (path, Ok(kind)) = (entry.path(), entry.file_type()) else {
            continue;
        };
        if kind.is_dir() {
            if depth < MAX_DEPTH && !others.contains(path.as_path()) {
                walk(&path, others, depth + 1, out);
            }
        } else if kind.is_file() {
            let bytes = entry.metadata().map_or(0, |m| m.len());
            out.push(Found { path, bytes });
        }
    }
}

/// The library's tracks in the folders of Fades' own, by the file found
/// there, and the files of all its tracks.
fn rows(
    library: Option<&Path>,
    from: &Sources,
    found: &[Found],
) -> (BTreeMap<PathBuf, Row>, Vec<PathBuf>) {
    let Some(file) = library.filter(|f| f.is_file()) else {
        return Default::default();
    };
    read_rows(file, from, found).unwrap_or_else(|e| {
        log::error!("setup: cannot read the library: {e}");
        Default::default()
    })
}

fn read_rows(
    file: &Path,
    from: &Sources,
    found: &[Found],
) -> fades_library::Result<(BTreeMap<PathBuf, Row>, Vec<PathBuf>)> {
    let lib = Library::open(file)?;
    let exact: BTreeSet<&Path> = found.iter().map(|f| f.path.as_path()).collect();
    // The library may write a name in another way than the disk does.
    let alike: BTreeMap<String, &Path> = found
        .iter()
        .map(|f| (path_key(&f.path), f.path.as_path()))
        .collect();
    let (mut rows, mut files) = (BTreeMap::new(), Vec::new());
    for track in lib.tracks()? {
        let written = fades_library::drives::file_of(&track.path);
        let file = if exact.contains(written) {
            written
        } else {
            alike.get(&path_key(written)).copied().unwrap_or(written)
        };
        files.push(file.to_path_buf());
        if from.of(file).is_none() || rows.contains_key(file) {
            continue;
        }
        let sender = lib.received_giver(track.id)?.map(|(_, name)| name);
        let row = Row {
            tags: TrackTags::of(&track, file),
            path: written.to_string_lossy().into_owned(),
            sender,
        };
        rows.insert(file.to_path_buf(), row);
    }
    Ok((rows, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collections::Collections;

    #[test]
    fn a_check_reads_the_folders_and_changes_nothing() {
        let dir = tempfile::tempdir().expect("a folder");
        let home = dir.path().join("Fades");
        let write = |rel: &str| {
            let path = home.join(rel);
            fs::create_dir_all(path.parent().expect("a parent")).expect("made");
            fs::write(&path, rel).expect("written");
            path
        };
        write("Recordings/night.wav");
        write("Recordings/Sets/night.fset");
        write("Recordings/.hidden");
        write("Techno/Grace/a.mp3");
        write("Mine/b.mp3");
        let library = dir.path().join("library.sqlite");
        {
            let mut lib = Library::open(&library).expect("a library");
            lib.add_file(&home.join("Techno/Grace/a.mp3"))
                .expect("added");
        }
        let settings = Settings {
            collections: Collections::from_folders(vec![home.join("Mine")])
                .adopted("id", "Techno", 1, home.join("Techno"))
                .expect("adopted"),
            ..Settings::default()
        };
        let before = walked(&home);
        let mut check = Check::start(Ask {
            places: Places {
                homes: vec![home.clone()],
                imports: dir.path().join("Imported"),
                imports_are_copies: false,
                stay: false,
            },
            library: Some(library),
            settings: Box::new(settings),
            root: dir.path().join("New"),
            loaded: BTreeSet::new(),
        });
        for _ in 0..500 {
            check.poll();
            if check.done().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let checked = check.done().expect("looked within five seconds");
        let to: Vec<String> = checked
            .plan
            .moves
            .iter()
            .map(|m| {
                m.to.strip_prefix(dir.path().join("New"))
                    .expect("in the root")
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(
            to,
            [
                "Recordings/night.wav",
                "Sets/night.fset",
                "Techno/Unknown Artist/Singles/a.mp3"
            ]
        );
        assert_eq!(checked.plan.copied, 0, "the same disk");
        assert!(checked.plan.stays.contains(&home.join("Mine")));
        assert_eq!(walked(&home), before, "nothing moved");
        assert!(!dir.path().join("New").exists());
    }

    fn walked(dir: &Path) -> Vec<Found> {
        let mut out = Vec::new();
        walk(dir, &BTreeSet::new(), 0, &mut out);
        out
    }
}
