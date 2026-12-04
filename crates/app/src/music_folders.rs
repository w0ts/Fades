//! The music folders the app scans: their state, their rows in
//! Preferences, and which of them to scan when a drive comes back.
//!
//! The list itself lives in `Settings::music_folders` (with the time each
//! folder was last scanned in `Settings::folder_scans`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::drive_watch::{Absent, Back, Mounts};
use crate::i18n::tr;

/// Whether a music folder can be scanned now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderState {
    Present,
    /// Its drive is not connected.
    DriveAway(String),
    /// Its drive is there and the folder is not.
    Missing,
}

/// A music folder's state from what the drive watch found (no disk reads).
pub fn state(folder: &Path, absent: &Absent, mounts: &Mounts) -> FolderState {
    let root = mounts.root_of(&folder.to_string_lossy());
    match root {
        Some(root) if absent.roots.contains(&root.path) => FolderState::DriveAway(root.name),
        _ if absent.folders.contains(folder) => FolderState::Missing,
        _ => FolderState::Present,
    }
}

/// A music folder's state now. Reads the disk: never on the UI thread.
pub fn state_now(folder: &Path, mounts: &Mounts) -> FolderState {
    let root = mounts.root_of(&folder.to_string_lossy());
    match root {
        Some(root) if !mounts.present(&root.path) => FolderState::DriveAway(root.name),
        _ if !folder.is_dir() => FolderState::Missing,
        _ => FolderState::Present,
    }
}

/// Whether the track at `path` lies inside `folder`.
pub fn is_under(path: &str, folder: &Path) -> bool {
    fades_library::drives::file_of(path).starts_with(folder)
}

/// How many of `paths` lie inside each of `folders`.
pub fn counts<'a>(paths: impl Iterator<Item = &'a str>, folders: &[PathBuf]) -> Vec<usize> {
    let mut counts = vec![0; folders.len()];
    for path in paths {
        for (n, folder) in counts.iter_mut().zip(folders) {
            if is_under(path, folder) {
                *n += 1;
            }
        }
    }
    counts
}

/// The music folders to scan once something came back: those on a drive
/// connected again and those found again.
pub fn to_rescan(folders: &[PathBuf], back: &Back, mounts: &Mounts) -> Vec<PathBuf> {
    folders
        .iter()
        .filter(|f| {
            back.folders.contains(f)
                || mounts
                    .root_of(&f.to_string_lossy())
                    .is_some_and(|r| back.roots.contains(&r.path))
        })
        .cloned()
        .collect()
}

/// When a folder was last scanned, in words; `now` and `at` in seconds
/// since 1970.
pub fn scanned_text(now: u64, at: Option<u64>) -> String {
    let Some(at) = at else {
        return tr("Never").to_owned();
    };
    let ago = now.saturating_sub(at);
    match ago {
        0..60 => tr("Just now").to_owned(),
        60..3_600 => format!("{} {}", ago / 60, tr("min ago")),
        3_600..86_400 => format!("{} {}", ago / 3_600, tr("h ago")),
        _ => match ago / 86_400 {
            1 => tr("1 day ago").to_owned(),
            days => format!("{days} {}", tr("days ago")),
        },
    }
}

/// Seconds since 1970, now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The scan times of the folders still in the list.
pub fn scans_of(scans: &BTreeMap<PathBuf, u64>, folders: &[PathBuf]) -> BTreeMap<PathBuf, u64> {
    scans
        .iter()
        .filter(|(f, _)| folders.contains(f))
        .map(|(f, t)| (f.clone(), *t))
        .collect()
}

/// One row of the "Folders to scan" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    pub path: PathBuf,
    pub state: FolderState,
    /// Tracks of the collection inside the folder.
    pub tracks: usize,
    pub scanned: Option<u64>,
}

