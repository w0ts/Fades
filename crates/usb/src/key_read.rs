//! A key's library as plain data, read from its `export.pdb`: each track's row and the
//! playlists in tree order. Used to write the NML twin of a finished key and, later, to read
//! a guest's key.
//!
//! Cues and beat grids live in the analysis files, not in the database. They come through
//! [`AnalysisSource`], so whatever reads those files plugs in beside this reader; what an
//! export has just written is one source ([`Exported`]).
//!
//! Times are in the library's timeline. The export shifts every cue and grid by its timing
//! nudge `offset_ms` ([`crate::track::device_track_from`]); [`library_ms`] takes it back off,
//! so both directions share one timeline.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use fades_formats::nml::MusicalKey;

use crate::Result;
use crate::cue_types::library_name;
use crate::existing::tree_positions;
use crate::m3u::PlaylistKey;
use crate::pdb::read::{Database, TreeNode};
use crate::track::DeviceTrack;

/// One track on the key, as its row says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyTrack {
    /// The row's id in `export.pdb`.
    pub id: u32,
    /// The path the player sees, e.g. `/Contents/A/B/x.mp3`.
    pub device_path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub comment: String,
    /// The key's name as the row has it ("8A", "Am", …).
    pub key_name: String,
    /// The key, when its name is one we know.
    pub key: Option<MusicalKey>,
    /// The row's tempo / 100; `None` when it has none.
    pub bpm: Option<f64>,
    pub duration_s: u32,
    pub bitrate_kbps: u32,
    pub sample_rate: u32,
    pub file_size: u32,
    /// 0–5 stars.
    pub stars: u8,
    /// The players' colour label, 0 for none.
    pub color_id: u8,
    pub year: u16,
    /// `YYYY-MM-DD`, or empty.
    pub date_added: String,
    /// `/PIONEER/USBANLZ/…/ANLZ0000.DAT`, or empty.
    pub analyze_path: String,
}

impl KeyTrack {
    /// The rating on the library's 0–255 scale (51 a star).
    pub fn rating(&self) -> u8 {
        self.stars.min(5) * 51
    }
}

/// A playlist on the key: its place in the tree and its tracks, as indices into
/// [`KeyLibrary::tracks`], in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPlaylist {
    pub key: PlaylistKey,
    pub tracks: Vec<usize>,
}

/// Everything `export.pdb` says about a key's library.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyLibrary {
    /// In the database's order.
    pub tracks: Vec<KeyTrack>,
    /// In tree order: each folder's children by their sort order, depth first.
    pub playlists: Vec<KeyPlaylist>,
}

/// One cue, in the library's timeline.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyCue {
    pub start_ms: f64,
    /// 0-based hot cue slot (A = 0); `None` for a memory cue.
    pub hotcue: Option<u8>,
    /// A loop's length; 0 for a point.
    pub len_ms: f64,
    pub name: String,
    /// The cue's own colour; `None` for its slot's usual one.
    pub rgb: Option<(u8, u8, u8)>,
    /// The library's type ([`crate::cue_types`]); a loop is told by its length.
    pub kind: i32,
}

/// A track's beat grid and cues, in the library's timeline.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyAnalysis {
    pub bpm: Option<f64>,
    /// Beat 1 of a bar.
    pub first_beat_ms: Option<f64>,
    pub cues: Vec<KeyCue>,
}

/// Where a track's cues and grid come from.
pub trait AnalysisSource {
    /// `None` when this source knows nothing of `track`.
    fn analysis(&self, track: &KeyTrack) -> Option<KeyAnalysis>;
}

/// No source at all: every track without cues or grid.
#[derive(Debug, Default)]
pub struct NoAnalysis;

impl AnalysisSource for NoAnalysis {
    fn analysis(&self, _track: &KeyTrack) -> Option<KeyAnalysis> {
        None
    }
}

/// A time on the key back in the library's timeline.
pub fn library_ms(device_ms: f64, offset_ms: f64) -> f64 {
    device_ms - offset_ms
}

/// What an export has just written for one track, back in the library's timeline.
pub fn analysis_of(t: &DeviceTrack, offset_ms: f64) -> KeyAnalysis {
    let gridded = t.bpm > 0.0;
    let cues = t
        .cues
        .iter()
        .map(|c| {
            let start_ms = library_ms(c.time_ms as f64, offset_ms);
            let len_ms = c
                .loop_end_ms
                .filter(|_| c.is_loop())
                .map_or(0.0, |end| (end - c.time_ms) as f64);
            KeyCue {
                start_ms,
                hotcue: c.hot_cue.checked_sub(1).and_then(|h| u8::try_from(h).ok()),
                len_ms,
                name: library_name(c.kind, &c.comment),
                rgb: c.rgb,
                kind: c.kind,
            }
        })
        .collect();
    KeyAnalysis {
        bpm: gridded.then_some(t.bpm),
        first_beat_ms: gridded.then(|| library_ms(t.first_beat_ms, offset_ms)),
        cues,
    }
}

