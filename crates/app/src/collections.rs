//! Collections: named sets of music folders over the one library.
//!
//! A track belongs to a collection when its file lies inside one of the
//! collection's folders. Tracks inside no folder of any collection belong
//! to the first collection, so a single collection holds every track, and
//! no track ever leaves every collection.
//!
//! Any number of collections are active at a time, none included; the
//! lists show the tracks of all of them, and with none active no track.
//! The list lives in `Settings::collections`; the
//! browser keeps a copy.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::music_folders::is_under;

mod lookup;
mod members;

pub use lookup::CollectionScopes;
pub use members::{CollectionInfo, Picked};

/// The name of the collection every earlier setup becomes.
pub const FIRST: &str = "Collection";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Collection {
    /// Its identity: made on the device that created it, kept forever and
    /// the same on every device it is shared with (other devices match it
    /// by this, never by name). Empty only before it is made whole.
    pub id: String,
    pub name: String,
    pub folders: Vec<PathBuf>,
    /// The folder music received into this collection goes to (one of
    /// its folders, or a folder inside one); `None`: not chosen (see
    /// `received::destination`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receive: Option<PathBuf>,
    /// The name of its folder in the music folder the person chose, given
    /// once (`with_homes`): a collection renamed keeps it, and no two have
    /// the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// When it was last named (milliseconds since 1970; 0: not known): the
    /// newest name wins between devices.
    pub named: u64,
    /// The own devices it is shared with, by their IDs: what the pairs
    /// tick (`SyncDevice::pair`), marked here for the left pane by
    /// [`Collections::with_shares_marked`]. Never written: an earlier
    /// version's ticks are read and replaced (every pair starts empty).
    #[serde(skip_serializing)]
    pub shared_with: Vec<String>,
}

/// A new collection identity.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Now, as `Collection::named` counts.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Collection {
    /// An empty collection called `name`, its identity still to be given
    /// (see `Collections::with_identities`).
    pub fn new(name: &str) -> Self {
        Self {
            id: String::new(),
            name: name.to_owned(),
            ..Self::default()
        }
    }
}

/// The collections and those in use. Always at least one collection (or
/// synced ones beside none of this device); any of them, all included, may
/// be off. The active indices are sorted, each once, and point at
/// collections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub struct Collections {
    list: Vec<Collection>,
    active: Vec<usize>,
    /// Names of the collections other devices sent that are switched off
    /// (a new one is on); read only, never sent back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    synced_off: Vec<String>,
    /// The folders the files went to whose tracks left a shared collection
    /// ("Kept from <collection>", earlier "Left <collection>"): what is in
    /// them is in no collection.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    left_folders: Vec<PathBuf>,
    /// No collection of this device is left, only synced ones (written so
    /// that an empty list is told from a missing one).
    bare: bool,
}

/// `Collections` as read, before it is made whole.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Saved {
    list: Vec<Collection>,
    /// `None` when the file has no such key (an earlier version): the
    /// first collection is on. A saved empty list means none is on.
    active: Option<Active>,
    synced_off: Vec<String>,
    left_folders: Vec<PathBuf>,
    bare: bool,
}

/// The active collections as saved: a list, or one index (the first
/// version kept a single active collection).
#[derive(Deserialize)]
#[serde(untagged)]
enum Active {
    Many(Vec<usize>),
    One(usize),
}

impl From<Saved> for Collections {
    fn from(saved: Saved) -> Self {
        let active = saved.active.map(|active| match active {
            Active::Many(all) => all,
            Active::One(one) => vec![one],
        });
        let mut whole = Self::whole(saved.list, active.as_deref(), saved.bare);
        whole.synced_off = saved.synced_off;
        whole.left_folders = saved.left_folders;
        whole
    }
}

impl Default for Collections {
    fn default() -> Self {
        Self::from_folders(Vec::new())
    }
}

/// Why a name cannot be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Taken,
}

impl NameError {
    pub fn text(self) -> &'static str {
        match self {
            Self::Empty => "Please enter a name.",
            Self::Taken => "A collection with this name exists already.",
        }
    }
}

