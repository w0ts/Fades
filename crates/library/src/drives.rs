//! Drives that come and go: which drive a path lives on, and whether a
//! track whose file is not there is missing for good or only on a drive
//! that is not connected.
//!
//! The path forms are read the same way on every system (a library may
//! hold paths written on another one):
//!
//! - `/Volumes/<name>/…` (macOS: every drive but the startup one),
//! - `X:\…` or `X:/…` (Windows drive letters),
//! - `\\server\share\…` (Windows network shares),
//! - `/media/<user>/<name>/…`, `/run/media/<user>/<name>/…` and
//!   `/mnt/<name>/…` (Linux).
//!
//! A path on none of these lives on the system's own disk, which is always
//! there.

use std::path::Path;

/// The drive a path lives on: the folder it is mounted at and the name to
/// show for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DriveRoot {
    pub path: String,
    pub name: String,
}

/// Whether a track can be played now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available,
    /// Its drive is not connected: the file is probably still on it.
    DriveAway(String),
    /// Its drive is there and the file is not.
    Missing,
}

/// The drive `path` lives on, or `None` for the system's own disk.
pub fn drive_root(path: &str) -> Option<DriveRoot> {
    if let Some(root) = drive_letter(path).or_else(|| network_share(path)) {
        return Some(root);
    }
    let parts: Vec<&str> = path.split('/').collect();
    // `parts[0]` is the empty text before the leading slash.
    let (depth, name) = match parts.as_slice() {
        ["", "Volumes" | "mnt", name, ..] => (3, *name),
        ["", "media", _user, name, ..] => (4, *name),
        ["", "run", "media", _user, name, ..] => (5, *name),
        _ => return None,
    };
    (!name.is_empty()).then(|| DriveRoot {
        path: parts[..depth].join("/"),
        name: name.to_owned(),
    })
}

/// `X:\…` or `X:/…`: the root is `X:\` (or `X:/`), named `X:`.
fn drive_letter(path: &str) -> Option<DriveRoot> {
    let b = path.as_bytes();
    let letter = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':';
    (letter && (b[2] == b'\\' || b[2] == b'/')).then(|| DriveRoot {
        path: path[..3].to_owned(),
        name: path[..2].to_ascii_uppercase(),
    })
}

/// `\\server\share\…`: the root is `\\server\share`, named after the share.
fn network_share(path: &str) -> Option<DriveRoot> {
    let rest = path.strip_prefix(r"\\")?;
    let mut parts = rest.splitn(3, ['\\', '/']);
    let (server, share) = (parts.next()?, parts.next()?);
    (!server.is_empty() && !share.is_empty()).then(|| DriveRoot {
        path: format!(r"\\{server}\{share}"),
        name: share.to_owned(),
    })
}

/// The rule: a file that is there is available; one that is not is
/// missing only when its drive (`root`, `None` for the system's own disk)
/// is there; otherwise its drive is away.
pub fn availability(
    file_exists: impl FnOnce() -> bool,
    root: Option<DriveRoot>,
    root_present: impl FnOnce(&DriveRoot) -> bool,
) -> Availability {
    if file_exists() {
        return Availability::Available;
    }
    match root {
        Some(root) if !root_present(&root) => Availability::DriveAway(root.name),
        _ => Availability::Missing,
    }
}

/// The file part of a track's path: a path that was imported twice carries
/// `#<number>` after the file, and only that suffix is cut. A `#` anywhere
/// else (a folder named "Trax #16", a file named "Track #3.mp3") is part of
/// the name.
pub fn file_part(path: &str) -> &str {
    match path.rsplit_once('#') {
        Some((file, number))
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            file
        }
        _ => path,
    }
}

/// The file a track's path names (see `file_part`).
pub fn file_of(path: &str) -> &Path {
    Path::new(crate::drives::file_part(path))
}

/// Whether a drive is connected: its root can be read and holds something.
/// An empty mount point (Linux leaves `/mnt/<name>` behind when the drive
/// is gone) counts as not connected. Reads the disk: never on the UI or
/// audio thread.
pub fn root_present(root: &Path) -> bool {
    std::fs::read_dir(root).is_ok_and(|mut entries| entries.next().is_some())
}

