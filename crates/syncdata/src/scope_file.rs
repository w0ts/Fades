//! What each device takes from the others: what each of those says it gives
//! (see `given`), applied by the device that takes it.
//!
//! Record files go to every device the library folder is shared with; a
//! device's choice for another one ([`Local`], from its own settings, when
//! the other one's version does not say what it gives) is applied by itself when it imports that device's records ([`sources`]):
//! track records and history always pass, lists and their entries only
//! when the choice holds them. A device that is listed but whose choice is
//! not made yet is held: nothing of its records is read.
//!
//! **What was given comes back edited.** The records of a device also pass
//! for the tracks and lists this device gives it: their edits there (a cue,
//! a rating, the order of a playlist) reach this one. What it removes of
//! them does not ([`SourceScope::kept`]).
//!
//! To pick, a device needs the other one's lists; to resolve a pick, their
//! tracks. Each device therefore publishes two files, each written only
//! by itself:
//! - its **summary** ([`Summary`], `<device dir>.json` in the small
//!   catalog folder, which is shared with a device before the choice):
//!   list names, keys, kinds and places, collection names, and per list
//!   and collection a track count and the audio size. No track identity,
//!   no path, no tag: only what the picker shows;
//! - its **catalog** ([`Published`], `records/<device dir>/catalog.json`
//!   in the library folder, shared only once a choice is made): its lists
//!   with their tracks, its collections with their members, what it gives
//!   each other device ([`Gives`]), and what it takes from each ([`Take`]),
//!   so a device offers the audio files of what is taken and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Result, io};
use crate::given::{self, Given, Gives, Said};
use crate::record::Kind;
use crate::scope::{Catalog, Resolved, Scope};
use crate::settings::Switches;
use crate::shard::{self, RECORDS_DIR};

/// The format this version writes and the newest it reads.
pub const CATALOG_FORMAT: u32 = 1;
/// A catalog file bigger than this is not read.
const MAX_CATALOG_BYTES: u64 = 64 << 20;

/// What a device takes of another one's audio files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Take {
    /// Every track's audio.
    Whole,
    /// The audio of these tracks (identities) only.
    Tracks(BTreeSet<String>),
}

/// What one device publishes: its catalog and what it takes from each
/// other device (by that device's directory name).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Published {
    pub catalog: Catalog,
    pub takes: BTreeMap<String, Take>,
    /// What it gives each other device; `None` from an earlier version.
    pub gives: Option<Gives>,
}

impl Published {
    fn said(&self) -> Said<'_> {
        self.gives.as_ref().map_or(Said::Older, Said::Told)
    }

    /// What it gives the device directory `dir`.
    fn given_to(&self, dir: &str) -> Option<&Given> {
        self.gives.as_ref()?.get(dir)
    }

    /// The tracks it gives the device directory `dir`, resolved against its
    /// own catalog: `None` for the whole library, or when it does not say
    /// what it gives (an earlier version); none for a device it does not
    /// name.
    pub fn given_tracks(&self, dir: &str) -> Option<BTreeSet<String>> {
        self.gives.as_ref()?;
        match self.given_to(dir).map(|g| &g.scope) {
            Some(Scope::Whole) => None,
            Some(scope) => Some(self.catalog.resolve(scope).tracks),
            None => Some(BTreeSet::new()),
        }
    }

    /// What it takes from `device` (its ID); nothing when it says nothing.
    pub fn take_of(&self, device: &str) -> Take {
        self.takes
            .get(&shard::device_dir(device))
            .cloned()
            .unwrap_or_else(|| Take::Tracks(BTreeSet::new()))
    }

    fn to_value(&self) -> Value {
        let takes: serde_json::Map<String, Value> = self
            .takes
            .iter()
            .map(|(dir, take)| {
                let v = match take {
                    Take::Whole => serde_json::json!({ "kind": "whole" }),
                    Take::Tracks(t) => serde_json::json!({ "kind": "tracks", "tracks": t }),
                };
                (dir.clone(), v)
            })
            .collect();
        let mut out = serde_json::json!({
            "fades_sync_catalog": CATALOG_FORMAT,
            "catalog": self.catalog,
            "takes": takes,
        });
        if let Some(gives) = &self.gives {
            out["gives"] = serde_json::json!(gives);
        }
        out
    }

    /// Reads a file's text. A take this version cannot read is nothing
    /// (no audio offered for it), never the whole library.
    fn from_text(text: &[u8]) -> std::result::Result<Self, String> {
        let v: Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
        let format = v
            .get("fades_sync_catalog")
            .and_then(Value::as_u64)
            .ok_or("not a catalog file")?;
        if format > u64::from(CATALOG_FORMAT) {
            return Err(format!("written by a newer version (format {format})"));
        }
        let catalog = match v.get("catalog") {
            Some(c) => serde_json::from_value(c.clone()).map_err(|e| e.to_string())?,
            None => Catalog::default(),
        };
        let mut takes = BTreeMap::new();
        for (dir, entry) in v
            .get("takes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let take = match entry.get("kind").and_then(Value::as_str) {
                Some("whole") => Take::Whole,
                _ => Take::Tracks(
                    entry
                        .get("tracks")
                        .and_then(|t| serde_json::from_value(t.clone()).ok())
                        .unwrap_or_default(),
                ),
            };
            takes.insert(dir.clone(), take);
        }
        // Said, but not readable: it gives nothing this version knows of.
        let gives = v
            .get("gives")
            .map(|g| serde_json::from_value(g.clone()).unwrap_or_default());
        Ok(Self {
            catalog,
            takes,
            gives,
        })
    }
}