/// The tracks an export has just written, by device path: their grids exactly as the
/// library has them, rather than as the analysis files round them.
#[derive(Debug, Default)]
pub struct Exported {
    by_path: HashMap<String, KeyAnalysis>,
}

impl Exported {
    pub fn new(tracks: &[DeviceTrack], offset_ms: f64) -> Self {
        Self {
            by_path: tracks
                .iter()
                .filter(|t| !t.device_path.is_empty())
                .map(|t| (t.device_path.clone(), analysis_of(t, offset_ms)))
                .collect(),
        }
    }
}

impl AnalysisSource for Exported {
    fn analysis(&self, track: &KeyTrack) -> Option<KeyAnalysis> {
        self.by_path.get(&track.device_path).cloned()
    }
}

/// The list (not folder) ids of a tree in tree order: each folder's children by sort order,
/// depth first from the root; lists the walk cannot reach (a damaged tree) after, in row
/// order.
pub fn tree_order(tree: &[TreeNode]) -> Vec<u32> {
    let mut children: BTreeMap<u32, Vec<&TreeNode>> = BTreeMap::new();
    for n in tree {
        children.entry(n.parent_id).or_default().push(n);
    }
    for list in children.values_mut() {
        list.sort_by_key(|n| n.sort_order);
    }
    let mut out = Vec::new();
    let mut seen: HashSet<u32> = HashSet::new();
    let mut stack: Vec<&TreeNode> = children
        .get(&0)
        .map_or_else(Vec::new, |roots| roots.iter().rev().copied().collect());
    while let Some(node) = stack.pop() {
        if !seen.insert(node.id) {
            continue;
        }
        if node.is_folder {
            stack.extend(children.get(&node.id).into_iter().flatten().rev());
        } else {
            out.push(node.id);
        }
    }
    for n in tree.iter().filter(|n| !n.is_folder) {
        if seen.insert(n.id) {
            out.push(n.id);
        }
    }
    out
}

fn names(rows: &[crate::pdb::read::Named]) -> HashMap<u32, String> {
    rows.iter().map(|r| (r.id, r.name.clone())).collect()
}

impl KeyLibrary {
    /// The library of the `export.pdb` at `pdb`.
    pub fn read(pdb: &Path) -> Result<Self> {
        Ok(Self::from_database(&Database::from_file(pdb)?))
    }

    pub fn from_database(db: &Database) -> Self {
        let artists = names(&db.artists);
        let genres = names(&db.genres);
        let labels = names(&db.labels);
        let keys = names(&db.keys);
        let albums: HashMap<u32, String> =
            db.albums.iter().map(|a| (a.id, a.name.clone())).collect();
        let name = |m: &HashMap<u32, String>, id: u32| m.get(&id).cloned().unwrap_or_default();
        let mut tracks: Vec<KeyTrack> = Vec::new();
        let mut index_of: HashMap<u32, usize> = HashMap::new();
        for r in db.tracks.iter().filter(|r| !r.file_path().is_empty()) {
            let key_name = name(&keys, r.key_id);
            let track = KeyTrack {
                id: r.id,
                device_path: r.file_path().to_owned(),
                title: r.title().to_owned(),
                artist: name(&artists, r.artist_id),
                album: name(&albums, r.album_id),
                genre: name(&genres, r.genre_id),
                label: name(&labels, r.label_id),
                comment: r.comment().to_owned(),
                key: MusicalKey::parse(key_name.trim()),
                key_name,
                bpm: (r.tempo > 0).then(|| f64::from(r.tempo) / 100.0),
                duration_s: u32::from(r.duration),
                bitrate_kbps: r.bitrate,
                sample_rate: r.sample_rate,
                file_size: r.file_size,
                stars: r.rating,
                color_id: r.color_id,
                year: r.year,
                date_added: r.date_added().to_owned(),
                analyze_path: r.analyze_path().to_owned(),
            };
            // A row listed twice: the last one wins, in the place of the first.
            if let Some(&at) = index_of.get(&r.id) {
                tracks[at] = track;
            } else {
                index_of.insert(r.id, tracks.len());
                tracks.push(track);
            }
        }
        let positions: HashMap<u32, PlaylistKey> = tree_positions(&db.tree).into_iter().collect();
        let mut entries = db.entries.clone();
        entries.sort_by_key(|e| (e.playlist_id, e.entry_index));
        let mut members: HashMap<u32, Vec<usize>> = HashMap::new();
        for e in &entries {
            if let Some(&at) = index_of.get(&e.track_id) {
                members.entry(e.playlist_id).or_default().push(at);
            }
        }
        let playlists = tree_order(&db.tree)
            .into_iter()
            .filter_map(|id| {
                Some(KeyPlaylist {
                    key: positions.get(&id)?.clone(),
                    tracks: members.remove(&id).unwrap_or_default(),
                })
            })
            .collect();
        Self { tracks, playlists }
    }
}

#[cfg(test)]
#[path = "key_read_tests.rs"]
mod tests;
