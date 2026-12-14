//! The default music folder moved once from the app's earlier name
//! (`<Music>/Backspn`) to the current one (`<Music>/Fades`): on a start
//! whose saved folders (recordings, samples, sample sets, stems) still lie
//! in the earlier folder, the folder is renamed, the settings and the
//! library's paths inside it follow it. When the current folder exists
//! already, nothing is merged: the settings stay as they are.

use std::fs;
use std::path::{Path, PathBuf};

use crate::prefs::Settings;

/// What a start does with the earlier music folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// No saved folder lies in the earlier folder.
    Nothing,
    /// The current folder exists already: nothing is moved or merged.
    Blocked,
    /// The earlier folder is renamed to the current one.
    Move,
}

/// Whether the folder `from` moves to `to`, from the saved `folders` and
/// whether `to` exists.
pub fn decide(folders: &[&Path], from: &Path, to_exists: bool) -> Decision {
    if !folders.iter().any(|f| f.starts_with(from)) {
        Decision::Nothing
    } else if to_exists {
        Decision::Blocked
    } else {
        Decision::Move
    }
}

/// `path` at the same place under `to` when it is `from` or lies inside it.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

/// The settings' saved folders that decide the move.
fn music_folders(s: &Settings) -> [&Path; 4] {
    [&s.recordings_dir, &s.samples_dir, &s.sets_dir, &s.stems_dir]
}

/// `settings` with every folder saved inside `from` at the same place
/// inside `to`: the four music folders, the collections' folders and when
/// each folder was scanned.
pub fn moved_settings(settings: &Settings, from: &Path, to: &Path) -> Settings {
    let place = |p: &PathBuf| moved(p, from, to).unwrap_or_else(|| p.clone());
    Settings {
        recordings_dir: place(&settings.recordings_dir),
        samples_dir: place(&settings.samples_dir),
        sets_dir: place(&settings.sets_dir),
        stems_dir: place(&settings.stems_dir),
        collections: settings
            .collections
            .with_folders_moved(|p| moved(p, from, to)),
        folder_scans: settings
            .folder_scans
            .iter()
            .map(|(folder, at)| (place(folder), *at))
            .collect(),
        ..settings.clone()
    }
}

/// What [`run`] did.
#[derive(Debug)]
pub enum Outcome {
    Nothing,
    /// The folder was renamed; the settings to use (saved already).
    Moved {
        from: PathBuf,
        to: PathBuf,
        settings: Box<Settings>,
    },
}

/// Moves the earlier music folder when the settings still use it (see the
/// module). Desktop only, and never for a run with its own settings file
/// (`FADES_SETTINGS`). Logs what it did.
pub fn run(settings: &Settings) -> Outcome {
    if fades_formats::env::var_os("FADES_SETTINGS").is_some() {
        return Outcome::Nothing;
    }
    let (from, to) = (crate::dirs::earlier_music(), crate::dirs::music());
    match decide(&music_folders(settings), &from, to.exists()) {
        Decision::Nothing => Outcome::Nothing,
        Decision::Blocked => {
            log::warn!(
                "music folder: the settings use {} but {} exists already; nothing moved",
                from.display(),
                to.display()
            );
            Outcome::Nothing
        }
        Decision::Move => move_folder(settings, from, to),
    }
}

fn move_folder(settings: &Settings, from: PathBuf, to: PathBuf) -> Outcome {
    let Some(settings) = rename(settings, &from, &to) else {
        return Outcome::Nothing;
    };
    if let Err(e) = settings.save() {
        log::warn!("music folder: moved, but the settings could not be saved: {e}");
    }
    log::info!(
        "music folder: moved {} to {}, settings rewritten",
        from.display(),
        to.display()
    );
    Outcome::Moved {
        from,
        to,
        settings: Box::new(settings),
    }
}

/// Renames `from` to `to` and gives the settings that follow it; `None`
/// when the rename fails (across volumes, for one): everything stays.
fn rename(settings: &Settings, from: &Path, to: &Path) -> Option<Settings> {
    match fs::rename(from, to) {
        Ok(()) => Some(moved_settings(settings, from, to)),
        Err(e) => {
            log::warn!(
                "music folder: cannot move {} to {}: {e}; the settings stay as they are",
                from.display(),
                to.display()
            );
            None
        }
    }
}