/// The catalog file's name in a device's records directory.
pub const CATALOG_FILE: &str = "catalog.json";

/// The catalog file of the device directory `dir` in the library folder
/// `root`.
pub fn file_of(root: &Path, dir: &str) -> PathBuf {
    root.join(RECORDS_DIR).join(dir).join(CATALOG_FILE)
}

/// Replaces `path` with `text` (never half written) when it differs.
pub fn replace(path: &Path, text: &str) -> Result<bool> {
    if fs::read(path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(false);
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(io(dir))?;
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    // A leading dot and `.part`: the engine neither announces nor sends it.
    let part = dir.join(format!(".{name}.part"));
    fs::write(&part, text).map_err(io(&part))?;
    fs::rename(&part, path).map_err(io(path))?;
    Ok(true)
}

fn read_text(path: &Path) -> std::result::Result<Option<Vec<u8>>, String> {
    match fs::metadata(path) {
        Err(_) => Ok(None),
        Ok(m) if m.len() > MAX_CATALOG_BYTES => Err("the file is too big".into()),
        Ok(_) => fs::read(path).map(Some).map_err(|e| e.to_string()),
    }
}

/// Writes this device's catalog file into the library folder `root` when
/// it differs from the one there. `true` when it was written.
pub fn write(root: &Path, device: &str, published: &Published) -> Result<bool> {
    let text = serde_json::to_string(&published.to_value()).unwrap_or_default();
    replace(&file_of(root, &shard::device_dir(device)), &text)
}

/// The catalog the device directory `dir` published: `Ok(None)` when it
/// has not arrived; an error when it cannot be read.
pub fn read(root: &Path, dir: &str) -> std::result::Result<Option<Published>, String> {
    match read_text(&file_of(root, dir))? {
        None => Ok(None),
        Some(t) => Published::from_text(&t).map(Some),
    }
}

/// One list of a summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SummaryList {
    pub key: String,
    pub name: String,
    pub kind: Option<crate::scope::ListKind>,
    pub parent: Option<String>,
    /// Tracks it brings (a folder: everything under it).
    pub tracks: usize,
    /// Their audio files' size, in bytes (as far as known).
    pub bytes: u64,
    /// The collections (by identity) that bring it along (see
    /// `Catalog::with_brought`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub brought_by: Vec<String>,
}

/// One collection of a summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SummaryCollection {
    pub name: String,
    pub tracks: usize,
    pub bytes: u64,
    /// Its identity (empty from an earlier version).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// When it was last named (milliseconds since 1970; 0: not known).
    pub named: u64,
    /// The devices (their IDs) it is shared with.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
}

/// What the picker of another device shows of this library: names,
/// places, kinds and counts, nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub format: u32,
    pub lists: Vec<SummaryList>,
    pub collections: Vec<SummaryCollection>,
    /// Every track, and every audio file's size.
    pub tracks: usize,
    pub bytes: u64,
    /// What this device shares with each other own device, by that one's
    /// directory name (see `pair`).
    #[serde(
        deserialize_with = "crate::pair::readable_pairs",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub pairs: BTreeMap<String, crate::pair::Pair>,
    /// Syncing is switched off on this device.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// The devices (directory names) this one paused.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub paused: BTreeSet<String>,
    /// The audio that does not fit here, by its sender's directory name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub waiting: BTreeMap<String, Short>,
    /// What this device has of each shared collection (by its identity):
    /// every track with its audio here, whichever device added it, but those
    /// a device sharing it has only in a collection that is not shared (see
    /// `offers`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub holds: BTreeMap<String, Holds>,
    /// The tracks that left each shared collection (see `leaving`).
    #[serde(
        deserialize_with = "crate::pair::readable_left",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub left: BTreeMap<String, crate::leaving::Left>,
    /// The collections most of which went at once here: the person is asked
    /// on this device (how many tracks; see `leaving::Removal`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub asks: BTreeMap<String, usize>,
    /// The tracks this device wants back of each shared collection, whoever
    /// added them (see `leaving::Shared::back`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub wants: BTreeMap<String, BTreeSet<String>>,
}

/// Tracks with their audio here, and its size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Holds {
    pub tracks: usize,
    pub bytes: u64,
}

/// Audio that does not fit on a device: what it needs and what is free.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Short {
    pub need: u64,
    pub free: u64,
}

impl Summary {
    /// The summary of `catalog`; `sizes`: each track's audio size here.
    pub fn of(catalog: &Catalog, sizes: &BTreeMap<String, u64>) -> Self {
        let bytes =
            |tracks: &BTreeSet<String>| -> u64 { tracks.iter().filter_map(|t| sizes.get(t)).sum() };
        let lists = catalog
            .lists
            .values()
            .map(|l| {
                let one = Scope::Parts(crate::scope::Parts {
                    playlists: [l.key.clone()].into(),
                    ..crate::scope::Parts::default()
                });
                let r = catalog.resolve(&one);
                SummaryList {
                    key: l.key.clone(),
                    name: l.name.clone(),
                    kind: Some(l.kind),
                    parent: l.parent.clone(),
                    tracks: r.tracks.len(),
                    bytes: bytes(&r.tracks),
                    brought_by: l.brought_by.clone(),
                }
            })
            .collect();
        let collections = catalog
            .collections
            .iter()
            .filter_map(|(name, members)| {
                // Only the tracks whose audio is here: a collection that
                // holds stand-ins for another device's tracks is that
                // device's, and counting them would offer its whole
                // library again under this device's collection name.
                let own: BTreeSet<String> = members
                    .iter()
                    .filter(|t| sizes.contains_key(*t))
                    .cloned()
                    .collect();
                let info = catalog.collection_info.iter().find(|c| &c.name == name);
                (!own.is_empty()).then(|| SummaryCollection {
                    name: name.clone(),
                    tracks: own.len(),
                    bytes: bytes(&own),
                    id: info.map_or_else(String::new, |c| c.id.clone()),
                    named: info.map_or(0, |c| c.named),
                    to: info.map_or_else(Vec::new, |c| c.to.clone()),
                })
            })
            .collect();
        Self {
            format: CATALOG_FORMAT,
            lists,
            collections,
            tracks: catalog.tracks.len(),
            bytes: bytes(&catalog.tracks),
            ..Self::default()
        }
    }
}

