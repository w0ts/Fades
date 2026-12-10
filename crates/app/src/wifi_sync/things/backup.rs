//! The backups kept before sync replaces anything: a folder for each
//! replacement, holding the old bytes of everything that was replaced and a
//! manifest of what was replaced and what was only added. The manifest is
//! written last, so a folder without one is a backup that never finished and
//! is ignored. "Put back what I had" uses the newest folder and removes it,
//! so pressing it again goes one replacement further back.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many backups are kept; older ones are deleted when a new one is made.
const KEEP: usize = 10;
const MANIFEST: &str = "manifest.json";

/// What one replaced thing was before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Before {
    pub cat: String,
    pub name: String,
    /// The old bytes; `None` when there was nothing under that name (undo
    /// takes it away again).
    pub bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    cat: String,
    name: String,
    /// The file in the backup folder with the old bytes, if there were any.
    file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Manifest {
    from: String,
    at: u64,
    entries: Vec<Saved>,
}

/// A backup on disk, as the screen and the restore see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Backup {
    dir: PathBuf,
    /// The device the replacement came from.
    pub from: String,
    /// Seconds since the epoch.
    pub at: u64,
    /// How many things it holds.
    pub count: usize,
}

/// Writes a backup of `before` into `root`.
pub(crate) fn write(root: &Path, from: &str, at: u64, before: &[Before]) -> io::Result<Backup> {
    std::fs::create_dir_all(root)?;
    let mut dir = root.join(format!("{at:012}"));
    let mut n = 1;
    while dir.exists() {
        dir = root.join(format!("{at:012}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&dir)?;
    let result = (|| {
        let mut entries = Vec::new();
        for (i, one) in before.iter().enumerate() {
            let file = match &one.bytes {
                Some(bytes) => {
                    let file = i.to_string();
                    std::fs::write(dir.join(&file), bytes)?;
                    Some(file)
                }
                None => None,
            };
            entries.push(Saved {
                cat: one.cat.clone(),
                name: one.name.clone(),
                file,
            });
        }
        let manifest = Manifest {
            from: from.to_owned(),
            at,
            entries,
        };
        let text = serde_json::to_string_pretty(&manifest).map_err(io::Error::other)?;
        std::fs::write(dir.join(MANIFEST), text)
    })();
    if let Err(e) = result {
        std::fs::remove_dir_all(&dir).ok();
        return Err(e);
    }
    prune(root);
    Ok(Backup {
        dir,
        from: from.to_owned(),
        at,
        count: before.len(),
    })
}

#[cfg(test)]
fn read_manifest(dir: &Path) -> Option<Manifest> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(MANIFEST)).ok()?).ok()
}

fn folders(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(MANIFEST).is_file())
        .collect();
    dirs.sort();
    dirs
}

fn prune(root: &Path) {
    let dirs = folders(root);
    for old in dirs.iter().take(dirs.len().saturating_sub(KEEP)) {
        std::fs::remove_dir_all(old).ok();
    }
}

/// The newest backup, if any. (Nothing in the app puts a copy back yet:
/// the tests read what was written.)
#[cfg(test)]
pub(crate) fn latest(root: &Path) -> Option<Backup> {
    let dir = folders(root).pop()?;
    let manifest = read_manifest(&dir)?;
    Some(Backup {
        dir,
        from: manifest.from,
        at: manifest.at,
        count: manifest.entries.len(),
    })
}

#[cfg(test)]
impl Backup {
    /// What is in it, with the old bytes read back.
    pub fn read(&self) -> io::Result<Vec<Before>> {
        let manifest = read_manifest(&self.dir)
            .ok_or_else(|| io::Error::other("the backup has no manifest"))?;
        manifest
            .entries
            .into_iter()
            .map(|saved| {
                let bytes = match &saved.file {
                    Some(file) => Some(std::fs::read(self.dir.join(file))?),
                    None => None,
                };
                Ok(Before {
                    cat: saved.cat,
                    name: saved.name,
                    bytes,
                })
            })
            .collect()
    }

    /// Deletes the backup (after it was put back).
    pub fn remove(&self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn one(name: &str, bytes: Option<&[u8]>) -> Before {
        Before {
            cat: "kits".to_owned(),
            name: name.to_owned(),
            bytes: bytes.map(<[u8]>::to_vec),
        }
    }

    #[test]
    fn a_backup_reads_back_what_was_kept_and_what_was_only_added() {
        let root = temp("roundtrip");
        let before = vec![one("a", Some(b"old a")), one("b", None)];
        let written = write(&root, "Studio Mac", 100, &before).unwrap();
        assert_eq!(written.count, 2);
        let found = latest(&root).unwrap();
        assert_eq!((found.from.as_str(), found.at), ("Studio Mac", 100));
        assert_eq!(found.read().unwrap(), before);
        found.remove();
        assert!(latest(&root).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_newest_comes_first_and_an_unfinished_one_is_ignored() {
        let root = temp("order");
        write(&root, "one", 100, &[one("a", Some(b"1"))]).unwrap();
        write(&root, "two", 200, &[one("a", Some(b"2"))]).unwrap();
        // The same second twice: a folder each.
        let third = write(&root, "three", 200, &[one("a", Some(b"3"))]).unwrap();
        std::fs::create_dir_all(root.join("999999999999")).unwrap();
        assert_eq!(latest(&root).unwrap(), third);
        third.remove();
        assert_eq!(latest(&root).unwrap().from, "two");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_newest_few_are_kept() {
        let root = temp("prune");
        for at in 0..(KEEP as u64 + 3) {
            write(&root, "x", at, &[one("a", Some(b"1"))]).unwrap();
        }
        assert_eq!(folders(&root).len(), KEEP);
        assert_eq!(latest(&root).unwrap().at, KEEP as u64 + 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
