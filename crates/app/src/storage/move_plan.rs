//! What would move into the root: which folders are Fades' own, where each
//! of their files would go, and how many there are. Pure: the files, the
//! library's rows and what the disk says are handed in, and nothing is
//! moved. A folder a person added, or chose for something, is never one of
//! Fades' own; it is named as staying.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fades_library::received::Target;
use fades_library::received::rules::sender_folder;

use super::layout::{Layout, Receiver, TrackTags, path_key, settle};
use crate::collections::{Collection, Collections};
use crate::prefs::Settings;
use crate::received::destination::default_folder;

/// Where earlier versions kept what Fades Sync brought, in the imports
/// folder: `<sender>/<track>/<file>`.
const SYNC_FOLDER: &str = "Fades Sync";
/// Before the name of whoever sent them, the folders of shared files there.
const SHARE_PREFIX: &str = "Received from ";

/// The places Fades writes to when the person chose nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Places {
    /// The folders that hold Fades' own folders: the default root, the
    /// default music folder and the one of the app's earlier name.
    pub homes: Vec<PathBuf>,
    /// The folder of what was brought in.
    pub imports: PathBuf,
    /// Everything in `imports` is Fades' own copy. Elsewhere only what
    /// Fades named: the folder may be the person's.
    pub imports_are_copies: bool,
}

/// What a folder of Fades' own holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Own {
    Recordings,
    Sets,
    Samples,
    SampleSets,
    Stems,
    /// A folder copied in under this name.
    Imported(String),
    /// The music of the collection with this name.
    Collection(String),
    /// Music sent by this person, or in a folder per sender.
    Received(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
    pub folder: PathBuf,
    pub own: Own,
}

/// The folders of Fades' own, and those that stay.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sources {
    pub own: Vec<Source>,
    /// The folders the person added or chose: never touched.
    pub stays: Vec<PathBuf>,
}

/// Sorts the folders the settings know. `brought` are the names of the
/// folders inside `places.imports`.
pub(crate) fn sources(places: &Places, settings: &Settings, brought: &[String]) -> Sources {
    let mut out = Sources::default();
    let homes = places.homes.iter().chain(&settings.storage_root);
    for home in homes {
        out.shelves(&Layout::new(home.clone()));
        out.add(home.join("Recordings").join("Sets"), Own::Sets);
        for c in settings.collections.list() {
            let folder = default_folder(home, &c.name);
            if c.folders.contains(&folder) || c.receive.as_ref() == Some(&folder) {
                out.add(folder, Own::Collection(c.name.clone()));
            }
        }
    }
    for name in brought {
        let folder = places.imports.join(name);
        if name == SYNC_FOLDER {
            out.add(folder, Own::Received(None));
        } else if let Some(sender) = name.strip_prefix(SHARE_PREFIX) {
            out.add(folder, Own::Received(Some(sender.to_owned())));
        } else if places.imports_are_copies {
            out.add(folder, Own::Imported(name.clone()));
        }
    }
    let chosen = [
        &settings.recordings_dir,
        &settings.samples_dir,
        &settings.sets_dir,
        &settings.stems_dir,
    ];
    let folders = settings.collections.all_folders();
    for folder in chosen.into_iter().chain(&folders) {
        if out.of(folder).is_none() && !out.stays.contains(folder) {
            out.stays.push(folder.clone());
        }
    }
    out
}

impl Sources {
    /// The folders of `home` that are Fades' own whatever is in them.
    fn shelves(&mut self, home: &Layout) {
        self.add(home.recordings(), Own::Recordings);
        self.add(home.sets(), Own::Sets);
        self.add(home.samples(), Own::Samples);
        self.add(home.sample_sets(), Own::SampleSets);
        self.add(home.stems(), Own::Stems);
        self.add(home.received(), Own::Received(None));
    }

    fn add(&mut self, folder: PathBuf, own: Own) {
        if !self.own.iter().any(|s| s.folder == folder) {
            self.own.push(Source { folder, own });
        }
    }

    /// The innermost folder of Fades' own that holds `path`.
    fn of(&self, path: &Path) -> Option<&Source> {
        self.own
            .iter()
            .filter(|s| path.starts_with(&s.folder))
            .max_by_key(|s| s.folder.components().count())
    }
}

/// A file found in a folder of Fades' own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub path: PathBuf,
    pub bytes: u64,
}

/// What the library says about the track of a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub tags: TrackTags,
    /// Who sent it, when someone did.
    pub sender: Option<String>,
}