/// Writes this device's summary into the catalog folder `root`.
pub fn write_summary(root: &Path, device: &str, summary: &Summary) -> Result<bool> {
    let text = serde_json::to_string(summary).unwrap_or_default();
    replace(
        &root.join(format!("{}.json", shard::device_dir(device))),
        &text,
    )
}

/// The summary the device `device` (its ID) published in the catalog
/// folder `root`: `Ok(None)` when it has not arrived.
pub fn read_summary(root: &Path, device: &str) -> std::result::Result<Option<Summary>, String> {
    let path = root.join(format!("{}.json", shard::device_dir(device)));
    let Some(text) = read_text(&path)? else {
        return Ok(None);
    };
    let s: Summary = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    if s.format > CATALOG_FORMAT {
        return Err(format!("written by a newer version (format {})", s.format));
    }
    Ok(Some(s))
}

/// This device's choice for one listed device, from its own settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Local {
    pub scope: Scope,
    /// Lists the person chose to remove here when the scope shrank.
    pub remove: BTreeSet<String>,
    /// Not chosen yet: nothing of that device is taken.
    pub held: bool,
    /// The records only, no audio file ("Music: None").
    pub no_audio: bool,
    /// Collections left out here (by identity), whatever is given.
    pub refused: BTreeSet<String>,
    /// What the two devices share is known on both and is the same list, so
    /// a track it does not cover is really no longer shared. Off by
    /// default: nothing is let go on a guess (see `arrived`).
    pub settled: bool,
    /// Tracks whose audio file is on this device though their row does not
    /// have it yet (it just came): never let go.
    pub audio_here: BTreeSet<String>,
}

/// This device's choices, by the other devices' IDs.
pub type Takes = BTreeMap<String, Local>;

impl Summary {
    /// This summary with only the collections called one of `names` (any
    /// case, spaces around ignored): a device's stored summary is the
    /// picture of its last round, so a collection removed since is not
    /// listed.
    #[must_use]
    pub fn with_collections_in<S: AsRef<str>>(&self, names: &[S]) -> Self {
        let key = |n: &str| n.trim().to_lowercase();
        let wanted: BTreeSet<String> = names.iter().map(|n| key(n.as_ref())).collect();
        Self {
            collections: self
                .collections
                .iter()
                .filter(|c| wanted.contains(&key(&c.name)))
                .cloned()
                .collect(),
            ..self.clone()
        }
    }

    /// Several devices' summaries as one list (what a page that picks for
    /// every device at once shows): lists by key (a list synced between
    /// devices has the same key everywhere), collections by identity (by
    /// name, any case, only between collections without one); each count is
    /// the largest any device gave.
    pub fn merged<'a>(all: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut out = Self {
            format: CATALOG_FORMAT,
            ..Self::default()
        };
        for s in all {
            for l in &s.lists {
                match out.lists.iter_mut().find(|o| o.key == l.key) {
                    Some(o) => {
                        o.tracks = o.tracks.max(l.tracks);
                        o.bytes = o.bytes.max(l.bytes);
                    }
                    None => out.lists.push(l.clone()),
                }
            }
            for c in &s.collections {
                // By identity; only collections without one (an earlier
                // version's) by name.
                let same = |o: &&mut SummaryCollection| match (o.id.is_empty(), c.id.is_empty()) {
                    (false, false) => o.id == c.id,
                    (true, true) => o.name.trim().eq_ignore_ascii_case(c.name.trim()),
                    _ => false,
                };
                match out.collections.iter_mut().find(same) {
                    Some(o) => {
                        o.tracks = o.tracks.max(c.tracks);
                        o.bytes = o.bytes.max(c.bytes);
                    }
                    None => out.collections.push(c.clone()),
                }
            }
            out.tracks = out.tracks.max(s.tracks);
            out.bytes = out.bytes.max(s.bytes);
        }
        out
    }
}

/// What a reader takes of one device's records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    Whole,
    /// Some parts: these lists, and these tracks (the picked lists' tracks
    /// and the picked collections' members). History is left out.
    Parts {
        lists: BTreeSet<String>,
        tracks: BTreeSet<String>,
    },
}

impl Filter {
    /// Some parts with nothing picked (yet).
    pub fn nothing() -> Self {
        Self::Parts {
            lists: BTreeSet::new(),
            tracks: BTreeSet::new(),
        }
    }

    /// Whether a register of `kind` and `key` is taken: everything when
    /// whole; otherwise a list and its entries when the list is picked, a
    /// track when it is among the picked tracks, and no history.
    pub fn admits(&self, kind: Kind, key: &str) -> bool {
        let Self::Parts { lists, tracks } = self else {
            return true;
        };
        match kind {
            Kind::Node => lists.contains(key),
            Kind::Entry => key.split('/').next().is_some_and(|l| lists.contains(l)),
            Kind::Track => tracks.contains(key),
            Kind::Session | Kind::Play => false,
        }
    }