/// What the browser asks of the collections, by index; the app applies
/// it to the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectionAction {
    /// Switches a collection on or off (all may be off: no tracks).
    Toggle(usize),
    /// A new, empty collection, switched on beside the others.
    Create(String),
    Rename(usize, String),
    /// Deletes the grouping, never a track.
    Delete(usize),
    AddFolder(usize, PathBuf),
    RemoveFolder(usize, PathBuf),
    /// Moves a folder from the collections holding it to collection
    /// `usize`; its tracks follow it.
    MoveFolder(PathBuf, usize),
    /// Marks the folder music received into the collection goes to
    /// (`None`: asked when music comes).
    Receive(usize, Option<PathBuf>),
}

impl Collections {
    /// One collection, "Collection", holding `folders`: what earlier
    /// settings become.
    pub fn from_folders(folders: Vec<PathBuf>) -> Self {
        Self::assemble(
            vec![Collection {
                folders,
                ..Collection::new(FIRST)
            }],
            vec![0],
            Vec::new(),
        )
    }

    /// The parts, with `bare` told from them.
    fn assemble(list: Vec<Collection>, active: Vec<usize>, synced_off: Vec<String>) -> Self {
        Self {
            bare: list.is_empty(),
            list,
            active,
            synced_off,
            left_folders: Vec::new(),
        }
    }

    /// The parts, with what these collections keep besides them.
    fn rebuilt(&self, list: Vec<Collection>, active: Vec<usize>, synced_off: Vec<String>) -> Self {
        Self {
            left_folders: self.left_folders.clone(),
            ..Self::assemble(list, active, synced_off)
        }
    }

    /// `list` made whole: at least one collection, names trimmed, never
    /// empty and unique, the active indices inside the list. `active` is
    /// `None` when the file did not say (the first collection is on); a
    /// saved empty list stays empty, but one with no valid index is as
    /// good as none said.
    fn whole(list: Vec<Collection>, active: Option<&[usize]>, bare: bool) -> Self {
        let mut kept: Vec<Collection> = Vec::with_capacity(list.len());
        for (n, c) in list.into_iter().enumerate() {
            let base = match c.name.trim() {
                "" if n == 0 => FIRST.to_owned(),
                "" => format!("{FIRST} {}", n + 1),
                name => name.to_owned(),
            };
            let taken: Vec<&str> = kept.iter().map(|k| k.name.as_str()).collect();
            let name = unique(&base, &taken);
            // An earlier version's collection has no identity, and a copied
            // entry may repeat one: each gets one of its own once the app
            // runs (`with_identities`), saved with it; reading gives none,
            // so the same file always reads the same.
            let trimmed = c.id.trim();
            let id = if kept.iter().any(|k| k.id == trimmed) {
                String::new()
            } else {
                trimmed.to_owned()
            };
            kept.push(Collection { id, name, ..c });
        }
        if kept.is_empty() {
            return if bare {
                Self::assemble(Vec::new(), Vec::new(), Vec::new())
            } else {
                Self::default()
            };
        }
        let active = match active {
            Some(saved) => {
                let valid = active_set(saved.iter().copied(), kept.len());
                if valid.is_empty() && !saved.is_empty() {
                    vec![0]
                } else {
                    valid
                }
            }
            None => vec![0],
        };
        Self::assemble(kept, active, Vec::new())
    }