/// What the plan is made from.
pub(crate) struct World<'a> {
    pub found: &'a [Found],
    /// The library's tracks in the folders of Fades' own, by path.
    pub rows: &'a BTreeMap<PathBuf, Row>,
    /// The files the decks have loaded.
    pub loaded: &'a BTreeSet<PathBuf>,
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// Whether two files hold the same bytes.
    pub same: &'a dyn Fn(&Path, &Path) -> bool,
    /// Whether the file is on another disk than the root.
    pub elsewhere: &'a dyn Fn(&Path) -> bool,
}

/// What a file is, for the counts shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    Music,
    Received,
    Imported,
    Recordings,
    Sets,
    Samples,
    Stems,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
    pub bytes: u64,
    pub group: Group,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Count {
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub moves: Vec<Move>,
    /// How many of them get a number behind their name.
    pub numbered: usize,
    /// The same file is at its new place already: (the copy, the one there).
    pub already: Vec<(PathBuf, PathBuf)>,
    /// Loaded on a deck: they go at the next start.
    pub loaded: Vec<PathBuf>,
    /// In the library, but their file was not found.
    pub missing: Vec<PathBuf>,
    /// The folders that stay where they are.
    pub stays: Vec<PathBuf>,
    /// The bytes that go to another disk, which needs the room for them.
    pub copied: u64,
}

impl Plan {
    /// The files and bytes of each group that has any.
    pub fn groups(&self) -> BTreeMap<Group, Count> {
        let mut out: BTreeMap<Group, Count> = BTreeMap::new();
        for m in &self.moves {
            let count = out.entry(m.group).or_default();
            count.files += 1;
            count.bytes += m.bytes;
        }
        out
    }

    pub fn total(&self) -> Count {
        Count {
            files: self.moves.len(),
            bytes: self.moves.iter().map(|m| m.bytes).sum(),
        }
    }

    /// The bytes missing on the root's disk, with `free` bytes there.
    pub fn short_of(&self, free: Option<u64>) -> Option<u64> {
        free.and_then(|free| self.copied.checked_sub(free))
            .filter(|short| *short > 0)
    }
}

/// Where every file of `sources` would go in `layout`.
pub(crate) fn plan(
    sources: &Sources,
    collections: &Collections,
    layout: &Layout,
    world: &World<'_>,
) -> Plan {
    let mut planner = Planner {
        sources,
        collections,
        layout,
        world,
        taken: BTreeMap::new(),
        out: Plan {
            stays: sources.stays.clone(),
            ..Plan::default()
        },
    };
    let (tracks, mut sides) = with_side_files(world.found);
    for file in tracks {
        // Two files of one name (a.mp3, a.wav): the first takes them along.
        let beside = sides.remove(&beside_key(&file.path)).unwrap_or_default();
        planner.add(file, &beside);
    }
    let found: BTreeSet<&Path> = world.found.iter().map(|f| f.path.as_path()).collect();
    planner.out.missing = world
        .rows
        .keys()
        .filter(|p| !found.contains(p.as_path()))
        .cloned()
        .collect();
    planner.out
}

/// Whether `path` is a file Fades keeps beside a track: its stems, its
/// library data.
fn is_side_file(path: &Path) -> bool {
    fades_formats::bstem::is_own_stem_file(path)
        || path.extension().is_some_and(|e| {
            fades_library::library_file::EXTENSIONS
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        })
}

fn beside_key(path: &Path) -> PathBuf {
    path.with_extension("")
}

/// The files apart from those kept beside one of them, and those, by the
/// path of their track without its extension. A side file without its
/// track is a file like any other.
fn with_side_files(found: &[Found]) -> (Vec<&Found>, BTreeMap<PathBuf, Vec<&Found>>) {
    let tracks: BTreeSet<PathBuf> = found
        .iter()
        .filter(|f| !is_side_file(&f.path))
        .map(|f| beside_key(&f.path))
        .collect();
    let mut sides: BTreeMap<PathBuf, Vec<&Found>> = BTreeMap::new();
    let mut own = Vec::new();
    for f in found {
        let key = beside_key(&f.path);
        if is_side_file(&f.path) && tracks.contains(&key) {
            sides.entry(key).or_default().push(f);
        } else {
            own.push(f);
        }
    }
    (own, sides)
}

struct Planner<'a> {
    sources: &'a Sources,
    collections: &'a Collections,
    layout: &'a Layout,
    world: &'a World<'a>,
    /// The places given so far, each with the file that goes there.
    taken: BTreeMap<String, PathBuf>,
    out: Plan,
}