    /// What this filter takes that `before` did not: `None` for nothing,
    /// `Some(None)` for everything, `Some(Some(keys))` for those lists
    /// (empty when only tracks were added).
    pub fn grown_from(&self, before: &Self) -> Option<Option<BTreeSet<String>>> {
        match (before, self) {
            (Self::Whole, _) => None,
            (Self::Parts { .. }, Self::Whole) => Some(None),
            (
                Self::Parts {
                    lists: old,
                    tracks: old_tracks,
                },
                Self::Parts { lists, tracks },
            ) => {
                let more: BTreeSet<String> = lists.difference(old).cloned().collect();
                let more_tracks = !tracks.is_subset(old_tracks);
                (!more.is_empty() || more_tracks).then_some(Some(more))
            }
        }
    }
}

/// What this device's choice for one device comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// Everything of it.
    Whole,
    /// The picked parts, resolved against its catalog.
    Parts(Resolved),
    /// Some parts, but its catalog is not here (or unreadable): nothing
    /// until it is.
    Waiting(String),
}

/// Resolves `scope` against the catalog the device directory `dir`
/// published in the library folder `root`.
pub fn resolve(root: &Path, dir: &str, scope: &Scope) -> Taken {
    if scope.is_whole() {
        return Taken::Whole;
    }
    match read(root, dir) {
        Ok(Some(p)) => Taken::Parts(p.catalog.resolve(scope)),
        Ok(None) => Taken::Waiting("its list of playlists has not arrived yet".into()),
        Err(why) => Taken::Waiting(format!("its list of playlists cannot be read: {why}")),
    }
}

/// The catalog files under `root`, each read once.
struct Catalogs<'a> {
    root: &'a Path,
    read: BTreeMap<String, Option<Published>>,
}

impl<'a> Catalogs<'a> {
    fn new(root: &'a Path) -> Self {
        Self {
            root,
            read: BTreeMap::new(),
        }
    }

    /// What the device directory `dir` published; `None` when it is not
    /// here or cannot be read.
    fn of(&mut self, dir: &str) -> Option<&Published> {
        let root = self.root;
        self.read
            .entry(dir.to_owned())
            .or_insert_with(|| read(root, dir).ok().flatten())
            .as_ref()
    }

    fn said(&mut self, dir: &str) -> Said<'_> {
        self.of(dir).map_or(Said::NotHere, Published::said)
    }

    /// `takes` as each device's catalog has it: what it gives `own_dir`.
    fn agreed(&mut self, own_dir: &str, takes: &Takes) -> Takes {
        takes
            .iter()
            .map(|(id, l)| {
                let said = self.said(&shard::device_dir(id));
                (id.clone(), given::taken(said, own_dir, l))
            })
            .collect()
    }
}

/// What the device `own` takes of each listed one now: what each gives it,
/// or `takes` (this device's own choices) for one that does not say.
pub fn agreed(root: &Path, own: &str, takes: &Takes) -> Takes {
    Catalogs::new(root).agreed(&shard::device_dir(own), takes)
}

/// The kinds of settings taken from each device directory in `dirs`.
/// `before`: this device's switches, for the devices that do not say.
pub fn kinds_taken(
    root: &Path,
    own: &str,
    takes: &Takes,
    before: Switches,
    dirs: &[String],
) -> BTreeMap<String, Switches> {
    let own_dir = shard::device_dir(own);
    let mut catalogs = Catalogs::new(root);
    let listed: BTreeMap<String, Switches> = takes
        .iter()
        .map(|(id, l)| {
            let dir = shard::device_dir(id);
            let kinds = if l.held {
                Switches::NONE
            } else {
                given::kinds_from(catalogs.said(&dir), &own_dir, before)
            };
            (dir, kinds)
        })
        .collect();
    dirs.iter()
        .map(|dir| {
            let kinds = listed
                .get(dir)
                .copied()
                .unwrap_or_else(|| given::kinds_through(catalogs.said(dir), &listed, before));
            (dir.clone(), kinds)
        })
        .collect()
}

/// What this device publishes it takes from each device (`takes`: as
/// [`agreed`]).
pub fn takes_for(root: &Path, takes: &Takes) -> BTreeMap<String, Take> {
    takes
        .iter()
        .filter(|(_, l)| !l.held)
        .map(|(id, l)| {
            let dir = shard::device_dir(id);
            if l.no_audio {
                return (dir, Take::Tracks(BTreeSet::new()));
            }
            let take = match resolve(root, &dir, &l.scope) {
                Taken::Whole => Take::Whole,
                Taken::Parts(r) => Take::Tracks(r.tracks),
                Taken::Waiting(_) => Take::Tracks(BTreeSet::new()),
            };
            (dir, take)
        })
        .collect()
}

/// One other device's records, as this device takes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceScope {
    /// Its records directory name.
    pub device: String,
    pub filter: Filter,
    /// The collections that travel with the picked parts (`None`: none).
    pub collections: Option<BTreeMap<String, BTreeSet<String>>>,
    /// Lists to remove here (the person chose Remove when it shrank).
    pub remove: BTreeSet<String>,
    /// The lists, entries and tracks whose removal there is not followed
    /// here: this device's own, given to it.
    pub kept: Filter,
    /// Its version says what it gives, and which tracks left what is shared
    /// (`leaving`): a track deleted there is followed by that alone, its row
    /// here never goes with the one there.
    pub tells: bool,
    /// Not chosen yet: its records are not read at all. With a `problem`:
    /// only until its catalog is here.
    pub held: bool,
    /// Why the choice cannot be applied fully yet.
    pub problem: Option<String>,
}

