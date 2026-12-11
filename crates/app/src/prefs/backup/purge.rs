//! Removing the backups a device made, for a device that keeps none: only
//! Fades' own files in its own backup folders. An archive goes only when its
//! manifest names this device, so one another device put in a shared or cloud
//! folder stays, and so does every file that is not one of ours.

use std::path::{Path, PathBuf};

use fades_library::backup::{Archive, parse_name};

/// What the name of a safety copy made before a sync carries.
const BEFORE_SYNC: &str = " before-sync-";

/// Which folder a file was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// The library's `Backup` folder, in the app's own data.
    LibraryCopies,
    /// The folder a backup's library copy is made in.
    Work,
    /// Fades Sync's safety copies, in the app's own data.
    Safety,
    /// A folder of backup archives: the chosen or the default one.
    Archives,
}

/// Whether the file `name` in `place` is a backup this device made. `maker`:
/// the device in its manifest (none: not a finished archive). `own`: this
/// device's id for that folder.
pub(super) fn is_own_backup(place: Place, name: &str, maker: Option<&str>, own: &str) -> bool {
    let by_us = !own.is_empty() && maker == Some(own);
    let safety = |n: &str| parse_name(n).is_some_and(|(d, _)| d.contains(BEFORE_SYNC));
    match place {
        Place::LibraryCopies => is_library_copy(name),
        Place::Work => is_work_copy(name),
        // An unfinished one has no manifest; the folder is the app's own.
        Place::Safety => name
            .strip_suffix(".part")
            .map_or_else(|| safety(name) && by_us, safety),
        Place::Archives => parse_name(name).is_some() && by_us,
    }
}

/// `library_<year>y<mm>m<dd>d_<hh>h<mm>m<ss>s.sqlite`, or its `.partial`.
fn is_library_copy(name: &str) -> bool {
    name.strip_suffix(".sqlite")
        .or_else(|| name.strip_suffix(".partial"))
        .and_then(|stem| stem.strip_prefix("library_"))
        .is_some_and(|stamp| {
            let shape: String = stamp
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            shape == "0000y00m00d_00h00m00s"
        })
}

/// `library-<process>.sqlite` and its working files.
fn is_work_copy(name: &str) -> bool {
    let name = ["-wal", "-shm", "-journal"]
        .iter()
        .find_map(|s| name.strip_suffix(s))
        .unwrap_or(name);
    name.strip_prefix("library-")
        .and_then(|n| n.strip_suffix(".sqlite"))
        .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
}

/// Where to look, and who this device is.
#[derive(Debug, Clone)]
pub(super) struct Targets {
    pub library_copies: PathBuf,
    pub work: PathBuf,
    pub safety: PathBuf,
    /// The id in the manifests of the safety copies.
    pub sync_id: String,
    pub folders: Vec<PathBuf>,
    /// The id in the manifests of the daily and the manual backups.
    pub backup_id: String,
}

/// Removes them (reads folders and manifests: not for the screen's thread).
/// Gives how many files went.
pub(super) fn run(t: &Targets) -> usize {
    sweep(&t.library_copies, Place::LibraryCopies, "")
        + sweep(&t.work, Place::Work, "")
        + sweep(&t.safety, Place::Safety, &t.sync_id)
        + t.folders
            .iter()
            .map(|f| sweep(f, Place::Archives, &t.backup_id))
            .sum::<usize>()
}

/// Plain files only: never a folder or a link.
fn sweep(dir: &Path, place: Place, own: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|k| k.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let maker = parse_name(&name)
            .and_then(|_| Archive::open_quick(&path).ok())
            .map(|a| a.manifest.device_id);
        if !is_own_backup(place, &name, maker.as_deref(), own) {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => removed += 1,
            Err(e) => log::warn!("cannot remove the backup {}: {e}", path.display()),
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZIP: &str = "Fades Backup iPad 2026-12-01.zip";
    const SAFE: &str = "Fades Backup iPad before-sync-123 2026-12-01.zip";

    #[test]
    fn an_archive_goes_only_when_this_device_made_it() {
        let own = |name, maker, id| is_own_backup(Place::Archives, name, maker, id);
        assert!(own(ZIP, Some("me"), "me"));
        assert!(!own(ZIP, Some("the-mac"), "me"), "another device's");
        assert!(!own(ZIP, None, "me"), "damaged or unfinished");
        assert!(!own(ZIP, Some(""), ""), "no id matches nothing");
        assert!(!own("holiday.zip", Some("me"), "me"), "not our name");
        assert!(!own(&format!("{ZIP}.part"), None, "me"));
    }

    #[test]
    fn safety_copies_go_by_maker_and_unfinished_ones_by_name() {
        let own = |name: &str, maker: Option<&str>| is_own_backup(Place::Safety, name, maker, "me");
        assert!(own(SAFE, Some("me")));
        assert!(!own(SAFE, Some("other")));
        assert!(!own(ZIP, Some("me")), "not a safety copy");
        assert!(own(&format!("{SAFE}.part"), None));
        assert!(!own("notes.part", None));
    }

    #[test]
    fn only_library_copies_with_the_exact_name_go() {
        let copy = |name| is_own_backup(Place::LibraryCopies, name, None, "");
        assert!(copy("library_2026y12m01d_08h30m00s.sqlite"));
        assert!(copy("library_2026y12m01d_08h30m00s.partial"));
        assert!(!copy("library.sqlite"));
        assert!(!copy("library_old.sqlite"));
        assert!(!copy("library_2026y12m01d_08h30m00s.sqlite.zip"));
        let work = |name| is_own_backup(Place::Work, name, None, "");
        assert!(work("library-42.sqlite") && work("library-42.sqlite-wal"));
        assert!(!work("restoring.sqlite") && !work("library-.sqlite"));
        assert!(!work("library.sqlite"));
    }
}
