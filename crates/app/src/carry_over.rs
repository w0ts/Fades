//! The data folder carried over from the app's earlier name: on the first
//! start that finds no folder under the current name but one under the
//! earlier name, the whole earlier folder is copied once. The earlier folder
//! is only read, never moved or changed.
//!
//! Nothing inside the folder names the folder itself (every file in it is
//! found from the folder's own path), so the copy needs no rewriting.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What a start did with the earlier data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarryOver {
    /// The folder already exists, or there is no earlier one.
    Nothing,
    /// The earlier folder was copied.
    Copied {
        from: PathBuf,
        to: PathBuf,
        files: u64,
    },
    /// The copy failed: this run keeps the earlier folder, and the next start
    /// tries again.
    Failed { from: PathBuf, error: String },
}

impl CarryOver {
    /// The line the log keeps of it; `None` when nothing happened.
    pub fn report(&self) -> Option<String> {
        match self {
            Self::Nothing => None,
            Self::Copied { from, to, files } => Some(format!(
                "Copied the data folder {} to {} ({files} files); the earlier one is left as it was.",
                from.display(),
                to.display()
            )),
            Self::Failed { from, error } => Some(format!(
                "Cannot copy the data folder {}: {error}. This run uses it where it is; the copy is tried again at the next start.",
                from.display()
            )),
        }
    }
}

/// Copies `old` to `new` when `new` is missing and `old` is a folder, and
/// says which folder the app uses: `new`, or `old` when the copy failed.
///
/// The copy is made beside `new` under a working name and renamed into
/// place at the end, so a copy cut short (the app killed, a full disk) never
/// looks finished; the next start throws the unfinished one away and copies
/// again.
pub fn carry_over(old: &Path, new: &Path) -> (PathBuf, CarryOver) {
    if new.exists() || !old.is_dir() {
        return (new.to_path_buf(), CarryOver::Nothing);
    }
    let working = working_copy(new);
    let copied = remove_unfinished(&working)
        .and_then(|()| copy_tree(old, &working))
        .and_then(|files| fs::rename(&working, new).map(|()| files));
    match copied {
        Ok(files) => (
            new.to_path_buf(),
            CarryOver::Copied {
                from: old.to_path_buf(),
                to: new.to_path_buf(),
                files,
            },
        ),
        Err(e) => {
            // Best effort: the next start removes it anyway.
            let _ = fs::remove_dir_all(&working);
            (
                old.to_path_buf(),
                CarryOver::Failed {
                    from: old.to_path_buf(),
                    error: e.to_string(),
                },
            )
        }
    }
}

/// The folder a copy is made in before it is renamed into place.
fn working_copy(new: &Path) -> PathBuf {
    let mut name = new.file_name().unwrap_or_default().to_os_string();
    name.push(".copying");
    new.with_file_name(name)
}

fn remove_unfinished(working: &Path) -> io::Result<()> {
    match fs::remove_dir_all(working) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Copies the folder `from` to `to` (which must not exist yet), with every
/// file and folder in it; returns how many files. On APFS the files are
/// cloned, so the copy takes no time and no extra room.
fn copy_tree(from: &Path, to: &Path) -> io::Result<u64> {
    fs::create_dir_all(to)?;
    let mut files = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if fs::metadata(&source)?.is_dir() {
            files += copy_tree(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
            files += 1;
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fades-carry-over-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn earlier_folder(base: &Path) -> PathBuf {
        let old = base.join("Backspn");
        fs::create_dir_all(old.join("models/cache")).unwrap();
        fs::create_dir_all(old.join("Logs")).unwrap();
        fs::write(old.join("settings.json"), "{\"a\": 1}").unwrap();
        fs::write(old.join("library.sqlite"), [1u8, 2, 3]).unwrap();
        fs::write(old.join("models/cache/m.bin"), [9u8; 100]).unwrap();
        old
    }

    fn listing(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut dirs = vec![dir.to_path_buf()];
        while let Some(d) = dirs.pop() {
            for entry in fs::read_dir(&d).unwrap().map(Result::unwrap) {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    let rel = path.strip_prefix(dir).unwrap().to_path_buf();
                    out.push((rel, fs::read(&path).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn the_earlier_folder_is_copied_once_and_left_as_it_was() {
        let base = scratch("copy");
        let old = earlier_folder(&base);
        let new = base.join("Fades");
        let before = listing(&old);

        let (used, done) = carry_over(&old, &new);
        assert_eq!(used, new);
        assert_eq!(
            done,
            CarryOver::Copied {
                from: old.clone(),
                to: new.clone(),
                files: 3
            }
        );
        assert!(done.report().unwrap().contains("Copied the data folder"));
        assert_eq!(listing(&new), before);
        assert_eq!(listing(&old), before, "the earlier folder is unchanged");
        assert!(!working_copy(&new).exists());

        fs::write(new.join("settings.json"), "{\"a\": 2}").unwrap();
        fs::write(old.join("later.txt"), "x").unwrap();
        assert_eq!(carry_over(&old, &new), (new.clone(), CarryOver::Nothing));
        assert_eq!(
            fs::read_to_string(new.join("settings.json")).unwrap(),
            "{\"a\": 2}"
        );
        assert!(!new.join("later.txt").exists(), "copied once only");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn without_an_earlier_folder_nothing_happens() {
        let base = scratch("none");
        let new = base.join("Fades");
        let (used, done) = carry_over(&base.join("Backspn"), &new);
        assert_eq!((used, done.report()), (new.clone(), None));
        assert!(!new.exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn an_unfinished_copy_is_made_again() {
        let base = scratch("unfinished");
        let old = earlier_folder(&base);
        let new = base.join("Fades");
        let working = working_copy(&new);
        fs::create_dir_all(&working).unwrap();
        fs::write(working.join("half.json"), "{").unwrap();

        let (used, done) = carry_over(&old, &new);
        assert_eq!(used, new);
        assert!(matches!(done, CarryOver::Copied { files: 3, .. }));
        assert!(!new.join("half.json").exists());
        assert!(!working.exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_copy_keeps_the_earlier_folder_for_this_run() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch("failed");
        let old = earlier_folder(&base);
        let locked = old.join("Logs");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let new = base.join("Fades");
        let readable = fs::read_dir(&locked).is_ok();

        let (used, done) = carry_over(&old, &new);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if readable {
            // Running as a user that reads anything: no failure to see.
            assert_eq!(used, new);
        } else {
            assert_eq!(used, old);
            assert!(matches!(done, CarryOver::Failed { .. }));
            assert!(done.report().unwrap().contains("tried again"));
            assert!(!new.exists());
            assert!(!working_copy(&new).exists());
        }
        let _ = fs::remove_dir_all(&base);
    }
}
