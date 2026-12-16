//! What the USB export page offers and sends: the
//! library's playlists as a ticked list, their tracks once each, only those of the ticked
//! collections, and the choices kept between runs (the date playlists' among them,
//! `dates`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::addon::CollectionInfo;
use crate::addon::library::{Library, Node, NodeKind};
use fades_usb::m3u::PlaylistKey;
use fades_usb::track::{SourceCue, SourceTrack};

use super::dates::{DateLists, TrackDates};

/// One playlist the page lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListEntry {
    pub id: i64,
    pub key: PlaylistKey,
    /// "Folder / Sub / Name": what is ticked and remembered.
    pub display: String,
    pub smart: bool,
    /// A plain playlist's tracks when listed (none for a smart list).
    pub tracks: Vec<i64>,
}

impl ListEntry {
    /// Its tracks in `members` (all with `None`).
    pub fn count(&self, members: Option<&HashSet<i64>>) -> usize {
        members.map_or(self.tracks.len(), |m| {
            self.tracks.iter().filter(|id| m.contains(id)).count()
        })
    }

    /// Its name and how many of its tracks go (those in `members`).
    pub fn label(&self, members: Option<&HashSet<i64>>) -> String {
        if self.smart {
            format!("{}   (smart)", self.display)
        } else {
            format!("{}   ({} tracks)", self.display, self.count(members))
        }
    }
}

/// The nodes in tree order: each folder's children by position, depth first.
fn tree_order(nodes: &[Node]) -> Vec<(&Node, Vec<String>)> {
    let mut children: BTreeMap<Option<i64>, Vec<&Node>> = BTreeMap::new();
    for n in nodes {
        children.entry(n.parent).or_default().push(n);
    }
    for list in children.values_mut() {
        list.sort_by_key(|n| n.position);
    }
    let mut out = Vec::new();
    let mut stack: Vec<(&Node, Vec<String>)> = children.get(&None).map_or_else(Vec::new, |roots| {
        roots.iter().rev().map(|n| (*n, Vec::new())).collect()
    });
    let mut seen = std::collections::HashSet::new();
    while let Some((node, folders)) = stack.pop() {
        if !seen.insert(node.id) {
            continue; // a parent loop in a damaged library
        }
        if node.kind == NodeKind::Folder {
            let mut inner = folders.clone();
            inner.push(node.name.clone());
            for child in children.get(&Some(node.id)).into_iter().flatten().rev() {
                stack.push((child, inner.clone()));
            }
        }
        out.push((node, folders));
    }
    out
}

/// The playlists and smart lists, in tree order; empty plain playlists left out.
pub fn list_playlists(lib: &Library) -> Result<Vec<ListEntry>, String> {
    let nodes = lib.nodes().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (node, folders) in tree_order(&nodes) {
        if node.kind == NodeKind::Folder {
            continue;
        }
        let smart = node.kind == NodeKind::Smartlist;
        let tracks = if smart {
            Vec::new()
        } else {
            lib.node_tracks(node.id).map_err(|e| e.to_string())?
        };
        if !smart && tracks.is_empty() {
            continue;
        }
        let mut parts = folders.clone();
        parts.push(node.name.clone());
        out.push(ListEntry {
            id: node.id,
            key: PlaylistKey {
                folders,
                name: node.name.clone(),
            },
            display: parts.join(" / "),
            smart,
            tracks,
        });
    }
    Ok(out)
}

fn source_track(lib: &Library, id: i64) -> Option<(SourceTrack, TrackDates)> {
    let row = lib.track(id).ok().flatten()?;
    if row.path.is_empty() {
        return None;
    }
    let cues = lib
        .cues(id)
        .unwrap_or_default()
        .into_iter()
        .map(|c| SourceCue {
            kind: c.kind,
            start_s: c.start_s,
            len_s: c.len_s,
            hotcue: c.hotcue,
            name: c.name,
            color: c.color,
        })
        .collect();
    let dates = TrackDates::parse(&row.import_date, &row.release_date);
    let track = SourceTrack {
        path: row.path,
        title: row.title,
        artist: row.artist,
        album: row.album,
        genre: row.genre,
        musical_key: row.musical_key,
        bpm: row.bpm,
        grid_anchor_s: row.grid_anchor_s,
        duration_s: row.duration_s,
        bitrate: row.bitrate,
        rating: row.rating,
        cues,
    };
    Some((track, dates))
}

