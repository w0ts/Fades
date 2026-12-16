//! What a key already holds, read back from its own `export.pdb`: its tracks, by path, as much of each as a rebuild needs to
//! write the row again, its artwork rows, and its playlists by their place in the tree.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::m3u::PlaylistKey;
use crate::pdb::edit::TrackFields;
use crate::pdb::read::{Database, TreeNode};

/// A track already on the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried {
    pub file_path: String,
    pub analyze_path: String,
    pub fields: TrackFields,
}

/// What a key already holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Existing {
    /// By device path, in the database's order.
    pub tracks: Vec<(String, Carried)>,
    index: HashMap<String, usize>,
    /// Tree position -> the device paths in it, in order.
    pub playlists: Vec<(PlaylistKey, Vec<String>)>,
    /// The artwork rows, each id once: (id, path).
    pub artwork: Vec<crate::artwork::Row>,
    /// There is a database and it could not be read.
    pub unreadable: bool,
}

impl Existing {
    pub fn unreadable() -> Self {
        Self {
            unreadable: true,
            ..Self::default()
        }
    }

    pub fn contains(&self, device_path: &str) -> bool {
        self.index.contains_key(device_path)
    }

    pub fn get(&self, device_path: &str) -> Option<&Carried> {
        self.index.get(device_path).map(|&i| &self.tracks[i].1)
    }

    fn insert(&mut self, path: String, carried: Carried) {
        if let Some(&i) = self.index.get(&path) {
            self.tracks[i].1 = carried;
        } else {
            self.index.insert(path.clone(), self.tracks.len());
            self.tracks.push((path, carried));
        }
    }

    fn playlist(&mut self, key: PlaylistKey) -> &mut Vec<String> {
        let at = if let Some(i) = self.playlists.iter().position(|(k, _)| *k == key) {
            i
        } else {
            self.playlists.push((key, Vec::new()));
            self.playlists.len() - 1
        };
        &mut self.playlists[at].1
    }
}

/// Playlist id -> (enclosing folders, name), for the lists (not the folders) of a tree.
pub fn tree_positions(tree: &[TreeNode]) -> Vec<(u32, PlaylistKey)> {
    let nodes: HashMap<u32, &TreeNode> = tree.iter().map(|n| (n.id, n)).collect();
    let position = |n: &TreeNode| -> PlaylistKey {
        let mut folders = Vec::new();
        // The ids below the node being looked at: a parent loop in a damaged database ends
        // where it comes back to one of them.
        let mut seen: Vec<u32> = Vec::new();
        let mut at = n;
        while let Some(parent) = nodes.get(&at.parent_id) {
            if seen.contains(&parent.id) || !parent.is_folder {
                break;
            }
            folders.push(parent.name.clone());
            seen.push(at.id);
            at = parent;
        }
        folders.reverse();
        PlaylistKey {
            folders,
            name: n.name.clone(),
        }
    };
    let mut out: Vec<(u32, PlaylistKey)> = Vec::new();
    for n in tree.iter().filter(|n| !n.is_folder) {
        let key = position(n);
        match out.iter_mut().find(|(id, _)| *id == n.id) {
            Some(slot) => slot.1 = key,
            None => out.push((n.id, key)),
        }
    }
    out
}

fn last_name(rows: &[crate::pdb::read::Named]) -> HashMap<u32, String> {
    rows.iter().map(|r| (r.id, r.name.clone())).collect()
}

