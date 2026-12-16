//! Writing a file so that it is never found half written.

use std::fs::{self, File};
use std::io::{Result, Write as _};
use std::path::Path;

/// Puts `bytes` in the place of the file at `path` in one step: after a crash
/// the old file or the new one is there, never a part of one. It does not
/// wait for the disk, so it is quick enough for the interface's thread; a
/// power cut can still lose it (see [`replace_on_disk`]).
pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    put(path, bytes, false)
}

/// [`replace`], and the new file is on the disk when this returns: some
/// milliseconds.
pub fn replace_on_disk(path: &Path, bytes: &[u8]) -> Result<()> {
    put(path, bytes, true)
}

fn put(path: &Path, bytes: &[u8], on_disk: bool) -> Result<()> {
    // A link stays one: the file it leads to is replaced.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    let beside = path.with_file_name(name);
    let written = File::create(&beside).and_then(|mut file| {
        file.write_all(bytes)?;
        if on_disk {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&beside, path)
    });
    if written.is_err() {
        drop(fs::remove_file(&beside));
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-files-{name}-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_file_is_made_then_replaced_and_nothing_is_left_beside_it() {
        let dir = folder("replace");
        let path = dir.join("a.json");
        replace(&path, b"one").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one");
        replace_on_disk(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file_whole() {
        let dir = folder("fails");
        let path = dir.join("a.json");
        replace(&path, b"old").unwrap();
        // The file beside it cannot be made: a folder has its name.
        fs::create_dir(dir.join("a.json.part")).unwrap();
        assert!(replace(&path, b"new").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link_and_its_file_is_replaced() {
        let dir = folder("link");
        let (kept, link) = (dir.join("kept.json"), dir.join("a.json"));
        fs::write(&kept, b"old").unwrap();
        std::os::unix::fs::symlink(&kept, &link).unwrap();
        replace(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read(&kept).unwrap(), b"new");
        fs::remove_dir_all(dir).unwrap();
    }
}
