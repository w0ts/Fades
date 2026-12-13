//! A guest drive that holds a collection file (`.nml`): its tracks, cues,
//! grids, keys and playlists, read where they are. The paths in the file
//! point where the guest's music was when the file was written; here they
//! are found on the drive itself, and a track that is not on it stays in
//! the list without a path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use fades_formats::nml::{Entry, Nml, Node};

use crate::external::{ExternalLibrary, ExternalNode, ExternalTrack};

/// The extension of a collection file.
const EXTENSION: &str = "nml";
/// The name that wins when a drive holds several collection files.
const PREFERRED: &str = "collection.nml";
/// How deep the drive is searched for a file a path names.
const MAX_DEPTH: usize = 16;

/// The collection file on the drive mounted at `root`, at its root or one
/// folder down: [`choose`] picks among several.
pub fn on_drive(root: &Path) -> Option<PathBuf> {
    let mut found = Vec::new();
    let mut look = |dir: &Path, deeper: &mut Vec<PathBuf>| {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if hidden(&path) || path.is_symlink() {
                continue;
            }
            if path.is_dir() {
                deeper.push(path);
            } else if is_collection_file(&path) {
                let modified = entry.metadata().and_then(|m| m.modified()).ok();
                found.push((path, modified.unwrap_or(SystemTime::UNIX_EPOCH)));
            }
        }
    };
    let mut folders = Vec::new();
    look(root, &mut folders);
    for folder in folders {
        look(&folder, &mut Vec::new());
    }
    choose(&found)
}

/// Among collection files and when each was last changed: the one named
/// `collection.nml` (the shallowest, then the newest), else the newest.
pub fn choose(files: &[(PathBuf, SystemTime)]) -> Option<PathBuf> {
    let named = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(PREFERRED))
    };
    files
        .iter()
        .max_by(|(a, at), (b, bt)| {
            named(a)
                .cmp(&named(b))
                .then(b.components().count().cmp(&a.components().count()))
                .then(at.cmp(bt))
                .then(b.cmp(a))
        })
        .map(|(p, _)| p.clone())
}

fn is_collection_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

fn hidden(path: &Path) -> bool {
    path.file_name()
        .is_none_or(|n| n.to_string_lossy().starts_with('.'))
}

/// Reads the collection `file` on the drive mounted at `root`. Positions
/// are as the file has them: [`with_lead`] lines them up when a track
/// loads.
pub fn read(root: &Path, file: &Path) -> crate::Result<ExternalLibrary> {
    let nml = Nml::from_path(file)?;
    let mut files = None;
    let tracks: Vec<ExternalTrack> = nml
        .entries
        .iter()
        .map(|entry| {
            let path =
                find(root, entry, &mut files).map_or_default(|p| p.to_string_lossy().into_owned());
            crate::nml_io::entry_track(entry, path, 0.0)
        })
        .collect();
    let keys: HashMap<String, usize> = nml
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.location.primary_key(), i))
        .collect();
    let playlists = match &nml.playlists {
        // The root folder holds the playlists.
        Some(Node::Folder { children, .. }) => nodes(children, &keys),
        Some(other) => nodes(std::slice::from_ref(other), &keys),
        None => Vec::new(),
    };
    Ok(ExternalLibrary { tracks, playlists })
}

/// `track` with its cues and grid moved to where our decoder has them: the
/// file's positions count what an MP3 starts with. Reads the start of the
/// file.
pub fn with_lead(lib: Option<&crate::Library>, track: &ExternalTrack) -> ExternalTrack {
    let lead_s = match lib {
        Some(lib) => lib.collection_lead_s(Path::new(&track.path)),
        None => crate::lead::collection_lead_s(None, Path::new(&track.path)),
    };
    let mut out = track.clone();
    if lead_s != 0.0 {
        for cue in &mut out.cues {
            cue.start_s -= lead_s;
        }
        if let Some(grid) = &mut out.grid {
            grid.anchor_s -= lead_s;
        }
    }
    out
}

fn nodes(nodes: &[Node], keys: &HashMap<String, usize>) -> Vec<ExternalNode> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Folder { name, children } => Some(ExternalNode::Folder {
                name: name.clone(),
                children: self::nodes(children, keys),
            }),
            Node::Playlist { name, entries, .. } => Some(ExternalNode::Playlist {
                name: name.clone(),
                tracks: entries
                    .iter()
                    .filter_map(|k| keys.get(k).copied())
                    .collect(),
            }),
            Node::Smartlist { .. } | Node::Other { .. } => None,
        })
        .collect()
}