/// The tracks of a selection, each once, and each playlist as indices into them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Collected {
    pub tracks: Vec<SourceTrack>,
    pub playlists: Vec<(PlaylistKey, Vec<usize>)>,
    /// When each track was imported and released, alongside `tracks`.
    pub dates: Vec<TrackDates>,
    /// Entries that could not be exported (no file to point at, a list that would not read).
    pub skipped: usize,
    /// Each track's library id, alongside `tracks`.
    pub ids: Vec<i64>,
}

/// The ticked playlists' tracks; the whole library, with no playlists, when none is ticked.
/// Only the tracks in `members` (the ticked collections') go: a playlist left with none is
/// not written.
pub fn collect(
    lib: &Library,
    chosen: &[ListEntry],
    members: &HashSet<i64>,
) -> Result<Collected, String> {
    let mut out = Collected::default();
    if chosen.is_empty() {
        for row in lib.tracks().map_err(|e| e.to_string())? {
            if !members.contains(&row.id) {
                continue;
            }
            match source_track(lib, row.id) {
                Some((t, d)) => {
                    out.tracks.push(t);
                    out.dates.push(d);
                    out.ids.push(row.id);
                }
                None => out.skipped += 1,
            }
        }
        return Ok(out);
    }
    let mut index_of: HashMap<i64, usize> = HashMap::new();
    for list in chosen {
        let ids = match lib.node_tracks(list.id) {
            Ok(ids) => ids,
            Err(e) => {
                log::warn!("usb export: skipping {}: {e}", list.display);
                continue;
            }
        };
        let mut at_list = Vec::new();
        for id in ids.into_iter().filter(|id| members.contains(id)) {
            let at = if let Some(&at) = index_of.get(&id) {
                at
            } else {
                let Some((t, d)) = source_track(lib, id) else {
                    out.skipped += 1;
                    continue;
                };
                out.tracks.push(t);
                out.dates.push(d);
                out.ids.push(id);
                index_of.insert(id, out.tracks.len() - 1);
                out.tracks.len() - 1
            };
            at_list.push(at);
        }
        if !at_list.is_empty() {
            out.playlists.push((list.key.clone(), at_list));
        }
    }
    Ok(out)
}

impl Collected {
    /// The library's analysis of its tracks (`by_id`, from the app), by their file: what
    /// the key's analysis file for the app's Next is written from.
    pub fn analyses(
        &self,
        by_id: &HashMap<i64, crate::addon::library::drive_analysis::TrackAnalysis>,
    ) -> fades_usb::drive_file::Analyses {
        self.ids
            .iter()
            .zip(&self.tracks)
            .filter_map(|(id, t)| Some((PathBuf::from(&t.path), by_id.get(id)?.clone())))
            .collect()
    }

    /// This selection with the date playlists of its tracks after its own playlists.
    pub fn with_date_playlists(self, choices: &DateLists) -> Self {
        let paths: Vec<&str> = self.tracks.iter().map(|t| t.path.as_str()).collect();
        let playlists =
            super::dates::with_date_playlists(&self.playlists, &paths, &self.dates, choices);
        Self { playlists, ..self }
    }
}

/// The ticked collections: those `remembered` (ids) the app still has, in the app's
/// order; with nothing remembered yet, those active in the library.
pub fn picked_collections(remembered: Option<&[String]>, known: &[CollectionInfo]) -> Vec<String> {
    known
        .iter()
        .filter(|c| remembered.map_or(c.active, |ids| ids.contains(&c.id)))
        .map(|c| c.id.clone())
        .collect()
}

/// The summary's line naming the collections the export took its tracks from.
pub fn from_collections(names: &[String]) -> String {
    let lead = if names.len() == 1 {
        crate::i18n::tr("From the collection")
    } else {
        crate::i18n::tr("From the collections")
    };
    format!("{lead} {}.", names.join(", "))
}

/// The choices the page keeps between runs: the ticked playlists and collections, the
/// destination and the date playlists'. A file of its own beside the settings
/// ([`CHOICES_FILE`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remembered {
    pub playlists: Vec<String>,
    /// The ticked collections' ids; `None` until a choice is made.
    pub collections: Option<Vec<String>>,
    pub destination: String,
    pub dates: DateLists,
    /// Also write the Engine library; on unless turned off.
    pub engine: bool,
}

impl Default for Remembered {
    fn default() -> Self {
        Self {
            playlists: Vec::new(),
            collections: None,
            destination: String::new(),
            dates: DateLists::default(),
            engine: true,
        }
    }
}

/// The file the choices are kept in, in the app's data folder.
pub const CHOICES_FILE: &str = "usb-export-choices.json";

