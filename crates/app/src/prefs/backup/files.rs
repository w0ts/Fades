//! Which files of the app's data folder a backup holds, decided by name.
//!
//! Every file or folder the app keeps there is in exactly one class: the
//! library (copied with SQLite's own backup, never as a raw file), settings
//! that are the person's own (included), or something that is left out and
//! why (secrets, caches, models, logs, old copies, music, the backups
//! themselves). A name in none of them is `Unknown`: it is left out and
//! reported, and the test `every_file_the_app_names_is_classified` fails
//! until it is classified, so a new persisted file is decided on the day it
//! is added.

use std::path::{Path, PathBuf};

use fades_library::backup::check_rel;

use crate::retag::settings::EARLIER_KEY_FILE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// The library database: copied by the library, not as a file.
    Library,
    /// A settings file or folder, in the backup.
    Include,
    /// Left out, for this reason.
    Exclude(&'static str),
    /// Not decided yet.
    Unknown,
}

/// Names of folders that are included whole (their files, not links).
const INCLUDED_FOLDERS: [&str; 1] = ["Kits"];

/// The class of a name directly inside the data folder.
pub(crate) fn classify(name: &str) -> Class {
    const SECRET: &str = "a secret or this device's identity";
    const CACHE: &str = "a cache that is rebuilt";
    match name {
        "library.sqlite" => Class::Library,
        "settings.json"
        | "mappings.json"
        | "ui-state.ron"
        | "insights.json"
        | "usb-export-choices.json"
        | "Kits" => Class::Include,
        "secrets.json" | "secrets.key" | EARLIER_KEY_FILE | "addon.json" | "wifi-sync.json"
        | "fades-sync" => Class::Exclude(SECRET),
        "models" => Class::Exclude("downloaded models"),
        "Add-ons" => Class::Exclude("add-ons made for one build of the app"),
        "stem-cache" | "coreml-cache" | "stream" | "Covers" | "usb-waveforms"
        | "export-seed.pdb" => Class::Exclude(CACHE),
        "session-files" => Class::Exclude("files dropped on decks in a session"),
        "Logs" | "Crashlogs" => Class::Exclude("logs"),
        "Backup" | "sync-backups" | "backup-work" | "backup.json" => {
            Class::Exclude("the app's own backups and their bookkeeping")
        }
        "music-move" => Class::Exclude("the log of a move of files on this device"),
        "bookmarks" => Class::Exclude("this device's file access"),
        "device-capability.json" => Class::Exclude("this device's own test result"),
        "Music" => Class::Exclude("music files"),
        crate::trash::FOLDER | crate::trash::MEMORY_FOLDER => Class::Exclude("files deleted here"),
        "fades-share" => Class::Exclude("music on its way here"),
        ".DS_Store" => Class::Exclude("a system file"),
        n if n.starts_with("library.sqlite") => Class::Exclude("the library's working files"),
        n if n.contains(".before-")
            || Path::new(n).extension().is_some_and(|e| {
                ["bak", "part", "tmp", "running"]
                    .iter()
                    .any(|x| e.eq_ignore_ascii_case(x))
            }) =>
        {
            Class::Exclude("an old copy or a working file")
        }
        _ => Class::Unknown,
    }
}

/// What to put in a backup from a data folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Gathered {
    /// (name in the backup, file on disk).
    pub entries: Vec<(String, PathBuf)>,
    /// Things not put in, and why: what a person may want to know.
    pub skipped: Vec<String>,
}

const MAX_DEPTH: usize = 4;
const MAX_FILES: usize = 5_000;

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Gathered) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<_> = read.flatten().collect();
    items.sort_by_key(std::fs::DirEntry::file_name);
    for item in items {
        let name = item.file_name().to_string_lossy().into_owned();
        let rel = format!("{prefix}/{name}");
        let Ok(kind) = item.file_type() else { continue };
        if kind.is_symlink() {
            out.skipped.push(format!("{rel}: a link"));
        } else if kind.is_dir() && depth < MAX_DEPTH {
            walk(&item.path(), &rel, depth + 1, out);
        } else if kind.is_file() {
            if check_rel(&rel).is_err() || out.entries.len() >= MAX_FILES {
                out.skipped
                    .push(format!("{rel}: the name or the number of files"));
            } else {
                out.entries.push((rel, item.path()));
            }
        }
    }
}