/// Where the entry's file is on the drive: at the same place under its
/// root, else the file of the same name whose folders match the most of
/// the entry's. `files` is the drive's file index, made the first time a
/// file is not where it was.
fn find(root: &Path, entry: &Entry, files: &mut Option<FileIndex>) -> Option<PathBuf> {
    let relative = entry.location.relative_path();
    let direct = root.join(&relative);
    if direct.is_file() {
        return Some(direct);
    }
    files
        .get_or_insert_with(|| FileIndex::of(root))
        .best(&relative)
}

/// Every file on a drive by its name (lower case): their paths.
#[derive(Debug, Default)]
struct FileIndex {
    by_name: HashMap<String, Vec<PathBuf>>,
}

impl FileIndex {
    fn of(root: &Path) -> Self {
        let mut index = Self::default();
        let mut folders = vec![(root.to_path_buf(), 0)];
        while let Some((dir, depth)) = folders.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if hidden(&path) || path.is_symlink() {
                    continue;
                }
                if path.is_dir() {
                    if depth < MAX_DEPTH {
                        folders.push((path, depth + 1));
                    }
                } else {
                    index.add(path);
                }
            }
        }
        index
    }

    fn add(&mut self, path: PathBuf) {
        let name = path
            .file_name()
            .map_or_default(|n| n.to_string_lossy().to_lowercase());
        self.by_name.entry(name).or_default().push(path);
    }

    /// The file for `relative` (`/` between folders): its name must match;
    /// among several, the one sharing the most folders, nearest the end.
    fn best(&self, relative: &str) -> Option<PathBuf> {
        let parts: Vec<String> = relative.split('/').map(str::to_lowercase).collect();
        let candidates = self.by_name.get(parts.last()?)?;
        candidates
            .iter()
            .max_by_key(|path| {
                let shared = path
                    .components()
                    .rev()
                    .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                    .zip(parts.iter().rev())
                    .take_while(|(a, b)| a == *b)
                    .count();
                (shared, std::cmp::Reverse(path.as_os_str().len()))
            })
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn drive(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fades-nml-guest-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    const FILE: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><HEAD COMPANY="" PROGRAM=""></HEAD>
<COLLECTION ENTRIES="3">
<ENTRY TITLE="Opener" ARTIST="Guest">
<LOCATION DIR="/:Users/:dj/:Music/:" FILE="Opener.wav" VOLUME="Macintosh HD" VOLUMEID="1"></LOCATION>
<ALBUM TRACK="3" TITLE="First"></ALBUM>
<INFO GENRE="House" KEY="8A" PLAYTIME="300" PLAYTIME_FLOAT="300.5" RANKING="204"></INFO>
<TEMPO BPM="124.000000" BPM_QUALITY="100.000000"></TEMPO>
<MUSICAL_KEY VALUE="21"></MUSICAL_KEY>
<CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="250.0" LEN="0" REPEATS="-1" HOTCUE="0"><GRID BPM="124.000000"></GRID></CUE_V2>
<CUE_V2 NAME="Drop" DISPL_ORDER="0" TYPE="0" START="60250.0" LEN="0" REPEATS="-1" HOTCUE="2" COLOR="#FF0000"></CUE_V2>
<CUE_V2 NAME="Roll" DISPL_ORDER="0" TYPE="5" START="90000.0" LEN="1935.5" REPEATS="-1" HOTCUE="3"></CUE_V2>
</ENTRY>
<ENTRY TITLE="Moved" ARTIST="Guest">
<LOCATION DIR="/:Old/:Crates/:" FILE="Moved.wav" VOLUME="OLD KEY" VOLUMEID="2"></LOCATION>
<INFO></INFO>
</ENTRY>
<ENTRY TITLE="Elsewhere" ARTIST="Guest">
<LOCATION DIR="/:Gone/:" FILE="Elsewhere.wav" VOLUME="X" VOLUMEID="3"></LOCATION>
</ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="2">
<NODE TYPE="PLAYLIST" NAME="Friday"><PLAYLIST ENTRIES="2" TYPE="LIST" UUID="a">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="OLD KEY/:Old/:Crates/:Moved.wav"></PRIMARYKEY></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:Opener.wav"></PRIMARYKEY></ENTRY>
</PLAYLIST></NODE>
<NODE TYPE="FOLDER" NAME="Gigs"><SUBNODES COUNT="1">
<NODE TYPE="PLAYLIST" NAME="Saturday"><PLAYLIST ENTRIES="1" TYPE="LIST" UUID="b">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="X/:Gone/:Elsewhere.wav"></PRIMARYKEY></ENTRY>
</PLAYLIST></NODE></SUBNODES></NODE>
</SUBNODES></NODE></PLAYLISTS>
</NML>"##;

    #[test]
    fn a_collection_file_reads_with_its_marks_and_paths_found_on_the_drive() {
        let root = drive("read");
        touch(&root.join("Users/dj/Music/Opener.wav"));
        touch(&root.join("Music/Crates/Moved.wav"));
        touch(&root.join("Other/Moved.wav"));
        let file = root.join("collection.nml");
        std::fs::write(&file, FILE).unwrap();
        let lib = read(&root, &file).unwrap();
        let [opener, moved, gone] = lib.tracks.as_slice() else {
            panic!("three tracks");
        };
        assert_eq!(
            Path::new(&opener.path),
            root.join("Users/dj/Music/Opener.wav")
        );
        assert_eq!(
            Path::new(&moved.path),
            root.join("Music/Crates/Moved.wav"),
            "the same name, sharing the most folders"
        );
        assert_eq!(gone.path, "", "not on this drive");
        assert_eq!(
            (opener.title.as_str(), opener.album.as_str()),
            ("Opener", "First")
        );
        assert_eq!((opener.bpm, opener.musical_key), (Some(124.0), Some(21)));
        assert_eq!((opener.key_text.as_str(), opener.rating), ("8A", 204));
        assert_eq!(opener.duration_s, Some(300.5));
        let grid = opener.grid.as_ref().unwrap();
        assert!((grid.bpm - 124.0).abs() < 1e-9 && (grid.anchor_s - 0.25).abs() < 1e-9);
        let drop = &opener.cues[1];
        assert_eq!(
            (drop.hotcue, drop.color.as_deref()),
            (Some(2), Some("#FF0000"))
        );
        assert!((drop.start_s - 60.25).abs() < 1e-9);
        assert!(
            (opener.cues[2].len_s - 1.9355).abs() < 1e-9,
            "a loop's length"
        );
        assert_eq!(
            lib.playlists,
            [
                ExternalNode::Playlist {
                    name: "Friday".into(),
                    tracks: vec![1, 0]
                },
                ExternalNode::Folder {
                    name: "Gigs".into(),
                    children: vec![ExternalNode::Playlist {
                        name: "Saturday".into(),
                        tracks: vec![2]
                    }]
                }
            ]
        );
        assert_eq!(with_lead(None, opener), *opener, "a WAV starts where it is");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_collection_file_wins_else_the_newest() {
        let at = |s: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let files = vec![
            (PathBuf::from("/k/new.nml"), at(30)),
            (PathBuf::from("/k/Backup/collection.nml"), at(10)),
            (PathBuf::from("/k/old.nml"), at(20)),
        ];
        assert_eq!(
            choose(&files),
            Some(PathBuf::from("/k/Backup/collection.nml"))
        );
        assert_eq!(choose(&files[..1]), Some(PathBuf::from("/k/new.nml")));
        assert_eq!(
            choose(&[files[0].clone(), files[2].clone()]),
            Some(PathBuf::from("/k/new.nml"))
        );
        assert_eq!(choose(&[]), None);

        let root = drive("find");
        assert_eq!(on_drive(&root), None);
        touch(&root.join("Deeper/Still/far.nml"));
        assert_eq!(on_drive(&root), None, "two folders down");
        touch(&root.join("Lists/mine.nml"));
        touch(&root.join(".hidden.nml"));
        assert_eq!(on_drive(&root), Some(root.join("Lists/mine.nml")));
        touch(&root.join("COLLECTION.NML"));
        assert_eq!(on_drive(&root), Some(root.join("COLLECTION.NML")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
