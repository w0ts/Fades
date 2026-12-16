//! The browser and drives that come and go: which tracks are on a drive
//! that is not connected, the music folders' rows, what to do when a
//! drive comes back, and the guest drives.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::drive_watch::{Back, Watched};
use crate::i18n::tr;
use crate::music_folders::{self, FolderState};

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
    /// When each music folder was last scanned (the settings' copy).
    pub(super) scans: BTreeMap<PathBuf, u64>,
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
            scans: BTreeMap::new(),
        }
    }
}

impl Browser {
    /// The name of the drive `path` is on when it is not connected.
    pub fn drive_away(&self, path: &str) -> Option<String> {
        self.scan.drives.away(path)
    }

    /// `drive_away` for a track of the list (tests).
    #[cfg(test)]
    pub fn track_away(&self, id: i64) -> Option<String> {
        self.drive_away(&self.row(id)?.path)
    }

    /// "Drive not connected: <name>", for a track or a folder on it.
    pub fn away_text(name: &str) -> String {
        format!("{} {name}", tr("Drive not connected:"))
    }

    /// Why the audio at `path` cannot be played here, if it cannot: a track
    /// another device synced whose file is not on this one, or a track on a
    /// drive that is not connected.
    pub fn unavailable(&self, path: &str) -> Option<String> {
        if fades_syncdata::is_placeholder(path) {
            return Some(tr("No audio on this device").to_owned());
        }
        self.drive_away(path).map(|name| Self::away_text(&name))
    }

    /// `unavailable` for a track of the list.
    pub fn track_unavailable(&self, id: i64) -> Option<String> {
        self.unavailable(&self.row(id)?.path)
    }

    /// Watches the drives of the collection's tracks and of the music
    /// folders, and the music folders themselves.
    pub(super) fn watch_drives(&mut self) {
        let mounts = self.scan.drives.mounts().clone();
        let tracks = self.rows.iter().map(|r| r.path.as_str());
        let root = self.music_place.root();
        let own = self.folders.iter().map(PathBuf::as_path).chain(root);
        let folders = own.map(Path::to_string_lossy);
        let roots = tracks
            .filter_map(|p| mounts.root_of(p))
            .chain(folders.filter_map(|f| mounts.root_of(&f)))
            .map(|r| r.path)
            .collect();
        self.scan.drives.watch(Watched {
            roots,
            folders: self
                .folders
                .iter()
                .cloned()
                .chain(root.map(Path::to_path_buf))
                .collect(),
        });
    }

    /// The music folder the person chose, while it is not there (at the
    /// watch's last look).
    pub(crate) fn music_folder_away(&self) -> Option<&Path> {
        let root = self.music_place.root()?;
        let drives = &self.scan.drives;
        let away = drives.absent().folders.contains(root)
            || drives.away(&root.to_string_lossy()).is_some();
        away.then_some(root)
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

    /// When each music folder was last scanned, as the settings have it.
    pub fn set_folder_scans(&mut self, scans: BTreeMap<PathBuf, u64>) {
        self.scan.scans = scans;
    }

    /// A music folder's hover text in the FOLDERS section: its path,
    /// whether it is there, its tracks and its last scan (`now` in seconds
    /// since 1970).
    pub fn folder_summary(&self, folder: &Path, now: u64) -> String {
        let state = match self.folder_state(folder) {
            FolderState::Present => tr("Connected").to_owned(),
            FolderState::DriveAway(name) => Self::away_text(&name),
            FolderState::Missing => tr("Folder not found").to_owned(),
        };
        let tracks = self
            .folders
            .iter()
            .zip(self.folder_counts())
            .find(|(f, _)| f.as_path() == folder)
            .map_or(0, |(_, n)| n);
        let scanned = music_folders::scanned_text(now, self.scan.scans.get(folder).copied());
        format!(
            "{}
{state}
{}
{} {scanned}",
            folder.display(),
            super::analysis::count(tracks),
            tr("Scanned")
        )
    }

    /// The music folders' state from what the drive watch found.
    pub fn folder_state(&self, folder: &Path) -> FolderState {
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

    /// Removes `tracks` from the library, but not those loaded on a deck
    /// (said in a toast). Never a file.
    pub(super) fn remove_unloaded(&mut self, tracks: Vec<i64>) {
        let (loaded, ids): (Vec<i64>, Vec<i64>) =
            tracks.into_iter().partition(|id| self.loaded.contains(id));
        if !loaded.is_empty() {
            crate::toast::warning(format!(
                "{} {}",
                loaded.len(),
                tr("track(s) loaded on a deck stay in the collection.")
            ));
        }
        self.delete_tracks(&ids, false);
    }

    /// Opens `folder` in the system's file manager.
    pub fn show_folder(folder: &Path) {
        super::files::open_file(folder);
    }

    /// Leaves out of `tracks` those whose audio is not here (on a drive that
    /// is not connected, or only on another device), and says how many were
    /// left out.
    pub(super) fn without_away(&mut self, tracks: &[i64]) -> Vec<i64> {
        let (away, kept): (Vec<i64>, Vec<i64>) = tracks
            .iter()
            .partition(|&&id| self.track_unavailable(id).is_some());
        if !away.is_empty() {
            self.activity.push(
                crate::activity::Level::Info,
                format!(
                    "{} {}",
                    tr("Left out, audio not here:"),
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