/// Reads a key's current library; empty when there is none, marked unreadable when there
/// is one that cannot be read.
pub fn read_existing(pdb: &Path) -> Existing {
    if !pdb.is_file() {
        return Existing::default();
    }
    let db = match Database::from_file(pdb) {
        Ok(db) => db,
        Err(e) => {
            log::warn!(
                "cannot read {}: {e}; starting a fresh library",
                pdb.display()
            );
            return Existing::unreadable();
        }
    };
    let artists = last_name(&db.artists);
    let genres = last_name(&db.genres);
    let keys = last_name(&db.keys);
    let albums: HashMap<u32, String> = db.albums.iter().map(|a| (a.id, a.name.clone())).collect();
    let name = |m: &HashMap<u32, String>, id: u32| m.get(&id).filter(|n| !n.is_empty()).cloned();
    let artwork: BTreeMap<u32, String> =
        db.artwork.iter().map(|a| (a.id, a.name.clone())).collect();
    let mut out = Existing::default();
    let mut by_id: HashMap<u32, String> = HashMap::new();
    for r in &db.tracks {
        let path = r.file_path().to_owned();
        if path.is_empty() {
            continue;
        }
        by_id.insert(r.id, path.clone());
        let filename = if r.filename().is_empty() {
            path.rsplit('/').next().unwrap_or_default().to_owned()
        } else {
            r.filename().to_owned()
        };
        let fields = TrackFields {
            title: r.title().to_owned(),
            file_path: path.clone(),
            filename,
            artist: name(&artists, r.artist_id),
            album: name(&albums, r.album_id),
            genre: name(&genres, r.genre_id),
            key: name(&keys, r.key_id),
            comment: r.comment().to_owned(),
            analyze_path: r.analyze_path().to_owned(),
            tempo: r.tempo,
            duration: r.duration,
            bitrate: r.bitrate,
            sample_rate: r.sample_rate,
            file_size: r.file_size,
            rating: r.rating,
            year: r.year,
            track_number: r.track_number,
            // An id no row has would come to mean whatever picture takes it next.
            artwork_id: if artwork.contains_key(&r.artwork_id) {
                r.artwork_id
            } else {
                0
            },
            ..TrackFields::default()
        };
        out.insert(
            path.clone(),
            Carried {
                file_path: path,
                analyze_path: r.analyze_path().to_owned(),
                fields,
            },
        );
    }
    out.artwork = artwork.into_iter().collect();
    let lists = tree_positions(&db.tree);
    let key_of: HashMap<u32, &PlaylistKey> = lists.iter().map(|(id, k)| (*id, k)).collect();
    let mut entries = db.entries.clone();
    entries.sort_by_key(|e| (e.playlist_id, e.entry_index));
    for e in &entries {
        if let (Some(key), Some(path)) = (key_of.get(&e.playlist_id), by_id.get(&e.track_id)) {
            out.playlist((*key).clone()).push(path.clone());
        }
    }
    for (_, key) in &lists {
        out.playlist(key.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdb::edit::Editor;
    use crate::pdb::seed;

    #[test]
    fn a_key_is_read_back_with_its_tree() {
        let mut ed = Editor::new(seed::build()).expect("seed");
        let fields = TrackFields {
            title: "T".into(),
            file_path: "/Contents/a.mp3".into(),
            filename: "a.mp3".into(),
            artist: Some("A".into()),
            tempo: 12_000,
            ..TrackFields::default()
        };
        let id = ed.add_track(&fields).expect("track");
        let gigs = ed.create_playlist("Gigs", 0, true).expect("folder");
        let set = ed.create_playlist("Set", gigs, false).expect("list");
        ed.create_playlist("Empty", 0, false).expect("list");
        ed.add_to_playlist(set, id).expect("entry");
        let dir = tempfile::tempdir().expect("dir");
        let pdb = dir.path().join("export.pdb");
        std::fs::write(&pdb, ed.into_bytes()).expect("write");
        let existing = read_existing(&pdb);
        assert!(existing.contains("/Contents/a.mp3"));
        let carried = existing.get("/Contents/a.mp3").expect("carried");
        assert_eq!(carried.fields.artist.as_deref(), Some("A"));
        assert_eq!(carried.fields.tempo, 12_000);
        let keys: Vec<_> = existing
            .playlists
            .iter()
            .map(|(k, v)| (k.folders.clone(), k.name.clone(), v.len()))
            .collect();
        assert_eq!(
            keys,
            vec![
                (vec!["Gigs".to_owned()], "Set".to_owned(), 1),
                (vec![], "Empty".to_owned(), 0)
            ]
        );
        std::fs::write(&pdb, b"junk").expect("write");
        assert!(read_existing(&pdb).unreadable);
        assert_eq!(read_existing(&dir.path().join("none")), Existing::default());
    }
}