/// Whether a register takes a track out of the library (and does not say
/// which other identity it has now).
fn bare_track_removal(r: &crate::record::Register) -> bool {
    r.kind == Kind::Track && r.value.get("moved_to").is_none()
}

impl SourceScope {
    fn whole(device: &str) -> Self {
        Self {
            device: device.to_owned(),
            filter: Filter::Whole,
            collections: None,
            remove: BTreeSet::new(),
            kept: Filter::nothing(),
            tells: false,
            held: false,
            problem: None,
        }
    }

    fn waiting(device: &str) -> Self {
        Self {
            held: true,
            problem: Some("its list of playlists has not arrived yet".into()),
            ..Self::whole(device)
        }
    }

    /// Whether a register is a removal this device does not follow.
    pub(crate) fn keeps(&self, r: &crate::record::Register) -> bool {
        r.group == crate::record::EXISTS
            && !crate::record::is_alive(&r.value)
            && (self.kept.admits(r.kind, &r.key) || self.tells && bare_track_removal(r))
    }

    /// Adds what comes back edited: the lists and tracks `own` gives this
    /// device and that are there too. `own_dir`: this device's directory.
    fn with_back(mut self, own_dir: &str, own: &Published, theirs: &Published) -> Self {
        let Filter::Parts { lists, tracks } = &mut self.filter else {
            return self;
        };
        let Some(given) = own.given_to(&self.device) else {
            return self;
        };
        let both = along_on_both(given, theirs.given_to(own_dir), &own.catalog);
        let given = own.catalog.resolve(&given.scope);
        let there = &theirs.catalog;
        let back_lists: BTreeSet<String> = given
            .lists
            .into_iter()
            .filter(|k| there.lists.contains_key(k) && !lists.contains(k))
            .collect();
        let back_tracks: BTreeSet<String> = given
            .tracks
            .into_iter()
            .filter(|k| there.tracks.contains(k) && !tracks.contains(k))
            .collect();
        lists.extend(back_lists.iter().cloned());
        tracks.extend(back_tracks.iter().cloned());
        self.kept = Filter::Parts {
            lists: back_lists.difference(&both).cloned().collect(),
            tracks: back_tracks,
        };
        self
    }
}

/// The playlists of `own` that come along with a collection both devices
/// give each other (`given` to the other one, `back` from it). The other one
/// no longer gives such a playlist once the last of the collection's tracks
/// is taken out of it there; that edit is followed here like any other.
fn along_on_both(given: &Given, back: Option<&Given>, own: &Catalog) -> BTreeSet<String> {
    let (Scope::Parts(given), Some(Scope::Parts(back))) = (&given.scope, back.map(|g| &g.scope))
    else {
        return BTreeSet::new();
    };
    let shared = given.collection_ids.intersection(&back.collection_ids);
    own.along(&crate::scope::Parts {
        collection_ids: shared.cloned().collect(),
        ..given.clone()
    })
}

