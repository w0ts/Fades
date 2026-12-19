//! Scope: what this device takes from another device, chosen here, per
//! device, and applied here (see `scope_file`).
//!
//! A device takes the other's **whole library** with all its audio files,
//! or **only some parts**: picked collections and playlists (folders,
//! playlists, smart lists), their tracks' audio files and nothing else of
//! the audio. Track records always travel, so the library list is complete
//! on every device; what a scope limits is the playlists (with their
//! entries, comments and notes) and the audio files. A scope is resolved
//! against the other device's [`Catalog`] (its published lists).
//!
//! What a pick brings ([`Catalog::resolve`]):
//! - a playlist: itself, its entries, its tracks' audio;
//! - a folder: itself and everything under it;
//! - a smart list: its definition, and the audio of the tracks it matches
//!   here; the collections its rules name travel as definitions (their
//!   members, by track identity), so the rules mean the same there;
//! - a collection: its members (definition and audio), and with one picked
//!   by identity every playlist that holds a track of it. Such a playlist
//!   brings no audio of its own: its tracks outside the collection stay
//!   where they are, and take their place in it once they come another way;
//! - the folders above a picked list come along (names only), so it shows in
//!   the same place.
//!
//! Persistence is tolerant and narrow on doubt: a saved scope this version
//! cannot read is read as "some parts" with what could be read (nothing, at
//! worst), never as the whole library, and it is flagged so it can be said.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

/// What one device gets of this library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Whole,
    Parts(Parts),
}

/// The picked parts. Lists are named by their sync identity (the key a list
/// has on every device), collections by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parts {
    /// Collections by name: what earlier versions picked (an identity is
    /// matched first, see `collection_ids`).
    pub collections: BTreeSet<String>,
    /// Collections by identity.
    pub collection_ids: BTreeSet<String>,
    pub playlists: BTreeSet<String>,
    /// Lists a picked collection does not bring along, with all that is in
    /// them (by their sync identity).
    pub without: BTreeSet<String>,
    /// The saved choice could not all be read: what could not was left out.
    pub unreadable: bool,
}

fn names(value: Option<&Value>, unreadable: &mut bool) -> BTreeSet<String> {
    let Some(value) = value else {
        return BTreeSet::new();
    };
    let Some(items) = value.as_array() else {
        *unreadable = true;
        return BTreeSet::new();
    };
    let mut out = BTreeSet::new();
    for item in items {
        match item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => {
                out.insert(name.to_owned());
            }
            None => *unreadable = true,
        }
    }
    out
}

impl Scope {
    /// Reads a saved scope. Anything this version does not know is read as
    /// "some parts" with what could be read, and flagged: never wider than
    /// what was saved.
    pub fn from_value(value: &Value) -> Self {
        let kind = value
            .get("kind")
            .and_then(Value::as_str)
            .or_else(|| value.as_str());
        match kind {
            Some("whole") => Self::Whole,
            Some("parts") => {
                let mut unreadable = false;
                let collections = names(value.get("collections"), &mut unreadable);
                let collection_ids = names(value.get("collection_ids"), &mut unreadable);
                let playlists = names(value.get("playlists"), &mut unreadable);
                let without = names(value.get("without"), &mut unreadable);
                Self::Parts(Parts {
                    collections,
                    collection_ids,
                    playlists,
                    without,
                    unreadable,
                })
            }
            _ => Self::Parts(Parts {
                unreadable: true,
                ..Parts::default()
            }),
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Whole => json!({ "kind": "whole" }),
            Self::Parts(p) if p.collection_ids.is_empty() => json!({
                "kind": "parts",
                "collections": p.collections,
                "playlists": p.playlists,
            }),
            Self::Parts(p) => {
                let mut v = json!({
                    "kind": "parts",
                    "collections": p.collections,
                    "collection_ids": p.collection_ids,
                    "playlists": p.playlists,
                });
                if !p.without.is_empty() {
                    v["without"] = json!(p.without);
                }
                v
            }
        }
    }

    pub fn is_whole(&self) -> bool {
        matches!(self, Self::Whole)
    }

    /// Whether the saved scope could not all be read.
    pub fn unreadable(&self) -> bool {
        matches!(self, Self::Parts(p) if p.unreadable)
    }
}

impl Serialize for Scope {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::from_value(&Value::deserialize(d)?))
    }
}

/// What a list is (a kind a later version adds reads as a playlist).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Folder,
    Smart,
    #[serde(other)]
    Playlist,
}