/// The settings files of `data` (a folder), by the classes above.
pub(crate) fn gather(data: &Path) -> Gathered {
    let mut out = Gathered::default();
    let Ok(read) = std::fs::read_dir(data) else {
        return out;
    };
    let mut items: Vec<_> = read.flatten().collect();
    items.sort_by_key(std::fs::DirEntry::file_name);
    for item in items {
        let name = item.file_name().to_string_lossy().into_owned();
        let Ok(kind) = item.file_type() else { continue };
        match classify(&name) {
            Class::Include if kind.is_symlink() => out.skipped.push(format!("{name}: a link")),
            Class::Include if kind.is_dir() && INCLUDED_FOLDERS.contains(&name.as_str()) => {
                walk(&item.path(), &format!("data/{name}"), 1, &mut out);
            }
            Class::Include if kind.is_file() => {
                out.entries.push((format!("data/{name}"), item.path()));
            }
            Class::Unknown => out.skipped.push(format!("{name}: not classified yet")),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn what_is_in_and_what_is_out() {
        for name in [
            "settings.json",
            "mappings.json",
            "ui-state.ron",
            "usb-export-choices.json",
            "Kits",
        ] {
            assert_eq!(classify(name), Class::Include, "{name}");
        }
        assert_eq!(classify("library.sqlite"), Class::Library);
        for secret in [
            "secrets.json",
            "secrets.key",
            EARLIER_KEY_FILE,
            "wifi-sync.json",
            "addon.json",
        ] {
            assert!(matches!(classify(secret), Class::Exclude(_)), "{secret}");
        }
        for out in [
            "models",
            "stem-cache",
            "stream",
            "session-files",
            "music-move",
            "Logs",
            "Backup",
            "sync-backups",
            "library.sqlite-wal",
            "library.sqlite.running",
            "settings.json.bak",
            "settings.json.whole.bak",
            "mappings.json.2026-12-16.bak",
            "mappings.before-keys-20261205.json",
            "Music",
        ] {
            assert!(matches!(classify(out), Class::Exclude(_)), "{out}");
        }
        assert_eq!(classify("favorites.json"), Class::Unknown);
    }

    #[test]
    fn only_included_things_are_gathered_and_never_a_secret_or_a_link() {
        let dir = std::env::temp_dir().join(format!("fades-backup-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Kits/one")).unwrap();
        std::fs::create_dir_all(dir.join("stem-cache")).unwrap();
        for f in [
            "settings.json",
            "mappings.json",
            "secrets.json",
            "secrets.key",
            "wifi-sync.json",
            "library.sqlite",
            "stem-cache/a.wav",
            "Kits/one/kit.json",
            "Kits/one/.hidden",
            "favorites.json",
        ] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/hosts", dir.join("Kits/one/link.wav")).unwrap();
        let got = gather(&dir);
        let names: Vec<&str> = got.entries.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(
            names,
            [
                "data/Kits/one/kit.json",
                "data/mappings.json",
                "data/settings.json"
            ]
        );
        assert!(got.skipped.iter().any(|s| s.starts_with("favorites.json")));
        assert!(got.skipped.iter().any(|s| s.contains(".hidden")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every file name the app's code gives to a file in its data folder
    /// must be classified. The names are found in the source: `with_file_name`
    /// and `data().join` arguments, and any quoted name ending in a file
    /// extension the app writes.
    #[test]
    fn every_file_the_app_names_is_classified() {
        // Names in the code that are not files of the data folder: files in
        // a kit or a bundle, formats, and test data.
        const NOT_DATA: [&str; 26] = [
            "manifest.json",
            "kit.json",
            "set.json",
            "Cargo.toml",
            "default-mappings.json",
            "package.json",
            "tsconfig.json",
            "one.json",
            "half.json",
            "bad.json",
            "README.md",
            "Info.plist",
            "uninstall.exe",
            // Inside the Fades Sync folder, which a backup leaves out whole.
            "catalog.json",
            "last-seen.json",
            "seen.json",
            "share.json",
            "places.json",
            "leaving.json",
            "leaving-answers.json",
            "left-trash.json",
            // Inside the trash, which a backup leaves out whole.
            "record.json",
            "track.json",
            "keep.json",
            // On a USB key the export writes, never in the data folder.
            "export.pdb",
            "track-kommander.json",
        ];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = BTreeSet::new();
        for krate in std::fs::read_dir(&root).unwrap().flatten() {
            scan(&krate.path().join("src"), &mut found);
        }
        let missing: Vec<&String> = found
            .iter()
            .filter(|n| !NOT_DATA.contains(&n.as_str()) && classify(n) == Class::Unknown)
            .collect();
        assert!(
            missing.is_empty(),
            "decide in prefs/backup/files.rs whether a backup holds these: {missing:?}"
        );
        // The scan sees the files it should.
        assert!(found.contains("settings.json") && found.contains("mappings.json"));
    }

    fn scan(dir: &Path, found: &mut BTreeSet<String>) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        for item in read.flatten() {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" && name != "backup" {
                    scan(&path, found);
                }
            } else if path.extension().is_some_and(|e| e == "rs")
                && !name.contains("tests")
                && !name.ends_with("_test.rs")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                let code = text.split("#[cfg(test)]").next().unwrap_or_default();
                names_in(code, found);
            }
        }
    }

    fn names_in(code: &str, found: &mut BTreeSet<String>) {
        for marker in ["with_file_name(\"", "data().join(\""] {
            for part in code.split(marker).skip(1) {
                if let Some(name) = part.split('"').next() {
                    found.insert(name.to_owned());
                }
            }
        }
        for part in code.split('"').skip(1).step_by(2) {
            let known = [".json", ".ron", ".pdb", ".key", ".sqlite"];
            let plain = !part.is_empty()
                && part.len() < 40
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
            if plain && known.iter().any(|e| part.ends_with(e)) {
                found.insert(part.to_owned());
            }
        }
    }
}
