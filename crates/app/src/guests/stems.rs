//! Realtime stems of guests' tracks: separated like any track, saved in a
//! scratch folder of each guest, never in the stem cache or on the guest's
//! drive. A guest's folder goes when the guest leaves; the whole scratch
//! folder goes at quit and at the next start.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// The scratch folder's name, in the app's data folder.
pub const FOLDER: &str = "guest-stems";

/// The scratch folder of the guest `guest` under `base`.
pub fn guest_folder(base: &Path, guest: u64) -> PathBuf {
    base.join(guest.to_string())
}

/// The stem file of the guest's track `file`.
pub fn stem_file(base: &Path, guest: u64, file: &Path) -> PathBuf {
    guest_folder(base, guest).join(format!(
        "{:016x}.{}",
        path_hash(file),
        fades_formats::bstem::EXTENSION
    ))
}

/// The separation job's track number of the guest's track `file`: below
/// zero, never a track of the collection; the same file gives the same
/// number, so two decks playing it share the job.
pub fn job_track(file: &Path) -> i64 {
    -1 - i64::try_from(path_hash(file) >> 2).unwrap_or(0)
}

fn path_hash(file: &Path) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut hasher);
    hasher.finish()
}

/// The scratch folder to remove when a separation saved `saved` under
/// `base` for a guest that is not one of `present` any more: it left while
/// its track was separated, and the save made its folder again.
pub fn left_behind(base: &Path, saved: &Path, present: &[u64]) -> Option<PathBuf> {
    let mut parts = saved.strip_prefix(base).ok()?.components();
    let guest: u64 = parts.next()?.as_os_str().to_str()?.parse().ok()?;
    parts.next()?;
    (!present.contains(&guest)).then(|| guest_folder(base, guest))
}

/// Removes `folder` and what is in it; a folder that is not there is fine.
pub fn remove(folder: &Path) {
    match std::fs::remove_dir_all(folder) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("guest stems {}: {e}", folder.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_guest_track_has_its_own_stem_file_and_job() {
        let base = Path::new("/data/guest-stems");
        let a = Path::new("/Volumes/KEY/A/Track.mp3");
        let b = Path::new("/Volumes/KEY/B/Track.mp3");
        assert_eq!(stem_file(base, 3, a), stem_file(base, 3, a));
        assert_ne!(stem_file(base, 3, a), stem_file(base, 3, b), "same name");
        assert!(stem_file(base, 3, a).starts_with(guest_folder(base, 3)));
        assert_eq!(
            stem_file(base, 3, a).extension().and_then(|e| e.to_str()),
            Some(fades_formats::bstem::EXTENSION)
        );
        assert!(job_track(a) < 0 && job_track(b) < 0);
        assert_eq!(job_track(a), job_track(a));
        assert_ne!(job_track(a), job_track(b));
    }

    #[test]
    fn stems_saved_after_their_guest_left_are_left_behind() {
        let base = Path::new("/data/guest-stems");
        let saved = stem_file(base, 3, Path::new("/Volumes/KEY/a.mp3"));
        assert_eq!(
            left_behind(base, &saved, &[1, 2]),
            Some(guest_folder(base, 3))
        );
        assert_eq!(left_behind(base, &saved, &[3]), None, "still here");
        assert_eq!(left_behind(base, Path::new("/elsewhere/3/x"), &[]), None);
        assert_eq!(left_behind(base, &guest_folder(base, 3), &[]), None);
        assert_eq!(left_behind(base, &base.join("tmp/x"), &[]), None);
    }

    #[test]
    fn removing_a_folder_takes_what_is_in_it() {
        let base = std::env::temp_dir().join(format!("fades-guest-stems-{}", std::process::id()));
        let file = stem_file(&base, 1, Path::new("/k/a.wav"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"stems").unwrap();
        remove(&guest_folder(&base, 1));
        assert!(!guest_folder(&base, 1).exists());
        remove(&guest_folder(&base, 1));
        remove(&base);
        assert!(!base.exists());
    }
}
