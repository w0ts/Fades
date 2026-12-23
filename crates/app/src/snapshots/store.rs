//! Where the snapshots are kept: `<app data>/overbridge/<device type>/<name>.fsnap`,
//! one folder per device type, never in the music folder.

use std::io;
use std::path::{Path, PathBuf};

use super::fsnap::{self, EXTENSION, Meta};

/// The folder under the app's data.
pub const FOLDER: &str = "overbridge";
/// How much of a file the list reads for its description.
const HEAD_READ: usize = 70 * 1024;

/// A snapshot on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The folder's device type.
    pub device_type: String,
    /// The name shown: the file's.
    pub name: String,
    pub path: PathBuf,
    pub meta: Meta,
}

/// The snapshots' folder; `None` keeps nothing (the tests' app).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Store {
    root: Option<PathBuf>,
}

/// A name that is a file name everywhere: no separators or characters a
/// system refuses, no leading dot, not empty.
pub fn file_safe(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    let short: String = trimmed.chars().take(120).collect();
    if short.is_empty() {
        "Snapshot".to_string()
    } else {
        short
    }
}

fn read_head(path: &Path) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)?
        .take(HEAD_READ as u64)
        .read_to_end(&mut head)?;
    Ok(head)
}

/// How many snapshots of one name a folder takes ("Live", "Live 2"…).
const MAX_SAME_NAME: u32 = 9999;