/// One list of a library, as a scope sees it. Published in the catalog
/// file (without the row, which means nothing on another device).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogList {
    /// Its sync identity.
    pub key: String,
    /// Its row here (for the app, which evaluates smart lists).
    #[serde(skip)]
    pub id: i64,
    pub name: String,
    pub kind: ListKind,
    pub parent: Option<String>,
    /// A smart list's rules.
    pub query: Option<String>,
    /// The identities of its tracks: a playlist's entries, a smart list's
    /// matches (filled by the app), none for a folder.
    pub tracks: BTreeSet<String>,
    /// The collections a smart list's rules name.
    pub collections: Vec<String>,
    /// The collections (by identity) that bring a playlist along (see
    /// [`Catalog::with_brought`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub brought_by: Vec<String>,
}

impl Default for CatalogList {
    fn default() -> Self {
        Self {
            key: String::new(),
            id: 0,
            name: String::new(),
            kind: ListKind::Playlist,
            parent: None,
            query: None,
            tracks: BTreeSet::new(),
            collections: Vec::new(),
            brought_by: Vec::new(),
        }
    }
}

/// The library as a scope sees it: lists, collections and tracks by
/// identity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub lists: BTreeMap<String, CatalogList>,
    /// Each collection's members by name (filled by the app, which owns the
    /// collections).
    pub collections: BTreeMap<String, BTreeSet<String>>,
    /// Every track's identity.
    pub tracks: BTreeSet<String>,
    /// Each collection's identity, name and the devices it is shared with
    /// (its members are under its name in `collections`). Empty in the
    /// catalog of an earlier version: its collections have no identity,
    /// and none of them is matched by name.
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "readable_infos"
    )]
    pub collection_info: Vec<CollectionInfo>,
}

/// A collection's identity as a catalog or summary publishes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectionInfo {
    /// The identity it has on every device it is shared with.
    pub id: String,
    pub name: String,
    /// When it was last named (milliseconds since 1970; 0: not known).
    pub named: u64,
    /// The devices (their IDs) it is shared with.
    pub to: Vec<String>,
}

/// The collection identities that read; an entry this version cannot read,
/// or one without identity, is passed over.
fn readable_infos<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<CollectionInfo>, D::Error> {
    let entries = Vec::<Value>::deserialize(d)?;
    Ok(entries
        .into_iter()
        .filter_map(|v| serde_json::from_value::<CollectionInfo>(v).ok())
        .filter(|c| !c.id.trim().is_empty())
        .collect())
}

impl Catalog {
    /// The identity of each collection that holds track `uid`.
    pub fn collection_ids_of(&self, uid: &str) -> Vec<&CollectionInfo> {
        self.collection_info
            .iter()
            .filter(|c| {
                self.collections
                    .get(&c.name)
                    .is_some_and(|m| m.contains(uid))
            })
            .collect()
    }

    /// Notes on each playlist the collections that bring it along: those it
    /// holds a track of. `members`: each collection's tracks here by its
    /// name, those other devices added too (`collections` leaves them out).
    /// A folder or a smart list never comes along by itself.
    #[must_use]
    pub fn with_brought(mut self, members: &BTreeMap<String, BTreeSet<String>>) -> Self {
        let known: Vec<(&String, &BTreeSet<String>)> = self
            .collection_info
            .iter()
            .filter_map(|c| Some((&c.id, members.get(&c.name)?)))
            .collect();
        let playlists = self.lists.values_mut();
        for list in playlists.filter(|l| l.kind == ListKind::Playlist) {
            list.brought_by = known
                .iter()
                .filter(|(_, m)| !m.is_disjoint(&list.tracks))
                .map(|(id, _)| (*id).clone())
                .collect();
        }
        self
    }

    /// The playlists that come along with the picked collections of `parts`.
    pub(crate) fn along(&self, parts: &Parts) -> BTreeSet<String> {
        if parts.collection_ids.is_empty() {
            return BTreeSet::new();
        }
        let parent = |key: &str| self.lists.get(key)?.parent.as_deref();
        self.lists
            .values()
            .filter(|l| {
                l.brought_by
                    .iter()
                    .any(|id| parts.collection_ids.contains(id))
            })
            .filter(|l| !within(&l.key, &parts.without, parent))
            .map(|l| l.key.clone())
            .collect()
    }

    /// The members of the collection whose identity is `id`.
    pub fn members_of_id(&self, id: &str) -> Option<&BTreeSet<String>> {
        let info = self.collection_info.iter().find(|c| c.id == id)?;
        self.collections.get(&info.name)
    }
}