    /// With `folders` as folders the tracks that left a shared collection
    /// went to; `None` when they are all known.
    pub fn with_left_folders<'a>(
        &self,
        folders: impl Iterator<Item = &'a PathBuf>,
    ) -> Option<Self> {
        let mut next = self.clone();
        for folder in folders {
            if !next.left_folders.contains(folder) {
                next.left_folders.push(folder.clone());
            }
        }
        (next.left_folders != self.left_folders).then_some(next)
    }

    pub fn list(&self) -> &[Collection] {
        &self.list
    }

    /// The active collections' indices, sorted (tests).
    #[cfg(test)]
    pub fn active(&self) -> &[usize] {
        &self.active
    }

    pub fn is_active(&self, index: usize) -> bool {
        self.active.contains(&index)
    }

    /// The active collections' names.
    pub fn active_names(&self) -> Vec<&str> {
        self.active
            .iter()
            .map(|&i| self.list[i].name.as_str())
            .collect()
    }

    /// The active collections' folders, each once: the folders scanned.
    pub fn folders(&self) -> Vec<PathBuf> {
        folders_of(self.active.iter().map(|&i| &self.list[i]))
    }

    /// Every collection's folders, each once.
    pub fn all_folders(&self) -> Vec<PathBuf> {
        folders_of(self.list.iter())
    }

    /// The same collections where what has the first folder of a pair has
    /// the second too, right after it: the same tracks belong to each, at
    /// either place.
    pub fn with_beside(&self, pairs: &[(PathBuf, PathBuf)]) -> Self {
        let beside = |folders: &[PathBuf]| {
            let mut out = folders.to_vec();
            for (one, other) in pairs {
                if let Some(at) = out.iter().position(|f| f == one)
                    && !out.iter().any(|f| other.starts_with(f))
                {
                    out.insert(at + 1, other.clone());
                }
            }
            out
        };
        self.with_lists(beside)
    }

    /// The same collections without the folders `gone`.
    pub fn without_folders(&self, gone: &[PathBuf]) -> Self {
        self.with_lists(|folders| {
            let kept = folders.iter().filter(|f| !gone.contains(f));
            kept.cloned().collect()
        })
    }

    /// Every list of folders as `change` makes it.
    fn with_lists(&self, change: impl Fn(&[PathBuf]) -> Vec<PathBuf>) -> Self {
        let folders_of = |c: &Collection| Collection {
            folders: change(&c.folders),
            ..c.clone()
        };
        Self {
            list: self.list.iter().map(folders_of).collect(),
            left_folders: change(&self.left_folders),
            ..self.clone()
        }
    }

    /// The same collections with the folder for receiving `mark` gives.
    pub fn with_marks(&self, mark: impl Fn(&Collection) -> Option<PathBuf>) -> Self {
        let marked = |c: &Collection| Collection {
            receive: mark(c),
            ..c.clone()
        };
        Self {
            list: self.list.iter().map(marked).collect(),
            ..self.clone()
        }
    }

    /// The same collections, those of which `lost` is true without their
    /// folder name in the music folder.
    pub fn without_homes_where(&self, lost: impl Fn(&Collection, &str) -> bool) -> Self {
        let kept = |c: &Collection| Collection {
            home: c.home.clone().filter(|h| !lost(c, h)),
            ..c.clone()
        };
        Self {
            list: self.list.iter().map(kept).collect(),
            ..self.clone()
        }
    }

    /// The folders of what left a shared collection.
    pub fn left_folders(&self) -> &[PathBuf] {
        &self.left_folders
    }

    /// Who has the track at `path`: the collections (by their place in the
    /// list) with a folder it is in, and whether it is in one a track left
    /// a shared collection for.
    pub fn holders(&self, path: &Path) -> (Vec<usize>, bool) {
        let inside = |folders: &[PathBuf]| folders.iter().any(|f| path.starts_with(f));
        let of = (0..self.list.len())
            .filter(|&i| inside(&self.list[i].folders))
            .collect();
        (of, inside(&self.left_folders))
    }

    /// The same collections with each folder (and folder for receiving)
    /// that `moved` gives a new place for at that place.
    pub fn with_folders_moved(&self, moved: impl Fn(&Path) -> Option<PathBuf>) -> Self {
        let place = |p: &PathBuf| moved(p).unwrap_or_else(|| p.clone());
        let list = self
            .list
            .iter()
            .map(|c| Collection {
                folders: c.folders.iter().map(place).collect(),
                receive: c.receive.as_ref().map(place),
                ..c.clone()
            })
            .collect();
        Self {
            list,
            ..self.clone()
        }
    }

    /// The collection a folder added without naming one joins (a folder
    /// dropped on the window), and the one the FOLDERS picker starts on:
    /// the first active one, or the first collection when none is on (it
    /// stays off).
    pub fn target(&self) -> usize {
        self.active.first().copied().unwrap_or(0)
    }

    /// The collections after the active ones' folders became `folders`
    /// (as the FOLDERS section edits them): a folder gone
    /// leaves every active collection, a new one joins `target`.
    #[must_use]
    pub fn with_active_folders(&self, folders: &[PathBuf]) -> Self {
        let before = self.folders();
        let mut next = self.clone();
        if next.list.is_empty() {
            // Folders back after the last collection was deleted: the
            // first collection is made again.
            next = self.rebuilt(
                vec![Collection::new(FIRST)],
                vec![0],
                self.synced_off.clone(),
            );
        }
        for &i in &self.active {
            next.list[i].folders.retain(|f| folders.contains(f));
        }
        let target = next.target();
        for folder in folders.iter().filter(|f| !before.contains(f)) {
            if !next.list[target].folders.contains(folder) {
                next.list[target].folders.push(folder.clone());
            }
        }
        next
    }

    /// `folder` added to collection `index` (once).
    pub fn with_folder(&self, index: usize, folder: PathBuf) -> Option<Self> {
        let mut next = self.clone();
        let folders = &mut next.list.get_mut(index)?.folders;
        if !folders.contains(&folder) {
            folders.push(folder);
        }
        Some(next)
    }

    /// `folder` taken off collection `index`.
    pub fn without_folder(&self, index: usize, folder: &std::path::Path) -> Option<Self> {
        let mut next = self.clone();
        next.list.get_mut(index)?.folders.retain(|f| f != folder);
        Some(next)
    }

    /// The collections holding `folder`.
    /// The collection named `name` (any case).
    pub fn index_of(&self, name: &str) -> Option<usize> {
        let name = name.trim().to_lowercase();
        self.list.iter().position(|c| c.name.to_lowercase() == name)
    }

    /// Marks `folder` as where music received into collection `index`
    /// goes (`None` clears it). A folder inside none of its folders joins
    /// them (a folder made for receiving).
    pub fn with_receive(&self, index: usize, folder: Option<PathBuf>) -> Option<Self> {
        let mut next = self.clone();
        let c = next.list.get_mut(index)?;
        if let Some(folder) = &folder
            && !c.folders.iter().any(|f| folder.starts_with(f))
        {
            c.folders.push(folder.clone());
        }
        c.receive = folder;
        Some(next)
    }

    pub fn holding(&self, folder: &std::path::Path) -> Vec<usize> {
        (0..self.list.len())
            .filter(|&i| self.list[i].folders.iter().any(|f| f == folder))
            .collect()
    }

    /// `folder` moved to collection `to`: it leaves every other
    /// collection and is in `to` once. Its tracks follow, as a track
    /// belongs to the collection of its folder. `None` when there is no
    /// collection `to` or no collection holds `folder` (a folder is never
    /// left in no collection).
    pub fn moved_folder(&self, folder: &std::path::Path, to: usize) -> Option<Self> {
        if to >= self.list.len() || self.holding(folder).is_empty() {
            return None;
        }
        let mut next = self.clone();
        for (i, c) in next.list.iter_mut().enumerate() {
            if i != to {
                c.folders.retain(|f| f != folder);
            }
        }
        next.with_folder(to, folder.to_path_buf())
    }

    /// Collection `index` switched on or off (the last one on too: then
    /// no track shows); `None` when there is no such collection.
    pub fn toggled(&self, index: usize) -> Option<Self> {
        if index >= self.list.len() {
            return None;
        }
        let active = if self.is_active(index) {
            self.active
                .iter()
                .copied()
                .filter(|&i| i != index)
                .collect()
        } else {
            active_set(self.active.iter().copied().chain([index]), self.list.len())
        };
        Some(self.rebuilt(self.list.clone(), active, self.synced_off.clone()))
    }

    /// Whether the collection other devices sent called `name` is on.
    pub fn synced_on(&self, name: &str) -> bool {
        !self.synced_off.iter().any(|n| n == name)
    }

    /// The names of `synced` that are on.
    pub fn synced_active<'a>(&self, synced: &'a [String]) -> Vec<&'a str> {
        synced
            .iter()
            .map(String::as_str)
            .filter(|n| self.synced_on(n))
            .collect()
    }

    /// Whether `name` can name a collection; `except` is the collection
    /// being renamed.
    pub fn check_name(&self, name: &str, except: Option<usize>) -> Result<String, NameError> {
        let names: Vec<String> = self.list.iter().map(|c| c.name.clone()).collect();
        check_name(&names, name, except)
    }

    /// A new, empty collection named `name`, switched on beside the
    /// collections on already.
    pub fn created(&self, name: &str) -> Result<Self, NameError> {
        let name = self.check_name(name, None)?;
        Ok(self.with_added(Collection {
            id: new_id(),
            named: now_ms(),
            ..Collection::new(&name)
        }))
    }

    /// Each collection with no identity yet given one of its own; `None`
    /// when every collection has one.
    pub fn with_identities(&self) -> Option<Self> {
        if self.list.iter().all(|c| !c.id.is_empty()) {
            return None;
        }
        let mut next = self.clone();
        for c in next.list.iter_mut().filter(|c| c.id.is_empty()) {
            c.id = new_id();
        }
        Some(next)
    }

    /// Each collection that has no folder name in the music folder yet given
    /// the one `name` finds for it beside those taken (in lower case, see
    /// `storage::layout::Layout::home`); `None` when every one has its own.
    pub fn with_homes(
        &self,
        name: impl Fn(&Collection, &dyn Fn(&str) -> bool) -> String,
    ) -> Option<Self> {
        let key = |n: &str| fades_library::received::rules::name_key(n);
        let mut taken = std::collections::BTreeSet::new();
        let mut next = self.clone();
        // One given twice (a copied entry) is the first one's.
        for c in &mut next.list {
            c.home = c.home.take().filter(|h| taken.insert(key(h)));
        }
        for c in next.list.iter_mut().filter(|c| c.home.is_none()) {
            let home = name(c, &|n| taken.contains(&key(n)));
            taken.insert(key(&home));
            c.home = Some(home);
        }
        (&next != self).then_some(next)
    }

    /// `c` added and switched on beside the collections on already.
    fn with_added(&self, c: Collection) -> Self {
        let mut list = self.list.clone();
        list.push(c);
        let active = active_set(
            self.active.iter().copied().chain([list.len() - 1]),
            list.len(),
        );
        self.rebuilt(list, active, self.synced_off.clone())
    }

    /// The collection another device shares, added here with its identity
    /// and name (a name taken here gets a number), receiving into `folder`
    /// (which becomes its folder). `None` when one with that identity is
    /// here already.
    pub fn adopted(&self, id: &str, name: &str, named: u64, folder: PathBuf) -> Option<Self> {
        if id.trim().is_empty() || self.index_of_id(id).is_some() {
            return None;
        }
        let taken: Vec<&str> = self.list.iter().map(|c| c.name.as_str()).collect();
        let base = match name.trim() {
            "" => FIRST,
            name => name,
        };
        Some(self.with_added(Collection {
            id: id.trim().to_owned(),
            name: unique(base, &taken),
            folders: vec![folder.clone()],
            receive: Some(folder),
            named,
            ..Collection::default()
        }))
    }

    /// The collection whose identity is `id`.
    pub fn index_of_id(&self, id: &str) -> Option<usize> {
        self.list.iter().position(|c| !id.is_empty() && c.id == id)
    }

    /// Collection `index` renamed.
    pub fn renamed(&self, index: usize, name: &str) -> Result<Self, NameError> {
        let name = self.check_name(name, Some(index))?;
        let mut next = self.clone();
        if let Some(c) = next.list.get_mut(index) {
            c.name = name;
            c.named = now_ms();
        }
        Ok(next)
    }

    /// The names other devices gave the collections shared with them
    /// (identity, name, when named) followed here when newer than the name
    /// here; a name another collection here has gets a number. `None` when
    /// nothing changes.
    pub fn with_names_followed(&self, names: &[(String, String, u64)]) -> Option<Self> {
        let mut next = self.clone();
        let mut changed = false;
        for (id, name, named) in names {
            let Some(i) = next.index_of_id(id) else {
                continue;
            };
            let c = &next.list[i];
            if *named <= c.named || name.trim().is_empty() || c.name == name.trim() {
                continue;
            }
            let taken: Vec<&str> = next
                .list
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, c)| c.name.as_str())
                .collect();
            let name = unique(name.trim(), &taken);
            let c = &mut next.list[i];
            c.name = name;
            c.named = *named;
            changed = true;
        }
        changed.then_some(next)
    }

    /// The collections with each one marked shared with the devices
    /// `shared` names for its identity; `None` when nothing changes.
    pub fn with_shares_marked(
        &self,
        shared: &std::collections::BTreeMap<String, Vec<String>>,
    ) -> Option<Self> {
        let mut next = self.clone();
        for c in &mut next.list {
            c.shared_with = shared.get(&c.id).cloned().unwrap_or_default();
        }
        (&next != self).then_some(next)
    }

    /// The collection with the identity `from` known by `into` from now on
    /// (two collections of the same name on two devices merged into one:
    /// its folders and members stay). When `into` is here already the two
    /// become one with the folders of both, in the place of the first of
    /// them. `None` when `from` is not here.
    pub fn with_id_changed(&self, from: &str, into: &str) -> Option<Self> {
        if from.is_empty() || into.is_empty() || from == into {
            return None;
        }
        let index = self.index_of_id(from)?;
        let mut next = self.clone();
        into.clone_into(&mut next.list[index].id);
        let Some(other) = self.index_of_id(into) else {
            return Some(next);
        };
        let joined = self.list[other].clone();
        let one = &mut next.list[index];
        one.receive = one.receive.take().or(joined.receive);
        one.home = one.home.take().or(joined.home);
        one.named = joined.named;
        for folder in joined.folders {
            if !one.folders.contains(&folder) {
                one.folders.push(folder);
            }
        }
        let (keep, drop) = (index.min(other), index.max(other));
        next.list.swap(index, keep);
        next.list.remove(drop);
        let mut active: Vec<usize> = self
            .active
            .iter()
            .map(|&i| if i == drop { keep } else { i })
            .map(|i| if i > drop { i - 1 } else { i })
            .collect();
        active.sort_unstable();
        active.dedup();
        next.active = active;
        Some(next)
    }

    /// Whether a collection can be deleted: while another one stays, of
    /// this device or one other devices sent (`synced`: their names).
    pub fn can_delete(&self, synced: &[String]) -> bool {
        self.list.len() + synced.len() > 1
    }

    /// The collections without `index`; when it was the only one on, the
    /// first left is on (a deletion never leaves the lists empty by itself;
    /// when none was on, none is). `None` when nothing else would stay. The last
    /// collection of this device goes only beside synced ones, which are
    /// then all on.
    pub fn deleted(&self, index: usize, synced: &[String]) -> Option<Self> {
        if !self.can_delete(synced) || index >= self.list.len() {
            return None;
        }
        let mut list = self.list.clone();
        list.remove(index);
        let shifted = self
            .active
            .iter()
            .filter(|&&i| i != index)
            .map(|&i| if i > index { i - 1 } else { i });
        let off = if list.is_empty() && self.synced_active(synced).is_empty() {
            Vec::new()
        } else {
            self.synced_off.clone()
        };
        let mut active = active_set(shifted, list.len());
        if active.is_empty() && !self.active.is_empty() && !list.is_empty() {
            active.push(0);
        }
        Some(self.rebuilt(list, active, off))
    }

    /// The membership of the collections `set` together: their folders,
    /// and what the others claim.
    pub fn scope_for(&self, set: &[usize]) -> (Vec<PathBuf>, Scope) {
        let (inside, outside): (Vec<_>, Vec<_>) = self
            .list
            .iter()
            .enumerate()
            .partition(|(i, _)| set.contains(i));
        let folders = folders_of(inside.into_iter().map(|(_, c)| c));
        let scope = Scope {
            home: set.contains(&0),
            others: folders_of(outside.into_iter().map(|(_, c)| c)),
            left: self.left_folders.clone(),
        };
        (folders, scope)
    }

    /// Whether collection `index` stays out of the left pane: the default
    /// collection of a fresh install, while it has no folder and `holds`
    /// nothing.
    pub fn hidden_row(&self, index: usize, holds: bool) -> bool {
        index == 0 && !holds && self.untouched_first()
    }

    /// Whether the first collection is the default one as a fresh install
    /// makes it: its name, no folder.
    pub fn untouched_first(&self) -> bool {
        self.list
            .first()
            .is_some_and(|c| c.name == FIRST && c.folders.is_empty())
    }

    /// The membership of the active collections together (tests).
    #[cfg(test)]
    pub fn scope(&self) -> (Vec<PathBuf>, Scope) {
        self.scope_for(&self.active)
    }

    /// The ids of `tracks` (id, path) that collection `index` holds and
    /// no other does: what clearing it removes, never taking a track away
    /// from another collection.
    pub fn only_in<'a>(
        &self,
        index: usize,
        tracks: impl Iterator<Item = (i64, &'a str)>,
    ) -> Vec<i64> {
        let (folders, scope) = self.scope_for(&[index]);
        let others: Vec<(Vec<PathBuf>, Scope)> = (0..self.list.len())
            .filter(|&j| j != index)
            .map(|j| self.scope_for(&[j]))
            .collect();
        tracks
            .filter(|(_, path)| scope.holds(path, &folders))
            .filter(|(_, path)| !others.iter().any(|(f, s)| s.holds(path, f)))
            .map(|(id, _)| id)
            .collect()
    }
}