impl Store {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
        }
    }

    /// The app's own: in its data folder.
    pub fn of_app() -> Self {
        Self::at(crate::dirs::data().join(FOLDER))
    }

    /// Every snapshot, by device type then name. Unreadable files are left
    /// out (and logged).
    pub fn list(&self) -> Vec<Entry> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        let Ok(folders) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for folder in folders.flatten().filter(|f| f.path().is_dir()) {
            let device_type = folder.file_name().to_string_lossy().to_string();
            let Ok(files) = std::fs::read_dir(folder.path()) else {
                continue;
            };
            for path in files.flatten().map(|f| f.path()) {
                if path.extension().and_then(|e| e.to_str()) != Some(EXTENSION) {
                    continue;
                }
                match read_head(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|h| fsnap::read_meta(&h))
                {
                    Ok(meta) => out.push(Entry {
                        device_type: device_type.clone(),
                        name: path
                            .file_stem()
                            .map_or_else(String::new, |s| s.to_string_lossy().to_string()),
                        path,
                        meta,
                    }),
                    Err(e) => log::warn!("snapshot {}: {e}", path.display()),
                }
            }
        }
        out.sort_by(|a, b| {
            (a.device_type.to_lowercase(), a.name.to_lowercase())
                .cmp(&(b.device_type.to_lowercase(), b.name.to_lowercase()))
        });
        out
    }

    /// A path in `folder` for `name` that no file has yet (past this many
    /// of the same name, the last is replaced).
    fn free_path(folder: &Path, name: &str) -> PathBuf {
        let base = file_safe(name);
        (1..=MAX_SAME_NAME)
            .map(|n| {
                let stem = if n == 1 {
                    base.clone()
                } else {
                    format!("{base} {n}")
                };
                folder.join(format!("{stem}.{EXTENSION}"))
            })
            .find(|p| !p.exists())
            .unwrap_or_else(|| folder.join(format!("{base}.{EXTENSION}")))
    }

    /// Saves the box's bytes under `meta.name` in `meta.device_type`'s
    /// folder (a name already taken gets a number). Written whole first,
    /// then put in place.
    #[cfg(any(target_os = "macos", windows, test))]
    pub fn save(&self, meta: &Meta, data: &[u8]) -> Result<PathBuf, String> {
        let root = self.root.as_ref().ok_or("snapshots are not kept here")?;
        let folder = root.join(file_safe(&meta.device_type));
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let path = Self::free_path(&folder, &meta.name);
        let part = path.with_extension(format!("{EXTENSION}.part"));
        std::fs::write(&part, fsnap::encode(meta, data)?).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
        Ok(path)
    }

    /// A snapshot's description and bytes.
    #[cfg(any(target_os = "macos", windows, test))]
    pub fn read(path: &Path) -> Result<(Meta, Vec<u8>), String> {
        fsnap::decode(&std::fs::read(path).map_err(|e| e.to_string())?)
    }

    /// A snapshot's description only.
    pub fn read_meta(path: &Path) -> Result<Meta, String> {
        fsnap::read_meta(&read_head(path).map_err(|e| e.to_string())?)
    }

    /// Whether `path` is a snapshot of this store.
    fn holds(&self, path: &Path) -> bool {
        self.root.as_ref().is_some_and(|root| {
            path.starts_with(root) && path.extension().and_then(|e| e.to_str()) == Some(EXTENSION)
        })
    }

    pub fn delete(&self, path: &Path) -> Result<(), String> {
        if !self.holds(path) {
            return Err("not one of the snapshots".into());
        }
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }

    /// Gives a snapshot another name (its file's); a name already taken
    /// gets a number.
    pub fn rename(&self, path: &Path, name: &str) -> Result<PathBuf, String> {
        if !self.holds(path) {
            return Err("not one of the snapshots".into());
        }
        let folder = path.parent().ok_or("no folder")?;
        let to = Self::free_path(folder, name);
        std::fs::rename(path, &to).map_err(|e| e.to_string())?;
        Ok(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(device_type: &str, name: &str) -> Meta {
        Meta {
            name: name.into(),
            device_type: device_type.into(),
            usb_pid: 0x0b34,
            ..Meta::default()
        }
    }

    #[test]
    fn snapshots_are_listed_per_device_type_and_come_back_whole() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join(FOLDER));
        assert_eq!(store.list(), []);
        let a = store
            .save(&meta("Wishes", "Set two"), b"\x04\x22 wishes")
            .unwrap();
        let b = store
            .save(&meta("Digitone II", "Live"), b"stock bytes")
            .unwrap();
        let c = store.save(&meta("Digitone II", "Live"), b"again").unwrap();
        assert_eq!(a, dir.path().join("overbridge/Wishes/Set two.fsnap"));
        assert_eq!(
            c,
            dir.path().join("overbridge/Digitone II/Live 2.fsnap"),
            "taken"
        );
        let list = store.list();
        let shown: Vec<(&str, &str)> = list
            .iter()
            .map(|e| (e.device_type.as_str(), e.name.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Digitone II", "Live"),
                ("Digitone II", "Live 2"),
                ("Wishes", "Set two")
            ]
        );
        assert_eq!(Store::read(&b).unwrap().1, b"stock bytes");
        assert_eq!(Store::read_meta(&a).unwrap().device_type, "Wishes");
        std::fs::write(dir.path().join("overbridge/Wishes/junk.fsnap"), b"junk").unwrap();
        std::fs::write(dir.path().join("overbridge/Wishes/notes.txt"), b"x").unwrap();
        assert_eq!(store.list().len(), 3, "unreadable and other files left out");
    }

    #[test]
    fn rename_and_delete_stay_inside_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join(FOLDER));
        let a = store.save(&meta("Syntakt", "One"), b"x").unwrap();
        let renamed = store.rename(&a, "Two/Three").unwrap();
        assert_eq!(renamed.file_name().unwrap(), "Two-Three.fsnap");
        assert!(!a.exists());
        let outside = dir.path().join("other.fsnap");
        std::fs::write(&outside, b"x").unwrap();
        assert!(store.delete(&outside).is_err());
        assert!(outside.exists());
        store.delete(&renamed).unwrap();
        assert_eq!(store.list(), []);
        assert!(Store::default().save(&meta("Syntakt", "x"), b"x").is_err());
        assert_eq!(Store::default().list(), []);
    }

    #[test]
    fn names_become_file_names() {
        assert_eq!(file_safe("A/B:C"), "A-B-C");
        assert_eq!(file_safe("  ..hidden "), "hidden");
        assert_eq!(file_safe(""), "Snapshot");
        assert_eq!(
            file_safe("Digitone II 2026-12-21 14.05"),
            "Digitone II 2026-12-21 14.05"
        );
    }
}