/// Whether the list `key` is one of `lists` or in a folder that is.
/// `parent`: the folder a list is in.
pub fn within<'a>(
    key: &'a str,
    lists: &BTreeSet<String>,
    parent: impl Fn(&str) -> Option<&'a str>,
) -> bool {
    /// Folders deeper than this are a loop.
    const DEEPEST: usize = 64;
    std::iter::successors(Some(key), |at| parent(at))
        .take(DEEPEST)
        .any(|at| lists.contains(at))
}

/// What a scope comes to in one library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    pub lists: BTreeSet<String>,
    /// The tracks whose audio travels.
    pub tracks: BTreeSet<String>,
    /// The collections that travel as definitions, with their members.
    pub collections: BTreeMap<String, BTreeSet<String>>,
    /// Picks that are no longer in the library (lists by key, collections
    /// by name).
    pub missing: BTreeSet<String>,
}

/// What a smaller scope leaves out that the earlier one had.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Left {
    pub lists: BTreeSet<String>,
    pub tracks: BTreeSet<String>,
}

impl Left {
    pub fn is_empty(&self) -> bool {
        self.lists.is_empty() && self.tracks.is_empty()
    }
}

/// What `after` leaves out of `before`.
pub fn left(before: &Resolved, after: &Resolved) -> Left {
    Left {
        lists: before.lists.difference(&after.lists).cloned().collect(),
        tracks: before.tracks.difference(&after.tracks).cloned().collect(),
    }
}

impl Catalog {
    /// The collection called `name` (as the rules compare: trimmed, any
    /// case).
    pub fn collection(&self, name: &str) -> Option<(&String, &BTreeSet<String>)> {
        let name = name.trim();
        self.collections
            .iter()
            .find(|(n, _)| n.trim().eq_ignore_ascii_case(name))
    }

    fn children(&self) -> BTreeMap<&str, Vec<&str>> {
        let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for l in self.lists.values() {
            if let Some(p) = &l.parent {
                out.entry(p.as_str()).or_default().push(l.key.as_str());
            }
        }
        out
    }

    /// What `scope` comes to here.
    pub fn resolve(&self, scope: &Scope) -> Resolved {
        let Scope::Parts(parts) = scope else {
            return Resolved {
                lists: self.lists.keys().cloned().collect(),
                tracks: self.tracks.clone(),
                collections: self.collections.clone(),
                missing: BTreeSet::new(),
            };
        };
        let mut out = Resolved::default();
        let children = self.children();
        let mut todo: Vec<&str> = Vec::new();
        for key in &parts.playlists {
            if self.lists.contains_key(key) {
                todo.push(key);
            } else {
                out.missing.insert(key.clone());
            }
        }
        while let Some(key) = todo.pop() {
            if out.lists.insert(key.to_owned()) {
                todo.extend(children.get(key).into_iter().flatten());
            }
        }
        self.add_parents(&mut out.lists);
        for key in &out.lists {
            let list = &self.lists[key];
            out.tracks.extend(list.tracks.iter().cloned());
            for name in &list.collections {
                if let Some((n, members)) = self.collection(name) {
                    out.collections.insert(n.clone(), members.clone());
                }
            }
        }
        for id in &parts.collection_ids {
            let info = self.collection_info.iter().find(|c| &c.id == id);
            match info.and_then(|c| self.collections.get_key_value(&c.name)) {
                Some((n, members)) => {
                    out.tracks.extend(members.iter().cloned());
                    out.collections.insert(n.clone(), members.clone());
                }
                None => {
                    out.missing.insert(id.clone());
                }
            }
        }
        for name in &parts.collections {
            match self.collection(name) {
                Some((n, members)) => {
                    out.tracks.extend(members.iter().cloned());
                    out.collections.insert(n.clone(), members.clone());
                }
                None => {
                    out.missing.insert(name.clone());
                }
            }
        }
        // Last: the playlists that only come along bring no audio.
        out.lists.extend(self.along(parts));
        self.add_parents(&mut out.lists);
        out
    }

    /// Adds the folders above every list in `lists` (a loop stops).
    fn add_parents(&self, lists: &mut BTreeSet<String>) {
        let mut above: Vec<String> = Vec::new();
        for key in lists.iter() {
            let mut at = self.lists.get(key).and_then(|l| l.parent.clone());
            let mut steps = 0;
            while let Some(parent) = at {
                steps += 1;
                if steps > self.lists.len() || above.contains(&parent) {
                    break;
                }
                at = self.lists.get(&parent).and_then(|l| l.parent.clone());
                above.push(parent);
            }
        }
        lists.extend(above.into_iter().filter(|k| self.lists.contains_key(k)));
    }
}

#[cfg(test)]
mod tests;