impl Planner<'_> {
    fn add(&mut self, file: &Found, sides: &[&Found]) {
        let Some(source) = self.sources.of(&file.path) else {
            return;
        };
        if file.path.starts_with(self.layout.staging()) {
            return;
        }
        if self.world.loaded.contains(&file.path) {
            self.out.loaded.push(file.path.clone());
            return;
        }
        let (wanted, group) = self.wanted(file, source);
        let to = match self.settled(&file.path, &wanted) {
            Target::Place(to) => to,
            Target::Already(there) => {
                self.out.already.push((file.path.clone(), there));
                return;
            }
        };
        self.out.numbered += usize::from(to != wanted && path_key(&to) != path_key(&file.path));
        for side in sides {
            let ext = side.path.extension().unwrap_or_default();
            self.give(side, to.with_extension(ext), group);
        }
        self.give(file, to, group);
    }

    /// Notes that `file` goes to `to`; one there already does not move.
    fn give(&mut self, file: &Found, to: PathBuf, group: Group) {
        self.taken.insert(path_key(&to), file.path.clone());
        if path_key(&to) == path_key(&file.path) {
            return;
        }
        if (self.world.elsewhere)(&file.path) {
            self.out.copied += file.bytes;
        }
        self.out.moves.push(Move {
            from: file.path.clone(),
            to,
            bytes: file.bytes,
            group,
        });
    }

    /// `wanted`, or a free name beside it. A file's own path is free for it.
    fn settled(&self, from: &Path, wanted: &Path) -> Target {
        let own = path_key(from);
        let given = |p: &Path| self.taken.get(&path_key(p));
        let taken = |p: &Path| given(p).is_some() || (path_key(p) != own && (self.world.exists)(p));
        let same = |p: &Path| (self.world.same)(from, given(p).map_or(p, PathBuf::as_path));
        settle(wanted, taken, same)
    }

    /// Where `file` goes when its name is free there, and what it counts as.
    fn wanted(&self, file: &Found, source: &Source) -> (PathBuf, Group) {
        let inside = file.path.strip_prefix(&source.folder).unwrap_or(&file.path);
        let (folder, group) = match &source.own {
            Own::Recordings => (self.layout.recordings(), Group::Recordings),
            Own::Sets => (self.layout.sets(), Group::Sets),
            Own::Samples => (self.layout.samples(), Group::Samples),
            Own::SampleSets => (self.layout.sample_sets(), Group::Samples),
            Own::Stems => (self.layout.stems(), Group::Stems),
            Own::Imported(name) => (self.layout.imported().join(name), Group::Imported),
            Own::Collection(name) => {
                let folder = self.layout.collection(name);
                return (self.filed(file, &folder, inside), Group::Music);
            }
            Own::Received(sender) => return self.received(file, sender.as_deref(), inside),
        };
        (folder.join(inside), group)
    }

    /// A track of the library goes under its artist and album; any other
    /// file keeps its place in the folder.
    fn filed(&self, file: &Found, folder: &Path, inside: &Path) -> PathBuf {
        self.world.rows.get(&file.path).map_or_else(
            || folder.join(inside),
            |row| self.layout.track_in(folder, &row.tags, ext(&file.path)),
        )
    }

    /// Music received before: into the collection that lists its folder,
    /// else into its sender's.
    fn received(&self, file: &Found, sender: Option<&str>, inside: &Path) -> (PathBuf, Group) {
        let row = self.world.rows.get(&file.path);
        let (first, rest) = split_first(inside);
        let (named, inside) = sender.map_or((first.as_str(), rest), |s| (s, inside));
        let person = row.and_then(|r| r.sender.as_deref()).unwrap_or(named);
        let person = sender_folder(person, "", |_| false);
        let holder = self.holder(&file.path);
        let (to, group) = match &holder {
            Some(c) => (Receiver::Collection(c), Group::Music),
            None => (
                Receiver::Person {
                    sender_folder: &person,
                },
                Group::Received,
            ),
        };
        let path = row.map_or_else(
            || self.layout.receives_in(to).join(inside),
            |row| self.layout.received_target(to, &row.tags, ext(&file.path)),
        );
        (path, group)
    }

    /// The collection that has `path` in one of its folders. A folder of
    /// Fades' own picked for receiving is left behind: it follows the root.
    fn holder(&self, path: &Path) -> Option<Collection> {
        let c = self
            .collections
            .list()
            .iter()
            .find(|c| c.folders.iter().any(|f| path.starts_with(f)))?;
        let receive = c
            .receive
            .clone()
            .filter(|folder| self.sources.of(folder).is_none());
        Some(Collection {
            receive,
            ..c.clone()
        })
    }
}

fn ext(path: &Path) -> &str {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default()
}

/// The first folder of `path`, and the rest. A file alone has no folder.
fn split_first(path: &Path) -> (String, &Path) {
    let mut parts = path.components();
    let first = parts.next().map(|c| c.as_os_str().to_string_lossy());
    match first {
        Some(first) if parts.clone().next().is_some() => (first.into_owned(), parts.as_path()),
        _ => (String::new(), path),
    }
}

#[cfg(test)]
#[path = "move_plan_tests.rs"]
mod tests;