/// What the "Folders to scan" list asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderAction {
    /// Adds the folder and scans it.
    Add(PathBuf),
    Rescan(PathBuf),
    RescanAll,
    /// Shows the folder in the file manager.
    Show(PathBuf),
    /// Takes the folder off the list; `tracks` removes its tracks from
    /// the collection too.
    Remove {
        folder: PathBuf,
        tracks: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mounts() -> Mounts {
        Mounts::system()
    }

    #[test]
    fn a_folder_is_away_with_its_drive_and_missing_on_its_own() {
        let usb = Path::new("/Volumes/USB/Music");
        let home = Path::new("/Users/dj/Music");
        let mut absent = Absent::default();
        assert_eq!(state(usb, &absent, &mounts()), FolderState::Present);
        absent.roots.insert("/Volumes/USB".into());
        absent.folders.insert(usb.to_path_buf());
        assert_eq!(
            state(usb, &absent, &mounts()),
            FolderState::DriveAway("USB".into()),
            "the drive says more than the folder"
        );
        absent.folders.insert(home.to_path_buf());
        assert_eq!(state(home, &absent, &mounts()), FolderState::Missing);
    }

    #[test]
    fn a_folder_on_a_drive_away_is_not_read() {
        let base = std::env::temp_dir().join(format!("fades-folders-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&base));
        let folder = base.join("USB").join("Music");
        std::fs::create_dir_all(&folder).unwrap();
        let mounts = Mounts::under(&base);
        assert_eq!(state_now(&folder, &mounts), FolderState::Present);
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(base.join("USB").join("other.wav"), b"x").unwrap();
        assert_eq!(state_now(&folder, &mounts), FolderState::Missing);
        std::fs::remove_dir_all(base.join("USB")).unwrap();
        assert_eq!(
            state_now(&folder, &mounts),
            FolderState::DriveAway("USB".into())
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn tracks_count_in_every_folder_holding_them() {
        let folders = [
            PathBuf::from("/m"),
            PathBuf::from("/m/House"),
            PathBuf::from("/x"),
        ];
        let paths = [
            "/m/House/a.mp3",
            "/m/b.mp3",
            "/mx/c.mp3",
            "/m/House/d.mp3#1",
        ];
        assert_eq!(counts(paths.into_iter(), &folders), [3, 2, 0]);
        assert!(
            !is_under("/mx/c.mp3", Path::new("/m")),
            "whole folder names"
        );
    }

    #[test]
    fn folders_on_a_drive_back_or_found_again_are_scanned() {
        let folders = [
            PathBuf::from("/Volumes/USB/House"),
            PathBuf::from("/Volumes/USB/Techno"),
            PathBuf::from("/Volumes/SSD/Edits"),
            PathBuf::from("/home/dj/nas"),
        ];
        let back = Back {
            roots: vec!["/Volumes/USB".into()],
            folders: vec![PathBuf::from("/home/dj/nas")],
        };
        assert_eq!(
            to_rescan(&folders, &back, &mounts()),
            [&folders[0], &folders[1], &folders[3]].map(Clone::clone)
        );
        assert_eq!(
            to_rescan(&folders, &Back::default(), &mounts()),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn the_last_scan_reads_in_words() {
        let now = 10_000_000;
        assert_eq!(scanned_text(now, None), "Never");
        assert_eq!(scanned_text(now, Some(now - 5)), "Just now");
        assert_eq!(
            scanned_text(now, Some(now + 5)),
            "Just now",
            "a clock set back"
        );
        assert_eq!(scanned_text(now, Some(now - 125)), "2 min ago");
        assert_eq!(scanned_text(now, Some(now - 7_300)), "2 h ago");
        assert_eq!(scanned_text(now, Some(now - 90_000)), "1 day ago");
        assert_eq!(scanned_text(now, Some(now - 3 * 86_400)), "3 days ago");
    }

    #[test]
    fn removed_folders_forget_their_scan_time() {
        let scans = BTreeMap::from([(PathBuf::from("/a"), 1), (PathBuf::from("/b"), 2)]);
        assert_eq!(
            scans_of(&scans, &[PathBuf::from("/b")]),
            BTreeMap::from([(PathBuf::from("/b"), 2)])
        );
    }
}
