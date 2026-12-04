//! The browser and drives that come and go: which tracks are on a drive
//! that is not connected, the music folders' rows, what to do when a
//! drive comes back, and the guest drives.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::drive_watch::{Back, Watched};
use crate::i18n::tr;
use crate::music_folders::{self, FolderRow};

use super::Browser;

/// Track counts per music folder, for the collection's refresh and the
/// folders they were counted for.
type FolderCounts = Option<(u64, Vec<PathBuf>, Vec<usize>)>;

/// The music folders' scan and the drives the collection lives on.
pub(super) struct FolderScan {
    /// The scan running, if any.
    pub(super) import: Option<super::files::FolderImport>,
    /// Music folders to scan once the scan running ends.
    pub(super) queue: Vec<PathBuf>,
    /// The drives, connected or not.
    pub(super) drives: crate::drive_watch::DriveWatch,
    /// Counts the collection's refreshes.
    pub(super) generation: u64,
    pub(super) counts: std::cell::RefCell<FolderCounts>,
    /// The guest drives plugged in.
    pub(super) guests: super::guests::GuestDrives,
}

impl Default for FolderScan {
    /// Every drive counts as there, and nobody looks: the drives are
    /// watched only for the library on disk (`Browser::open`).
    fn default() -> Self {
        Self {
            import: None,
            queue: Vec::new(),
            drives: crate::drive_watch::DriveWatch::offline(crate::drive_watch::Mounts::system()),
            generation: 0,
            counts: std::cell::RefCell::default(),
            guests: super::guests::GuestDrives::default(),
        }
    }
}

impl Browser {
    /// The name of the drive `path` is on when it is not connected.
    pub fn drive_away(&self, path: &str) -> Option<String> {
        self.scan.drives.away(path)
    }

    /// `drive_away` for a track of the list.
    pub fn track_away(&self, id: i64) -> Option<String> {
        self.drive_away(&self.row(id)?.path)
    }

    /// "Drive not connected: <name>", for a track or a folder on it.
    pub fn away_text(name: &str) -> String {
        format!("{} {name}", tr("Drive not connected:"))
    }

    /// Watches the drives of the collection's tracks and of the music
    /// folders, and the music folders themselves.
    pub(super) fn watch_drives(&mut self) {
        let mounts = self.scan.drives.mounts().clone();
        let tracks = self.rows.iter().map(|r| r.path.as_str());
        let folders = self.folders.iter().map(|f| f.to_string_lossy());
        let roots = tracks
            .filter_map(|p| mounts.root_of(p))
            .chain(folders.filter_map(|f| mounts.root_of(&f)))
            .map(|r| r.path)
            .collect();
        self.scan.drives.watch(Watched {
            roots,
            folders: self.folders.iter().cloned().collect(),
        });
    }

    /// Takes what the drive watch found. When something changed, the
    /// tracks waiting for a drive are measured; returns what came back.
    pub fn poll_drives(&mut self, ctx: &eframe::egui::Context) -> Back {
        let before = self.scan.drives.absent().clone();
        let back = self.scan.drives.poll(ctx);
        if *self.scan.drives.absent() != before {
            // Measures start over, now without the tracks away.
            self.measures_rows = usize::MAX;
        }
        self.sync_guests();
        self.poll_guests();
        back
    }

    /// The music folders that came back and are to be scanned.
    pub fn folders_back(&self, back: &Back) -> Vec<PathBuf> {
        music_folders::to_rescan(&self.folders, back, self.scan.drives.mounts())
    }

    /// The rows of the "Folders to scan" list.
    pub fn folder_rows(&self, scans: &BTreeMap<PathBuf, u64>) -> Vec<FolderRow> {
        let counts = self.folder_counts();
        let (absent, mounts) = (self.scan.drives.absent(), self.scan.drives.mounts());
        self.folders
            .iter()
            .zip(counts)
            .map(|(folder, tracks)| FolderRow {
                path: folder.clone(),
                state: music_folders::state(folder, absent, mounts),
                tracks,
                scanned: scans.get(folder).copied(),
            })
            .collect()
    }

    /// The music folders' state from what the drive watch found.
    pub fn folder_state(&self, folder: &Path) -> music_folders::FolderState {
        music_folders::state(folder, self.scan.drives.absent(), self.scan.drives.mounts())
    }

    /// How many tracks of the collection each music folder holds; counted
    /// again only when the collection or the folders changed.
    fn folder_counts(&self) -> Vec<usize> {
        let mut cache = self.scan.counts.borrow_mut();
        if let Some((generation, folders, counts)) = cache.as_ref()
            && *generation == self.scan.generation
            && *folders == self.folders
        {
            return counts.clone();
        }
        let counts =
            music_folders::counts(self.rows.iter().map(|r| r.path.as_str()), &self.folders);
        *cache = Some((self.scan.generation, self.folders.clone(), counts.clone()));
        counts
    }

    /// The collection's tracks inside `folder`.
    pub fn tracks_under(&self, folder: &Path) -> Vec<i64> {
        self.rows
            .iter()
            .filter(|r| music_folders::is_under(&r.path, folder))
            .map(|r| r.id)
            .collect()
    }

    /// Takes `folder` off the list and, with `tracks`, its tracks out of
    /// the collection (but not those loaded on a deck). Returns the new
    /// list.
    pub fn remove_folder(&mut self, folder: &Path, tracks: bool) -> Vec<PathBuf> {
        if tracks {
            let (loaded, ids): (Vec<i64>, Vec<i64>) = self
                .tracks_under(folder)
                .into_iter()
                .partition(|id| self.loaded.contains(id));
            if !loaded.is_empty() {
                crate::toast::warning(format!(
                    "{} {}",
                    loaded.len(),
                    tr("track(s) loaded on a deck stay in the collection.")
                ));
            }
            self.delete_tracks(&ids, false);
        }
        let folders = self
            .folders
            .iter()
            .filter(|f| f.as_path() != folder)
            .cloned()
            .collect();
        self.set_folders(folders);
        self.folders.clone()
    }

    /// Opens `folder` in the system's file manager.
    pub fn show_folder(folder: &Path) {
        super::files::open_file(folder);
    }

    /// Leaves out of `tracks` those on a drive that is not connected, and
    /// says how many were left out.
    pub(super) fn without_away(&mut self, tracks: &[i64]) -> Vec<i64> {
        let (away, kept): (Vec<i64>, Vec<i64>) = tracks
            .iter()
            .partition(|&&id| self.track_away(id).is_some());
        if !away.is_empty() {
            self.activity.push(
                crate::activity::Level::Info,
                format!(
                    "{} {}",
                    tr("Left out, drive not connected:"),
                    super::analysis::count(away.len())
                ),
            );
        }
        kept
    }

    /// Drives as the tests make them: folders inside `base`.
    #[cfg(test)]
    pub fn set_mounts(&mut self, mounts: crate::drive_watch::Mounts) {
        self.scan.drives = crate::drive_watch::DriveWatch::offline(mounts);
        self.watch_drives();
    }

    /// Looks at the drives at once (tests).
    #[cfg(test)]
    pub fn probe_drives_now(&self) {
        self.scan.drives.probe_now();
    }
}