/// `indices` below `len`, sorted, each once.
fn active_set(indices: impl Iterator<Item = usize>, len: usize) -> Vec<usize> {
    let mut set: Vec<usize> = indices.filter(|&i| i < len).collect();
    set.sort_unstable();
    set.dedup();
    set
}

/// The folders of `collections`, each once, in order.
fn folders_of<'a>(collections: impl Iterator<Item = &'a Collection>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = Vec::new();
    for folder in collections.flat_map(|c| &c.folders) {
        if !all.contains(folder) {
            all.push(folder.clone());
        }
    }
    all
}

/// `name` trimmed, when it can name a collection beside `names`;
/// `except` is the collection being renamed.
pub fn check_name(
    names: &[String],
    name: &str,
    except: Option<usize>,
) -> Result<String, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    let taken = names
        .iter()
        .enumerate()
        .any(|(i, n)| Some(i) != except && n.to_lowercase() == name.to_lowercase());
    if taken {
        return Err(NameError::Taken);
    }
    Ok(name.to_owned())
}

/// `base`, or `base 2`, `base 3`… when `taken` has it (ignoring case).
fn unique(base: &str, taken: &[&str]) -> String {
    let free = |name: &str| {
        !taken
            .iter()
            .any(|t| t.to_lowercase() == name.to_lowercase())
    };
    if free(base) {
        return base.to_owned();
    }
    // One of the first `taken.len() + 1` numbers is always free.
    (2..=taken.len() + 2)
        .map(|n| format!("{base} {n}"))
        .find(|name| free(name))
        .unwrap_or_else(|| base.to_owned())
}