/// Points the library's tracks and receiving folders inside `from` at the
/// same place inside `to`. Logs what changed.
pub fn repoint_library(lib: &mut fades_library::Library, from: &Path, to: &Path) {
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    let tracks = lib.repoint_folder(&from, &to);
    let roots = lib.repoint_sender_roots(&from, &to);
    match (tracks, roots) {
        (Ok(tracks), Ok(roots)) => log::info!(
            "music folder: {tracks} track paths and {roots} receiving folders now under {to}"
        ),
        (tracks, roots) => log::warn!(
            "music folder: library paths not all moved to {to}: tracks {tracks:?}, receiving folders {roots:?}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "/h/Music/Backspn";
    const NEW: &str = "/h/Music/Fades";

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn only_folders_inside_the_earlier_one_move() {
        let inside = p("/h/Music/Backspn/Stems");
        let new = p("/h/Music/Fades/Stems");
        let other = p("/h/Music/Backspn2/Stems");
        let old = Path::new(OLD);
        assert_eq!(decide(&[&new, &inside], old, false), Decision::Move);
        assert_eq!(decide(&[&new, &inside], old, true), Decision::Blocked);
        assert_eq!(decide(&[&new, &other], old, false), Decision::Nothing);
        assert_eq!(decide(&[&new], old, true), Decision::Nothing);
    }

    #[test]
    fn a_path_keeps_its_place_inside_the_new_folder() {
        let (old, new) = (Path::new(OLD), Path::new(NEW));
        assert_eq!(
            moved(Path::new("/h/Music/Backspn/Sample Sets/a"), old, new),
            Some(p("/h/Music/Fades/Sample Sets/a"))
        );
        assert_eq!(moved(old, old, new), Some(p(NEW)));
        assert_eq!(moved(Path::new("/h/Music/Backspn2"), old, new), None);
        assert_eq!(moved(Path::new("/x"), old, new), None);
    }

    #[test]
    fn settings_inside_the_folder_follow_it_and_the_rest_stay() {
        let mut s = Settings {
            recordings_dir: p("/h/Music/Backspn/Recordings"),
            samples_dir: p("/h/Music/Backspn/Samples"),
            sets_dir: p("/elsewhere/Sets"),
            stems_dir: p("/h/Music/Backspn/Stems"),
            collections: crate::collections::Collections::from_folders(vec![
                p("/h/Music/Backspn/Recordings"),
                p("/m/Techno"),
            ]),
            ..Settings::default()
        };
        s.folder_scans.insert(p("/h/Music/Backspn/Recordings"), 7);
        s.folder_scans.insert(p("/m/Techno"), 8);
        let out = moved_settings(&s, Path::new(OLD), Path::new(NEW));
        assert_eq!(out.recordings_dir, p("/h/Music/Fades/Recordings"));
        assert_eq!(out.samples_dir, p("/h/Music/Fades/Samples"));
        assert_eq!(out.sets_dir, p("/elsewhere/Sets"));
        assert_eq!(out.stems_dir, p("/h/Music/Fades/Stems"));
        assert_eq!(
            out.collections.all_folders(),
            [p("/h/Music/Fades/Recordings"), p("/m/Techno")]
        );
        assert_eq!(
            out.folder_scans.into_iter().collect::<Vec<_>>(),
            [(p("/h/Music/Fades/Recordings"), 7), (p("/m/Techno"), 8)]
        );
        assert_eq!(s.samples_dir, p("/h/Music/Backspn/Samples"), "unchanged");
    }

    #[test]
    fn settings_already_in_the_new_folder_change_nothing() {
        let s = Settings::default();
        assert_eq!(
            decide(&music_folders(&s), &crate::dirs::earlier_music(), true),
            Decision::Nothing
        );
    }

    #[test]
    fn the_folder_is_renamed_with_its_files() {
        let dir = tempfile::tempdir().expect("temp");
        let (from, to) = (dir.path().join("Backspn"), dir.path().join("Fades"));
        fs::create_dir_all(from.join("Recordings")).expect("dir");
        fs::write(from.join("Recordings/a.wav"), b"x").expect("file");
        let s = Settings {
            recordings_dir: from.join("Recordings"),
            ..Settings::default()
        };
        assert_eq!(
            decide(&music_folders(&s), &from, to.exists()),
            Decision::Move
        );
        let settings = rename(&s, &from, &to).expect("renamed");
        assert!(!from.exists());
        assert_eq!(fs::read(to.join("Recordings/a.wav")).expect("moved"), b"x");
        assert_eq!(settings.recordings_dir, to.join("Recordings"));
        // A second start: the settings are in the new folder, nothing moves.
        assert_eq!(
            decide(&music_folders(&settings), &from, to.exists()),
            Decision::Nothing
        );
    }

    #[test]
    fn a_failed_rename_leaves_everything() {
        let dir = tempfile::tempdir().expect("temp");
        let (from, to) = (dir.path().join("missing"), dir.path().join("Fades"));
        let s = Settings::default();
        assert_eq!(rename(&s, &from, &to).map(|s| s.stems_dir), None);
        assert!(!to.exists());
    }
}