/// `availability` of a file on disk now. Reads the disk.
pub fn availability_now(path: &str) -> Availability {
    availability(
        || file_of(path).is_file(),
        drive_root(path),
        |root| root_present(Path::new(&root.path)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(path: &str) -> Option<(String, String)> {
        drive_root(path).map(|r| (r.path, r.name))
    }

    fn at(path: &str, name: &str) -> (String, String) {
        (path.to_owned(), name.to_owned())
    }

    #[test]
    fn mac_drives_live_under_volumes() {
        assert_eq!(
            root("/Volumes/DJ USB/Music/a.mp3"),
            Some(at("/Volumes/DJ USB", "DJ USB"))
        );
        assert_eq!(
            root("/Volumes/DJ USB"),
            Some(at("/Volumes/DJ USB", "DJ USB"))
        );
        assert_eq!(
            root("/Volumes/DJ USB/"),
            Some(at("/Volumes/DJ USB", "DJ USB"))
        );
        assert_eq!(root("/Volumes"), None);
        assert_eq!(root("/Volumes/"), None);
        assert_eq!(root("/Users/dj/Music/a.mp3"), None, "the startup disk");
    }

    #[test]
    fn windows_drives_are_letters_or_shares() {
        assert_eq!(root(r"D:\Music\a.mp3"), Some(at(r"D:\", "D:")));
        assert_eq!(root("e:/Music/a.mp3"), Some(at("e:/", "E:")));
        assert_eq!(root(r"C:\Users\dj\a.mp3"), Some(at(r"C:\", "C:")));
        assert_eq!(root("D:"), None, "no root folder");
        assert_eq!(
            root(r"\\nas\music\House\a.mp3"),
            Some(at(r"\\nas\music", "music"))
        );
        assert_eq!(root(r"\\nas"), None);
    }

    #[test]
    fn linux_drives_live_under_media_run_media_and_mnt() {
        assert_eq!(
            root("/media/dj/USB/Music/a.mp3"),
            Some(at("/media/dj/USB", "USB"))
        );
        assert_eq!(
            root("/run/media/dj/USB/Music/a.mp3"),
            Some(at("/run/media/dj/USB", "USB"))
        );
        assert_eq!(root("/mnt/crates/a.mp3"), Some(at("/mnt/crates", "crates")));
        assert_eq!(root("/media/dj"), None, "only the user's folder");
        assert_eq!(root("/home/dj/Music/a.mp3"), None);
        assert_eq!(root("relative/a.mp3"), None);
    }

    #[test]
    fn only_the_import_number_is_cut_from_a_path() {
        assert_eq!(
            file_part("/m/Trax #16/01 - A.mp3"),
            "/m/Trax #16/01 - A.mp3"
        );
        assert_eq!(file_part("/m/Track #3.mp3"), "/m/Track #3.mp3");
        assert_eq!(file_part("/m/a.mp3#2"), "/m/a.mp3");
        assert_eq!(file_part("/m/Trax #16/a.mp3#12"), "/m/Trax #16/a.mp3");
        assert_eq!(file_part("/m/a.mp3#"), "/m/a.mp3#");
    }

    #[test]
    fn a_file_is_missing_only_when_its_drive_is_there() {
        let usb = || drive_root("/Volumes/USB/a.mp3");
        assert_eq!(
            availability(|| true, usb(), |_| false),
            Availability::Available
        );
        assert_eq!(
            availability(|| false, usb(), |_| false),
            Availability::DriveAway("USB".into())
        );
        assert_eq!(
            availability(|| false, usb(), |_| true),
            Availability::Missing
        );
        assert_eq!(
            availability(|| false, drive_root("/Users/dj/a.mp3"), |_| false),
            Availability::Missing,
            "the system's own disk is always there"
        );
        assert_eq!(file_of("/m/a.mp3#2"), Path::new("/m/a.mp3"));
    }

    #[test]
    fn an_empty_mount_point_is_not_a_connected_drive() {
        let dir = std::env::temp_dir().join(format!("fades-drives-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!root_present(&dir), "empty");
        assert!(!root_present(&dir.join("absent")));
        std::fs::write(dir.join("a.mp3"), b"x").unwrap();
        assert!(root_present(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
