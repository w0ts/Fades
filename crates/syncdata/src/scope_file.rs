//! What each device takes from the others: chosen on the device that takes
//! it (the receiver) and applied there.
//!
//! Record files go to every device the library folder is shared with; a
//! device's choice for another one ([`Local`], from its own settings) is
//! applied by itself when it imports that device's records ([`sources`]):
//! track records and history always pass, lists and their entries only
//! when the choice holds them. A device that is listed but whose choice is
//! not made yet is held: nothing of its records is read.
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
//!   with their tracks, its collections with their members, and what it
//!   takes from each other device ([`Take`]), so a device offers the audio
//!   files of what is taken and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Result, io};
use crate::record::Kind;
use crate::scope::{Catalog, Resolved, Scope};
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
}

impl Published {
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
        serde_json::json!({
            "fades_sync_catalog": CATALOG_FORMAT,
            "catalog": self.catalog,
            "takes": takes,
        })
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
        Ok(Self { catalog, takes })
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
pub(crate) fn replace(path: &Path, text: &str) -> Result<bool> {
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
}

/// One collection of a summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SummaryCollection {
    pub name: String,
    pub tracks: usize,
    pub bytes: u64,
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
                (!own.is_empty()).then(|| SummaryCollection {
                    name: name.clone(),
                    tracks: own.len(),
                    bytes: bytes(&own),
                })
            })
            .collect();
        Self {
            format: CATALOG_FORMAT,
            lists,
            collections,
            tracks: catalog.tracks.len(),
            bytes: bytes(&catalog.tracks),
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
    /// devices has the same key everywhere), collections by name (any
    /// case); each count is the largest any device gave.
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
                let same =
                    |o: &&mut SummaryCollection| o.name.trim().eq_ignore_ascii_case(c.name.trim());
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

/// What this device publishes it takes from each device it chose for.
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
    /// Not chosen yet: its records are not read at all.
    pub held: bool,
    /// Why the choice cannot be applied fully yet.
    pub problem: Option<String>,
}

impl SourceScope {
    fn whole(device: &str) -> Self {
        Self {
            device: device.to_owned(),
            filter: Filter::Whole,
            collections: None,
            remove: BTreeSet::new(),
            held: false,
            problem: None,
        }
    }
}

/// How this device takes the records of each other device found under
/// `records_root`. `takes`: this device's choices (`None`: no choices, the
/// whole library of every device, as before scopes). A device that is not
/// listed here (its records came through another one) is taken as widely
/// as the listed devices are: whole when one is taken whole, else the
/// lists picked from them; held while none is chosen.
pub fn sources(records_root: &Path, takes: Option<&Takes>, own: &str) -> Vec<SourceScope> {
    let own_dir = shard::device_dir(own);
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
            .map(|d| with_catalog_collections(records_root, SourceScope::whole(d)))
            .collect();
    };
    let listed: BTreeMap<String, SourceScope> = takes
        .iter()
        .map(|(id, l)| {
            let dir = shard::device_dir(id);
            let s = listed_source(records_root, &dir, l);
            (dir, s)
        })
        .collect();
    let chosen: Vec<&SourceScope> = listed.values().filter(|s| !s.held).collect();
    let relayed = if chosen.is_empty() {
        None
    } else if chosen.iter().any(|s| s.filter == Filter::Whole) {
        Some(Filter::Whole)
    } else {
        let (mut lists, mut tracks) = (BTreeSet::new(), BTreeSet::new());
        for s in &chosen {
            if let Filter::Parts {
                lists: l,
                tracks: t,
            } = &s.filter
            {
                lists.extend(l.iter().cloned());
                tracks.extend(t.iter().cloned());
            }
        }
        Some(Filter::Parts { lists, tracks })
    };
    dirs.into_iter()
        .map(|dir| match (listed.get(&dir), &relayed) {
            (Some(s), _) => s.clone(),
            (None, Some(filter)) => SourceScope {
                filter: filter.clone(),
                ..SourceScope::whole(&dir)
            },
            (None, None) => SourceScope {
                held: true,
                ..SourceScope::whole(&dir)
            },
        })
        .map(|s| with_catalog_collections(records_root, s))
        .collect()
}

/// Adds the collections the device published, for the tracks taken from
/// it, to what its choice resolved: whatever the scope, a track arrives in
/// its source collection (members left out of the scope's tracks are not
/// listed). Without a readable catalog the collections stay as they were
/// (`None`: the ones already kept are not touched).
fn with_catalog_collections(root: &Path, mut source: SourceScope) -> SourceScope {
    if source.held || source.problem.is_some() {
        return source;
    }
    let Ok(Some(published)) = read(root, &source.device) else {
        return source;
    };
    let mut all = source.collections.take().unwrap_or_default();
    for (name, members) in published.catalog.collections {
        if all.contains_key(&name) {
            continue;
        }
        let taken: BTreeSet<String> = match &source.filter {
            Filter::Whole => members,
            Filter::Parts { tracks, .. } => members.intersection(tracks).cloned().collect(),
        };
        if !taken.is_empty() {
            all.insert(name, taken);
        }
    }
    source.collections = Some(all);
    source
}

fn listed_source(root: &Path, dir: &str, l: &Local) -> SourceScope {
    if l.held {
        return SourceScope {
            held: true,
            ..SourceScope::whole(dir)
        };
    }
    match resolve(root, dir, &l.scope) {
        Taken::Whole => SourceScope::whole(dir),
        Taken::Parts(r) => SourceScope {
            remove: l.remove.difference(&r.lists).cloned().collect(),
            filter: Filter::Parts {
                lists: r.lists,
                tracks: r.tracks,
            },
            collections: Some(r.collections),
            ..SourceScope::whole(dir)
        },
        Taken::Waiting(why) => SourceScope {
            filter: Filter::nothing(),
            collections: Some(BTreeMap::new()),
            problem: Some(why),
            ..SourceScope::whole(dir)
        },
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
                    held: false,
                    no_audio: false,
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
        // Without A's catalog: nothing from A, and said.
        let s = sources(&records_root, Some(&takes), "ME");
        assert_eq!(s.len(), 4, "own records are not a source");
        assert_eq!(s[0].filter, Filter::nothing());
        assert!(s[0].problem.is_some());
        write(
            &records_root,
            "AAA",
            &Published {
                catalog: catalog(),
                ..Published::default()
            },
        )
        .expect("catalog");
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
}
