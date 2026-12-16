//! Plain `.m3u8` playlists beside the database, for everything that is not
//! a CDJ: UTF-8, paths relative to the playlist, each in its playlist's folders.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::names::sanitise;
use crate::track::DeviceTrack;

pub const M3U_DIRNAME: &str = "PLAYLISTS";
pub const EXTENSION: &str = ".m3u8";
const FIRST_LINE: &str = "#EXTM3U";
/// Marks the files written here, so a stale copy of ours can be cleaned up. The same
/// marker earlier keys carry, so those are tidied too.
pub const MARKER: &str = "# Written by Track Kommander";
const MARKER_WITHIN: usize = 512;

/// A playlist's place: its folders, outermost first, and its name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlaylistKey {
    pub folders: Vec<String>,
    pub name: String,
}

/// The playlists of an export, in order: key -> indices into the export's tracks.
pub type Playlists = Vec<(PlaylistKey, Vec<usize>)>;

/// Does the file at `path` carry `marker` near its top?
pub fn marked(path: &Path, marker: &str) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::with_capacity(MARKER_WITHIN);
    if std::io::Read::read_to_end(
        &mut std::io::Read::take(&mut file, MARKER_WITHIN as u64),
        &mut head,
    )
    .is_err()
    {
        return false;
    }
    head.windows(marker.len()).any(|w| w == marker.as_bytes())
}

fn entry(device_path: &str, playlist_dir: &str) -> String {
    let depth = playlist_dir.split('/').filter(|p| !p.is_empty()).count();
    format!(
        "{}{}",
        "../".repeat(depth),
        device_path.trim_start_matches('/')
    )
}

fn stem_of(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

/// One playlist's file contents.
pub fn render(tracks: &[DeviceTrack], indices: &[usize], playlist_dir: &str) -> String {
    let mut lines = vec![FIRST_LINE.to_owned(), MARKER.to_owned()];
    for &i in indices {
        let Some(t) = tracks.get(i).filter(|t| !t.device_path.is_empty()) else {
            continue;
        };
        let artist = t.artist.trim();
        let title_raw = if t.title.is_empty() {
            stem_of(&t.source)
        } else {
            t.title.clone()
        };
        let title = title_raw.trim();
        let label = if artist.is_empty() {
            title.to_owned()
        } else {
            format!("{artist} - {title}")
        };
        let label = label.replace(['\n', '\r'], " ");
        lines.push(format!("#EXTINF:{},{label}", t.duration_s));
        lines.push(entry(&t.device_path, playlist_dir));
    }
    lines.join("\n") + "\n"
}

/// A safe name for the playlist `name`, made unique among `taken` (lower-cased) in its
/// folder with " (2)", " (3)", …
pub(crate) fn filename_for(name: &str, taken: &mut HashSet<String>, extension: &str) -> String {
    let stem = Some(sanitise(name))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "playlist".into());
    let mut candidate = format!("{stem}{extension}");
    let mut n = 2;
    while taken.contains(&candidate.to_lowercase()) {
        candidate = format!("{stem} ({n}){extension}");
        n += 1;
    }
    taken.insert(candidate.to_lowercase());
    candidate
}

/// The folder under `out_dir` for the playlist at `key`: its folders, each made safe.
pub(crate) fn folder_for(out_dir: &Path, key: &PlaylistKey) -> PathBuf {
    key.folders.iter().fold(out_dir.to_path_buf(), |dir, f| {
        let s = sanitise(f);
        dir.join(if s.is_empty() { "folder".into() } else { s })
    })
}

