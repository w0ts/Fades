//! Files on the key that no row in its `export.pdb` points at. A rebuild writes a fresh library but does not recopy audio
//! that is already there, so files can stay on the drive while their rows do not.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

use crate::existing::read_existing;
use crate::export::PIONEER_DIR;
use crate::manifest::DB_DIR;
use crate::names::AUDIO_DIRNAME;
use crate::plan::{Source, plan_for};

/// Audio files and analysis folders nothing references.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Orphans {
    pub audio: Vec<PathBuf>,
    /// Analysis folders, each holding one track's files.
    pub analysis: Vec<PathBuf>,
    pub bytes: u64,
}

impl Orphans {
    pub fn is_empty(&self) -> bool {
        self.audio.is_empty() && self.analysis.is_empty()
    }

    pub fn count(&self) -> usize {
        self.audio.len() + self.analysis.len()
    }
}

fn anlz_root(dest: &Path) -> PathBuf {
    dest.join(PIONEER_DIR).join("USBANLZ")
}

/// `path` with every existing part resolved, the rest appended as is.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    if let Ok(p) = path.canonicalize() {
        return p;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolve(parent).join(name),
        _ => path.to_path_buf(),
    }
}

/// One spelling both sides of a comparison agree on: macOS writes decomposed names to exFAT
/// and FAT does not tell case apart, and this decides what gets deleted.
pub fn same_name(path: &Path) -> String {
    resolve(path)
        .to_string_lossy()
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

fn files_under(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            files_under(&e.path(), out);
        } else if kind.is_file() {
            out.push(e.path());
        }
    }
}

/// Every audio file under `Contents/`, however deep; the OS's dotfiles left out.
fn audio_files(audio_root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    files_under(audio_root, &mut out);
    out.sort();
    out
}

fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).map_or_else(
        |_| Vec::new(),
        |it| {
            it.flatten()
                .filter(|e| e.file_type().is_ok_and(|k| k.is_dir()))
                .map(|e| e.path())
                .collect()
        },
    );
    out.sort();
    out
}

fn tree_bytes(dir: &Path) -> u64 {
    let mut all = Vec::new();
    files_under_all(dir, &mut all);
    all.iter().map(|f| size_of(f)).sum()
}

fn files_under_all(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            files_under_all(&e.path(), out);
        } else if kind.is_file() {
            out.push(e.path());
        }
    }
}

/// What is on the key that its own database does not reference. Read only; nothing at all
/// when the database is missing, empty or unreadable, since a misread would make every file
/// look unreferenced.
pub fn find_orphans(dest: &Path) -> Orphans {
    let pdb = dest.join(DB_DIR).join("export.pdb");
    if !pdb.is_file() {
        return Orphans::default();
    }
    let existing = read_existing(&pdb);
    if existing.tracks.is_empty() {
        return Orphans::default();
    }
    let keep_audio: HashSet<String> = existing
        .tracks
        .iter()
        .map(|(p, _)| same_name(&dest.join(p.trim_start_matches('/'))))
        .collect();
    let keep_analysis: HashSet<String> = existing
        .tracks
        .iter()
        .filter(|(_, c)| !c.analyze_path.is_empty())
        .filter_map(|(_, c)| {
            dest.join(c.analyze_path.trim_start_matches('/'))
                .parent()
                .map(same_name)
        })
        .collect();
    let mut out = Orphans::default();
    for f in audio_files(&dest.join(AUDIO_DIRNAME)) {
        if !keep_audio.contains(&same_name(&f)) {
            out.bytes += size_of(&f);
            out.audio.push(f);
        }
    }
    for bank in subdirs(&anlz_root(dest)) {
        for slot in subdirs(&bank) {
            if keep_analysis.contains(&same_name(&slot)) {
                continue;
            }
            out.bytes += tree_bytes(&slot);
            out.analysis.push(slot);
        }
    }
    log::info!(
        "orphan sweep on {}: {} audio, {} analysis, {} bytes",
        dest.display(),
        out.audio.len(),
        out.analysis.len(),
        out.bytes
    );
    out
}