/// How this device takes the records of each other device found under
/// `records_root`. `takes`: this device's choices (`None`: no choices, the
/// whole library of every device, as before scopes); they count for the
/// devices that do not say what they give. A device that is not listed here
/// (its records came through another one) is taken as widely as the listed
/// devices are (see [`relayed`]); held while none is chosen.
pub fn sources(records_root: &Path, takes: Option<&Takes>, own: &str) -> Vec<SourceScope> {
    let own_dir = shard::device_dir(own);
    let mut catalogs = Catalogs::new(records_root);
    let mine = catalogs.of(&own_dir).cloned().unwrap_or_default();
    let mut dirs: Vec<String> = fs::read_dir(records_root.join(RECORDS_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| *n != own_dir)
        .collect();
    dirs.sort();
    let Some(takes) = takes else {
        return dirs
            .iter()
            .map(|d| {
                let whole = SourceScope::whole(d);
                with_catalog_collections(whole, catalogs.of(d), &mine.catalog)
            })
            .collect();
    };
    let agreed = catalogs.agreed(&own_dir, takes);
    let listed: BTreeMap<String, SourceScope> = takes
        .iter()
        .map(|(id, before)| {
            let dir = shard::device_dir(id);
            let now = &agreed[id];
            let s = if now.held && !before.held {
                SourceScope::waiting(&dir)
            } else {
                listed_source(&dir, now, catalogs.of(&dir))
            };
            (dir, s)
        })
        .collect();
    dirs.into_iter()
        .map(|dir| {
            let source = match listed.get(&dir) {
                Some(s) => s.clone(),
                None => relayed(&dir, &listed, &mut catalogs),
            };
            let theirs = catalogs.of(&dir);
            let source = SourceScope {
                tells: theirs.is_some_and(|t| t.gives.is_some()),
                ..with_catalog_collections(source, theirs, &mine.catalog)
            };
            match theirs.filter(|t| t.gives.is_some() && listed.contains_key(&dir)) {
                Some(theirs) if !source.held => source.with_back(&own_dir, &mine, theirs),
                _ => source,
            }
        })
        .collect()
}

/// How the records of the device directory `dir`, which is not listed here,
/// are taken. From an earlier version: whole when a listed device is taken
/// whole, else the lists picked from them. A device that says what it gives
/// is taken whole only through one it gives everything to and that gives
/// everything on; else its edits come for what the listed devices give, and
/// nothing it removes is removed here.
fn relayed(
    dir: &str,
    listed: &BTreeMap<String, SourceScope>,
    catalogs: &mut Catalogs<'_>,
) -> SourceScope {
    let chosen: Vec<&SourceScope> = listed.values().filter(|s| !s.held).collect();
    let whole = SourceScope::whole(dir);
    if chosen.is_empty() {
        return SourceScope {
            held: true,
            ..whole
        };
    }
    let is_whole = |s: &&&SourceScope| s.filter == Filter::Whole;
    let gives = catalogs.of(dir).map(|p| p.gives.clone());
    match gives {
        None => {
            let says =
                |s: &SourceScope, c: &mut Catalogs<'_>| matches!(c.said(&s.device), Said::Told(_));
            if chosen.iter().any(|s| says(s, catalogs)) {
                return SourceScope::waiting(dir);
            }
        }
        Some(Some(gives)) => {
            let all = |s: &&SourceScope| gives.get(&s.device).is_some_and(|g| g.scope.is_whole());
            if chosen.iter().filter(is_whole).any(all) {
                return whole;
            }
            return SourceScope {
                filter: union(&chosen, |s| {
                    let held = catalogs.of(&s.device).map(|p| &p.catalog);
                    held.map_or_else(Default::default, |c| {
                        (c.lists.keys().cloned().collect(), c.tracks.clone())
                    })
                }),
                kept: Filter::Whole,
                ..whole
            };
        }
        Some(None) => {}
    }
    if chosen.iter().any(|s| is_whole(&s)) {
        return whole;
    }
    SourceScope {
        filter: union(&chosen, |_| Default::default()),
        ..whole
    }
}

/// The lists and tracks of every one of `sources`; `whole`: those of one
/// that is taken whole.
fn union(
    sources: &[&SourceScope],
    mut whole: impl FnMut(&SourceScope) -> (BTreeSet<String>, BTreeSet<String>),
) -> Filter {
    let (mut lists, mut tracks) = (BTreeSet::new(), BTreeSet::new());
    for s in sources {
        let (l, t) = match &s.filter {
            Filter::Whole => whole(s),
            Filter::Parts { lists, tracks } => (lists.clone(), tracks.clone()),
        };
        lists.extend(l);
        tracks.extend(t);
    }
    Filter::Parts { lists, tracks }
}

/// Adds the collections the device published, for the tracks taken from
/// it, to what its choice resolved: whatever the scope, a track arrives in
/// its source collection (members left out of the scope's tracks are not
/// listed). A track that is in a collection of this device's own (`mine`)
/// stays there: filed under the other device's too, it would leave this
/// one's, and the two would take it from each other round after round.
/// Without a readable catalog the collections stay as they were (`None`:
/// the ones already kept are not touched).
fn with_catalog_collections(
    mut source: SourceScope,
    published: Option<&Published>,
    mine: &Catalog,
) -> SourceScope {
    if source.held || source.problem.is_some() {
        return source;
    }
    let Some(published) = published else {
        return source;
    };
    let own: BTreeSet<&String> = mine.collections.values().flatten().collect();
    let mut all = source.collections.take().unwrap_or_default();
    for (name, members) in &published.catalog.collections {
        if all.contains_key(name) {
            continue;
        }
        let taken: BTreeSet<String> = match &source.filter {
            Filter::Whole => members.clone(),
            Filter::Parts { tracks, .. } => members.intersection(tracks).cloned().collect(),
        };
        all.insert(name.clone(), taken);
    }
    for members in all.values_mut() {
        members.retain(|t| !own.contains(t));
    }
    all.retain(|_, members| !members.is_empty());
    source.collections = Some(all);
    source
}

fn listed_source(dir: &str, l: &Local, published: Option<&Published>) -> SourceScope {
    let whole = SourceScope::whole(dir);
    if l.held {
        return SourceScope {
            held: true,
            ..whole
        };
    }
    if l.scope.is_whole() {
        return whole;
    }
    let Some(published) = published else {
        return SourceScope {
            filter: Filter::nothing(),
            collections: Some(BTreeMap::new()),
            problem: Some("its list of playlists has not arrived, or cannot be read".into()),
            ..whole
        };
    };
    let r = published.catalog.resolve(&l.scope);
    SourceScope {
        remove: l.remove.difference(&r.lists).cloned().collect(),
        filter: Filter::Parts {
            lists: r.lists,
            tracks: r.tracks,
        },
        collections: Some(r.collections),
        ..whole
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scope::{CatalogList, Parts};

    #[test]
    fn a_stored_summary_lists_only_the_collections_that_still_exist() {
        let one = |name: &str| SummaryCollection {
            name: name.to_owned(),
            tracks: 3,
            bytes: 9,
            ..SummaryCollection::default()
        };
        let stored = Summary {
            collections: vec![one("MP3"), one("Gig")],
            tracks: 6,
            ..Summary::default()
        };
        let now = stored.with_collections_in(&[" gig "]);
        let names: Vec<&str> = now.collections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Gig"]);
        assert_eq!(now.tracks, 6, "the rest is kept");
        let none: &[&str] = &[];
        assert_eq!(stored.with_collections_in(none).collections.len(), 0);
    }

    fn catalog() -> Catalog {
        let list = |key: &str, tracks: &[&str]| CatalogList {
            key: key.to_owned(),
            name: key.to_uppercase(),
            tracks: tracks.iter().map(|s| (*s).to_owned()).collect(),
            ..CatalogList::default()
        };
        Catalog {
            lists: [list("p1", &["u1"]), list("p2", &["u2"])]
                .into_iter()
                .map(|l| (l.key.clone(), l))
                .collect(),
            collections: [("Home".to_owned(), ["u2".to_owned()].into())].into(),
            tracks: ["u1", "u2", "u3"].iter().map(|s| (*s).to_owned()).collect(),
            ..Catalog::default()
        }
    }

    fn parts(lists: &[&str]) -> Scope {
        Scope::Parts(Parts {
            playlists: lists.iter().map(|s| (*s).to_owned()).collect(),
            ..Parts::default()
        })
    }

    fn records(root: &Path, dirs: &[&str]) {
        for d in dirs {
            fs::create_dir_all(root.join(RECORDS_DIR).join(d)).expect("dir");
        }
    }

    #[test]
    fn a_catalog_round_trips_and_is_written_only_when_it_changes() {
        let dir = tempfile::tempdir().expect("dir");
        let p = Published {
            catalog: catalog(),
            takes: [
                ("BBB".to_owned(), Take::Whole),
                ("CCC".to_owned(), Take::Tracks(["u1".to_owned()].into())),
            ]
            .into(),
            gives: None,
        };
        assert!(write(dir.path(), "AAA", &p).expect("write"));
        assert!(!write(dir.path(), "AAA", &p).expect("again"), "unchanged");
        let back = read(dir.path(), "AAA").expect("read").expect("there");
        assert_eq!(back.takes, p.takes);
        assert_eq!(back.catalog.lists["p1"].name, "P1");
        assert_eq!(back.catalog.tracks.len(), 3);
        assert_eq!(back.take_of("BBB"), Take::Whole);
        assert_eq!(
            back.take_of("DDD"),
            Take::Tracks(BTreeSet::new()),
            "a device it says nothing about is offered nothing"
        );
        assert_eq!(read(dir.path(), "ZZZ"), Ok(None), "not arrived");
    }

    #[test]
    fn an_unknown_or_damaged_catalog_is_an_error_and_an_odd_take_is_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        fs::create_dir_all(file_of(dir.path(), "AAA").parent().expect("dir")).expect("dir");
        for text in [
            r#"{"fades_sync_catalog":9}"#,
            "not json",
            r#"{"catalog":{}}"#,
        ] {
            fs::write(file_of(dir.path(), "AAA"), text).expect("write");
            assert!(read(dir.path(), "AAA").is_err(), "{text}");
        }
        fs::write(
            file_of(dir.path(), "AAA"),
            r#"{"fades_sync_catalog":1,"takes":{"BBB":{"kind":"later"},"CCC":{"kind":"tracks","tracks":5}}}"#,
        )
        .expect("write");
        let p = read(dir.path(), "AAA").expect("read").expect("there");
        assert_eq!(p.take_of("BBB"), Take::Tracks(BTreeSet::new()));
        assert_eq!(p.take_of("CCC"), Take::Tracks(BTreeSet::new()));
    }

    fn filter(lists: &[&str], tracks: &[&str]) -> Filter {
        Filter::Parts {
            lists: lists.iter().map(|s| (*s).to_owned()).collect(),
            tracks: tracks.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn some_parts_take_the_picked_lists_and_tracks_and_no_history() {
        let f = filter(&["p1"], &["u1"]);
        assert!(f.admits(Kind::Track, "u1") && !f.admits(Kind::Track, "u2"));
        assert!(!f.admits(Kind::Session, "s") && !f.admits(Kind::Play, "s\u{1f}x"));
        assert!(f.admits(Kind::Node, "p1") && !f.admits(Kind::Node, "p2"));
        assert!(f.admits(Kind::Entry, "p1/u:u1/0") && !f.admits(Kind::Entry, "p2/u:u1/0"));
        assert!(Filter::Whole.admits(Kind::Node, "anything"));
        assert!(Filter::Whole.admits(Kind::Session, "s"));
    }

    #[test]
    fn growth_is_what_the_new_filter_takes_that_the_old_did_not() {
        let one = filter(&["p1"], &["u1"]);
        let two = filter(&["p1", "p2"], &["u1", "u2"]);
        assert_eq!(two.grown_from(&one), Some(Some(["p2".to_owned()].into())));
        assert_eq!(one.grown_from(&two), None, "smaller");
        assert_eq!(
            filter(&["p1"], &["u1", "u9"]).grown_from(&one),
            Some(Some(BTreeSet::new())),
            "a list that gained a track is read again"
        );
        assert_eq!(Filter::Whole.grown_from(&one), Some(None));
        assert_eq!(one.grown_from(&Filter::Whole), None);
    }

    #[test]
    fn the_receiver_applies_its_own_choice_and_holds_an_unchosen_device() {
        let dir = tempfile::tempdir().expect("dir");
        let records_root = dir.path().to_path_buf();
        records(&records_root, &["AAA", "BBB", "CCC", "RELAYED", "ME"]);
        let takes: Takes = [
            (
                "AAA".to_owned(),
                Local {
                    scope: parts(&["p1"]),
                    remove: ["p2".to_owned(), "p1".to_owned()].into(),
                    ..Local::default()
                },
            ),
            (
                "BBB".to_owned(),
                Local {
                    held: true,
                    ..Local::default()
                },
            ),
            ("CCC".to_owned(), Local::default()),
        ]
        .into();
        // Without their catalogs: nothing is read yet, and said.
        let s = sources(&records_root, Some(&takes), "ME");
        assert_eq!(s.len(), 4, "own records are not a source");
        assert!(s[0].held && s[0].problem.is_some());
        assert!(s[2].held && s[2].problem.is_some());
        let earlier = Published {
            catalog: catalog(),
            ..Published::default()
        };
        for dev in ["AAA", "CCC", "RELAYED"] {
            write(&records_root, dev, &earlier).expect("catalog");
        }
        let s = sources(&records_root, Some(&takes), "ME");
        assert_eq!(s[0].filter, filter(&["p1"], &["u1"]));
        assert_eq!(s[0].remove, ["p2".to_owned()].into(), "a held list stays");
        assert!(s[1].held, "BBB not chosen: nothing of it is read");
        assert_eq!(s[2].filter, Filter::Whole, "CCC taken whole");
        assert_eq!(s[3].filter, Filter::Whole, "relayed: as wide as CCC");
        let audio = takes_for(&records_root, &takes);
        assert_eq!(audio["AAA"], Take::Tracks(["u1".to_owned()].into()));
        assert_eq!(audio["CCC"], Take::Whole);
        assert!(!audio.contains_key("BBB"), "nothing published for BBB");
        // Music: None: the records as chosen, no audio file.
        let mut silent = takes.clone();
        for l in silent.values_mut() {
            l.no_audio = true;
        }
        let audio = takes_for(&records_root, &silent);
        assert_eq!(audio["CCC"], Take::Tracks(BTreeSet::new()));
        assert_eq!(
            sources(&records_root, Some(&silent), "ME")[2].filter,
            Filter::Whole
        );
        // Nobody chosen: records that came through are held too.
        let only_held: Takes = [(
            "BBB".to_owned(),
            Local {
                held: true,
                ..Local::default()
            },
        )]
        .into();
        let s = sources(&records_root, Some(&only_held), "ME");
        assert!(s.iter().all(|s| s.held));
        // No choices at all (headless): every device whole, as before.
        let s = sources(&records_root, None, "ME");
        assert!(s.iter().all(|s| s.filter == Filter::Whole && !s.held));
    }

    #[test]
    fn summaries_merge_by_list_key_and_collection_name() {
        let sizes: BTreeMap<String, u64> = [("u1".to_owned(), 10), ("u2".to_owned(), 20)].into();
        let a = Summary::of(&catalog(), &sizes);
        let mut b = a.clone();
        b.lists.push(SummaryList {
            key: "p9".to_owned(),
            name: "Only on B".to_owned(),
            tracks: 7,
            ..SummaryList::default()
        });
        b.collections[0].name = " home ".to_owned();
        b.collections[0].tracks = 5;
        let m = Summary::merged([&a, &b]);
        assert_eq!(m.lists.len(), 3);
        assert_eq!(m.collections.len(), 1, "same name, any case");
        assert_eq!(m.collections[0].tracks, 5);
        assert_eq!(m.tracks, 3);
    }

    fn with_ids(mut c: Catalog) -> Catalog {
        c.collection_info = vec![crate::scope::CollectionInfo {
            id: "id-home".to_owned(),
            name: "Home".to_owned(),
            named: 7,
            to: vec!["BBB".to_owned()],
        }];
        c
    }

    #[test]
    fn collections_with_an_identity_merge_by_it_never_by_name() {
        let sizes: BTreeMap<String, u64> = [("u2".to_owned(), 20)].into();
        let a = Summary::of(&with_ids(catalog()), &sizes);
        assert_eq!(
            (a.collections[0].id.as_str(), a.collections[0].named),
            ("id-home", 7)
        );
        assert_eq!(a.collections[0].to, ["BBB"]);
        let mut b = a.clone();
        b.collections[0].name = "Renamed".to_owned();
        assert_eq!(Summary::merged([&a, &b]).collections.len(), 1, "same id");
        let mut c = a.clone();
        c.collections[0].id = "other".to_owned();
        assert_eq!(Summary::merged([&a, &c]).collections.len(), 2, "same name");
        let old = Summary::of(&catalog(), &sizes);
        assert_eq!(
            Summary::merged([&a, &old]).collections.len(),
            2,
            "one without identity is never taken for one with"
        );
    }

    #[test]
    fn identities_travel_beside_the_names_and_a_bad_entry_is_passed_over() {
        let dir = tempfile::tempdir().expect("dir");
        let published = Published {
            catalog: with_ids(catalog()),
            ..Published::default()
        };
        write(dir.path(), "AAA", &published).expect("write");
        let back = read(dir.path(), &shard::device_dir("AAA"))
            .expect("read")
            .expect("there");
        assert_eq!(back, published);
        assert_eq!(back.catalog.collection_ids_of("u2")[0].id, "id-home");
        assert_eq!(
            back.catalog.members_of_id("id-home"),
            Some(&["u2".to_owned()].into())
        );
        let text = br#"{"fades_sync_catalog": 1, "catalog": {"collections": {"Home": ["u2"]},
            "collection_info": [{"id": "", "name": "Home"}, 5, {"id": "x", "name": "Home"}]}}"#;
        let odd = Published::from_text(text).expect("reads");
        assert_eq!(odd.catalog.collection_info.len(), 1);
        assert_eq!(odd.catalog.collection_info[0].id, "x");
        let scope = Scope::Parts(Parts {
            collection_ids: ["x".to_owned(), "gone".to_owned()].into(),
            ..Parts::default()
        });
        let r = odd.catalog.resolve(&scope);
        assert_eq!(r.tracks, ["u2".to_owned()].into());
        assert!(r.missing.contains("gone"));
        assert_eq!(Scope::from_value(&scope.to_value()), scope);
    }
}