/// What the collections outside a set claim, for the set's membership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    /// The set holds the first collection: it also holds the tracks in no
    /// collection's folder.
    pub home: bool,
    /// The other collections' folders.
    pub others: Vec<PathBuf>,
    /// The folders of what left a shared collection: never loose tracks.
    pub left: Vec<PathBuf>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            home: true,
            others: Vec::new(),
            left: Vec::new(),
        }
    }
}

impl Scope {
    /// Whether the track at `path` belongs to the set whose folders are
    /// `folders`.
    pub fn holds(&self, path: &str, folders: &[PathBuf]) -> bool {
        self.holds_unclaimed(path, folders, false)
    }

    /// As `holds`; `claimed`: a collection other devices sent holds the
    /// track, or another device added it, so the first collection does not
    /// take it in as a loose one.
    pub fn holds_unclaimed(&self, path: &str, folders: &[PathBuf], claimed: bool) -> bool {
        folders.iter().any(|f| is_under(path, f))
            || (self.home
                && !claimed
                && !self
                    .others
                    .iter()
                    .chain(&self.left)
                    .any(|f| is_under(path, f)))
    }

    /// The ids of `tracks` (id, path) the set holds; `None` when it holds
    /// every track whatever its path (the first collection on, and the
    /// collections off have no folder).
    pub fn members<'a>(
        &self,
        tracks: impl Iterator<Item = (i64, &'a str)>,
        folders: &[PathBuf],
    ) -> Option<HashSet<i64>> {
        if self.home && self.others.is_empty() && self.left.is_empty() {
            return None;
        }
        Some(
            tracks
                .filter(|(_, path)| self.holds(path, folders))
                .map(|(id, _)| id)
                .collect(),
        )
    }
}

/// `ids` without the tracks outside `members` (`None` keeps all).
pub fn keep_members(ids: Vec<i64>, members: Option<&HashSet<i64>>) -> Vec<i64> {
    match members {
        None => ids,
        Some(m) => ids.into_iter().filter(|id| m.contains(id)).collect(),
    }
}

#[cfg(test)]
mod tests;