/// Audio on the key that `sources` would not write: (files, bytes). What a Replace deletes,
/// counted before anything is written.
pub fn audio_not_in(dest: &Path, sources: &[Source]) -> (usize, u64) {
    let audio_root = dest.join(AUDIO_DIRNAME);
    if !audio_root.is_dir() {
        return (0, 0);
    }
    let keep: HashSet<String> = plan_for(sources, dest)
        .mapping()
        .values()
        .map(|t| same_name(t))
        .collect();
    audio_files(&audio_root)
        .iter()
        .filter(|f| !keep.contains(&same_name(f)))
        .fold((0, 0), |(n, b), f| (n + 1, b + size_of(f)))
}

/// Drops artist/album folders the sweep emptied; `Contents/` itself stays.
fn prune_empty_folders(root: &Path) {
    for dir in subdirs(root) {
        prune_empty_folders(&dir);
        let _ = std::fs::remove_dir(&dir); // refuses unless empty
    }
}

/// Deletes what [`find_orphans`] found: (removed, errors). Every path is checked to lie in
/// the two folders the export owns before it is touched.
pub fn remove_orphans(dest: &Path, orphans: &Orphans) -> (usize, Vec<String>) {
    let allowed = [
        resolve(&dest.join(AUDIO_DIRNAME)),
        resolve(&anlz_root(dest)),
    ];
    let mut removed = 0;
    let mut errors = Vec::new();
    for path in orphans.audio.iter().chain(&orphans.analysis) {
        let target = resolve(path);
        if !allowed
            .iter()
            .any(|root| target.starts_with(root) && target != *root)
        {
            errors.push(format!(
                "refused to remove outside the export: {}",
                target.display()
            ));
            continue;
        }
        let result = if target.is_dir() {
            std::fs::remove_dir_all(&target)
        } else {
            std::fs::remove_file(&target)
        };
        match result {
            Ok(()) => removed += 1,
            Err(e) => errors.push(format!(
                "{}: {e}",
                target.file_name().unwrap_or_default().to_string_lossy()
            )),
        }
    }
    if removed > 0 {
        prune_empty_folders(&dest.join(AUDIO_DIRNAME));
    }
    log::info!(
        "orphan sweep removed {removed} item(s) from {}",
        dest.display()
    );
    (removed, errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdb::edit::{Editor, TrackFields};
    use crate::pdb::seed;

    #[test]
    fn only_unreferenced_files_go() {
        let key = tempfile::tempdir().expect("key");
        let dest = key.path();
        let mut ed = Editor::new(seed::build()).expect("seed");
        ed.add_track(&TrackFields {
            title: "K".into(),
            file_path: "/Contents/A/keep.mp3".into(),
            filename: "keep.mp3".into(),
            analyze_path: "/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT".into(),
            ..TrackFields::default()
        })
        .expect("row");
        std::fs::create_dir_all(dest.join(DB_DIR)).expect("db dir");
        std::fs::write(dest.join(DB_DIR).join("export.pdb"), ed.into_bytes()).expect("pdb");
        for (f, data) in [
            ("Contents/A/KEEP.mp3", "k"),
            ("Contents/B/gone.mp3", "gone"),
            ("Contents/B/.hidden", "x"),
            ("PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT", "a"),
            ("PIONEER/USBANLZ/P001/00000002/ANLZ0000.DAT", "bb"),
        ] {
            let p = dest.join(f);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
            std::fs::write(&p, data).expect("write");
        }
        let found = find_orphans(dest);
        assert_eq!(found.count(), 2);
        assert_eq!(found.bytes, 6);
        assert_eq!(audio_not_in(dest, &[]), (2, 5));
        let outside = Orphans {
            audio: vec![dest.join(DB_DIR).join("export.pdb")],
            ..Orphans::default()
        };
        assert_eq!(remove_orphans(dest, &outside).0, 0);
        assert_eq!(remove_orphans(dest, &found), (2, vec![]));
        assert!(dest.join("Contents/A/KEEP.mp3").is_file());
        assert!(dest.join("Contents/B/.hidden").is_file());
        std::fs::write(dest.join(DB_DIR).join("export.pdb"), b"junk").expect("junk");
        assert!(find_orphans(dest).is_empty());
    }
}