/// Deletes the top-level copy, ours (it carries `marker`), of a playlist that now sits in a
/// folder. A name this run wrote at the top level itself is kept.
pub(crate) fn remove_flat_leftovers(out_dir: &Path, written: &[PathBuf], marker: &str) -> usize {
    let top: HashSet<String> = written
        .iter()
        .filter(|p| p.parent() == Some(out_dir))
        .map(|p| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
        })
        .collect();
    let mut removed = 0;
    for path in written {
        let name = path.file_name().unwrap_or_default();
        if path.parent() == Some(out_dir) || top.contains(&name.to_string_lossy().to_lowercase()) {
            continue;
        }
        let flat = out_dir.join(name);
        if flat.is_file() && marked(&flat, marker) && std::fs::remove_file(&flat).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Writes every playlist under `<dest>/PLAYLISTS/`; returns what it wrote. A playlist with
/// no track on the key is skipped.
pub fn write_playlists(
    dest: &Path,
    tracks: &[DeviceTrack],
    playlists: &Playlists,
) -> std::io::Result<Vec<PathBuf>> {
    if playlists.is_empty() {
        return Ok(Vec::new());
    }
    let out_dir = dest.join(M3U_DIRNAME);
    std::fs::create_dir_all(&out_dir)?;
    let empty = format!("{FIRST_LINE}\n{MARKER}\n");
    let mut written = Vec::new();
    let mut taken: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    for (key, members) in playlists {
        let folder = folder_for(&out_dir, key);
        let rel = folder
            .strip_prefix(dest)
            .unwrap_or(&folder)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let body = render(tracks, members, &rel);
        if body == empty {
            continue;
        }
        let name = filename_for(
            &key.name,
            taken.entry(folder.clone()).or_default(),
            EXTENSION,
        );
        let target = folder.join(name);
        std::fs::create_dir_all(&folder)?;
        crate::plan::write_if_changed(&target, body.as_bytes())?;
        written.push(target);
    }
    remove_flat_leftovers(&out_dir, &written, MARKER);
    Ok(written)
}

/// Playlists keyed for lookup, keeping their order.
pub fn named(playlists: &Playlists) -> BTreeMap<&PlaylistKey, &[usize]> {
    playlists.iter().map(|(k, v)| (k, v.as_slice())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, artist: &str, title: &str) -> DeviceTrack {
        DeviceTrack {
            source: PathBuf::from("/m/x.mp3"),
            device_path: path.into(),
            artist: artist.into(),
            title: title.into(),
            duration_s: 61,
            ..DeviceTrack::default()
        }
    }

    #[test]
    fn a_playlist_in_a_folder_climbs_back_to_the_root() {
        let tracks = vec![
            track("/Contents/A/B/a.mp3", "A", "Song\nTwo"),
            track("", "B", "never copied"),
            track("/Contents/c.mp3", "", ""),
        ];
        let body = render(&tracks, &[0, 1, 2, 9], "PLAYLISTS/Gigs");
        assert_eq!(
            body,
            "#EXTM3U\n# Written by Track Kommander\n#EXTINF:61,A - Song Two\n../../Contents/A/B/a.mp3\n#EXTINF:61,x\n../../Contents/c.mp3\n"
        );
    }

    #[test]
    fn playlists_are_written_once_and_moved_ones_tidied() {
        let key = tempfile::tempdir().expect("key");
        let tracks = vec![track("/Contents/a.mp3", "A", "S")];
        let flat = PlaylistKey {
            folders: vec![],
            name: "Set".into(),
        };
        write_playlists(key.path(), &tracks, &vec![(flat, vec![0])]).expect("flat");
        assert!(key.path().join("PLAYLISTS/Set.m3u8").is_file());
        let moved = PlaylistKey {
            folders: vec!["Gigs".into()],
            name: "Set".into(),
        };
        let none = PlaylistKey {
            folders: vec![],
            name: "Empty".into(),
        };
        let written = write_playlists(key.path(), &tracks, &vec![(moved, vec![0]), (none, vec![])])
            .expect("moved");
        assert_eq!(written, vec![key.path().join("PLAYLISTS/Gigs/Set.m3u8")]);
        assert!(!key.path().join("PLAYLISTS/Set.m3u8").exists());
    }
}