/// The key the date playlists' choices are kept under, here and in the app's settings,
/// where earlier versions kept them.
const DATES_KEY: &str = "date_lists";

impl Remembered {
    /// Read field by field; anything unreadable is the default. With no date choices of its
    /// own, those the app's settings (`app_settings`, its file's text) kept are taken over.
    pub fn read_carrying(text: &str, app_settings: &str) -> Self {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let earlier = || {
            serde_json::from_str::<serde_json::Value>(app_settings)
                .ok()
                .and_then(|s| s.get(DATES_KEY).cloned())
        };
        let dates = v.get(DATES_KEY).cloned().or_else(earlier);
        Self {
            playlists: strings(v.get("playlists")).unwrap_or_default(),
            collections: strings(v.get("collections")),
            destination: v
                .get("destination")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            dates: dates.map_or_else(DateLists::default, |d| DateLists::read(&d)),
            engine: v
                .get("engine")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
        }
    }

    pub fn write(&self) -> String {
        let mut doc = serde_json::json!({
            "playlists": self.playlists,
            "destination": self.destination,
            "engine": self.engine,
            DATES_KEY: self.dates.to_json(),
        });
        if let Some(ids) = &self.collections {
            doc["collections"] = serde_json::json!(ids);
        }
        doc.to_string()
    }

    /// The choices kept in `dir`; the app's settings there give the date playlists'
    /// when there are none of their own.
    pub fn load(dir: &Path) -> Self {
        let own = match std::fs::read_to_string(dir.join(CHOICES_FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                log::warn!("usb export: cannot read the page's choices: {e}");
                String::new()
            }
        };
        let app = std::fs::read_to_string(app_settings_file(dir)).unwrap_or_default();
        Self::read_carrying(&own, &app)
    }

    /// Kept in `dir`, whole, through a temporary file renamed over the old one.
    pub fn save(&self, dir: &Path) {
        let path = dir.join(CHOICES_FILE);
        let temporary = path.with_extension("json.tmp");
        let saved = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&temporary, self.write()))
            .and_then(|()| std::fs::rename(&temporary, &path));
        if let Err(e) = saved {
            log::warn!("usb export: cannot save the page's choices: {e}");
        }
    }
}

/// The strings of a JSON array (others left out); `None` when `v` is not an array.
fn strings(v: Option<&serde_json::Value>) -> Option<Vec<String>> {
    v.and_then(serde_json::Value::as_array).map(|a| {
        a.iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect()
    })
}

/// The app's settings file: `FADES_SETTINGS` when set, else `settings.json` in its folder.
fn app_settings_file(dir: &Path) -> PathBuf {
    fades_formats::env::var_os("FADES_SETTINGS")
        .map_or_else(|| dir.join("settings.json"), PathBuf::from)
}

/// (name, root) of every mounted external drive or stick: the boot volume, read-only
/// ones, disk images, network shares and the computer's own volumes left out.
pub fn removable_volumes() -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    if cfg!(windows) {
        let system = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".into())
            .to_uppercase();
        for letter in 'A'..='Z' {
            let root = PathBuf::from(format!("{letter}:\\"));
            if format!("{letter}:") != system && root.is_dir() && writable(&root) {
                found.push((format!("{letter}:"), root));
            }
        }
    } else if let Ok(entries) = std::fs::read_dir("/Volumes") {
        for e in entries.flatten() {
            let root = e.path();
            // The boot volume is a link back to "/".
            let boot = std::fs::symlink_metadata(&root).is_ok_and(|m| m.file_type().is_symlink());
            let name = e.file_name().to_string_lossy().into_owned();
            // Only sticks and external drives: no disk image, no network
            // share, no volume of the computer's own disk.
            if !boot
                && !name.starts_with('.')
                && root.is_dir()
                && writable(&root)
                && crate::drive_kind(&root).may_be_guest()
            {
                found.push((name, root));
            }
        }
    }
    found.sort_by_key(|(name, _)| name.to_lowercase());
    found
}

fn writable(root: &Path) -> bool {
    std::fs::metadata(root).is_ok_and(|m| !m.permissions().readonly())
}

/// Bytes in the regular files among `paths`.
pub fn total_size<'a>(paths: impl Iterator<Item = &'a Path>) -> u64 {
    paths
        .filter_map(|p| std::fs::metadata(p).ok().filter(std::fs::Metadata::is_file))
        .map(|m| m.len())
        .sum()
}

#[cfg(test)]
#[path = "collect_tests.rs"]
mod tests;
