//! What two of the person's own devices share: one list per pair of
//! devices, the same on both. A tick on either device is a tick for the
//! pair, and both share the ticked collections and playlists both ways.
//!
//! The list is a set of last-writer-wins registers ([`Entry`]), one per
//! collection or playlist ([`collection_item`], [`list_item`]) and one per
//! kind of settings. Each device publishes its own copy in its summary
//! (`scope_file::Summary::pairs`) and folds in the other's ([`Pair::merged`]):
//! the merge is commutative and idempotent, so both converge after one
//! exchange each way. A tick takes a clock past every clock of the pair, so a
//! later tick always wins.
//!
//! A ticked collection brings the playlists that hold its tracks along
//! (`Catalog::resolve`), but those unticked here by the person.
//!
//! Two different lists with the same name are a conflict ([`conflicts`]):
//! the item is held (shared by neither) until one device answers
//! ([`Answer`]); the first answer counts for both.
//!
//! Unticking stops sharing; nothing here deletes anything.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::clock::Clock;
use crate::scope::{ListKind, Parts, within};
use crate::scope_file::Summary;
use crate::settings::Switches;

/// The start of a collection's item id (then its identity).
pub const COLLECTION: &str = "c:";
/// The start of a playlist's, smart list's or folder's item id (then its
/// sync key).
pub const LIST: &str = "l:";

/// The kinds of settings, as the pair names them.
pub const MAPPINGS: &str = "mappings";
pub const KITS: &str = "kits";
pub const PREFS: &str = "prefs";

/// The item id of the collection `id`.
pub fn collection_item(id: &str) -> String {
    format!("{COLLECTION}{id}")
}

/// The item id of the list with the sync key `key`.
pub fn list_item(key: &str) -> String {
    format!("{LIST}{key}")
}

/// One register: on or off, and when that was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub on: bool,
    pub at: Clock,
}

impl Entry {
    fn from_value(v: &Value) -> Option<Self> {
        Some(Self {
            on: v.get("on")?.as_bool()?,
            at: Clock::parse(v.get("at")?.as_str()?)?,
        })
    }

    fn to_value(&self) -> Value {
        json!({ "on": self.on, "at": self.at.text() })
    }
}

impl Serialize for Entry {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(s)
    }
}

/// How a name conflict was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// One list (or collection) from then on: the one whose id is the
    /// smaller text survives.
    Merge,
    /// The answering device renamed its own.
    Rename,
}

impl Answer {
    fn word(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rename => "rename",
        }
    }

    fn from_word(w: &str) -> Option<Self> {
        match w {
            "merge" => Some(Self::Merge),
            "rename" => Some(Self::Rename),
            _ => None,
        }
    }
}

/// An answer, and when it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub answer: Answer,
    pub at: Clock,
    /// With Merge: the id (collection) or key (list) that goes, and the
    /// one it goes into. The device that holds the one that goes does its
    /// part ([`Pair::merges`]).
    pub from: String,
    pub into: String,
}

/// What a pair of devices shares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pair {
    /// Collections and lists, by item id.
    pub items: BTreeMap<String, Entry>,
    /// The kinds of settings, by name ([`MAPPINGS`], [`KITS`], [`PREFS`]).
    pub kinds: BTreeMap<String, Entry>,
    /// The name conflicts answered, by item id.
    pub answers: BTreeMap<String, Answered>,
}

/// Each register of `a` and `b`, the later one where both have it.
fn merged_map<T: Clone>(
    a: &BTreeMap<String, T>,
    b: &BTreeMap<String, T>,
    at: impl Fn(&T) -> &Clock,
) -> BTreeMap<String, T> {
    let mut out = a.clone();
    for (k, theirs) in b {
        match out.get(k) {
            Some(mine) if at(mine) >= at(theirs) => {}
            _ => {
                out.insert(k.clone(), theirs.clone());
            }
        }
    }
    out
}

impl Pair {
    /// The latest clock of any of its registers.
    fn latest(&self) -> Option<&Clock> {
        self.items
            .values()
            .map(|e| &e.at)
            .chain(self.kinds.values().map(|e| &e.at))
            .chain(self.answers.values().map(|a| &a.at))
            .max()
    }

    /// A clock for a change made now (`now_ms`) by `device`: past every
    /// clock of the pair, so it wins over all of them.
    fn next_clock(&self, now_ms: u64, device: &str) -> Clock {
        Clock::after(self.latest(), now_ms, device)
    }

    /// Both copies as one: each register at its latest.
    #[must_use]
    pub fn merged(&self, other: &Self) -> Self {
        Self {
            items: merged_map(&self.items, &other.items, |e| &e.at),
            kinds: merged_map(&self.kinds, &other.kinds, |e| &e.at),
            answers: merged_map(&self.answers, &other.answers, |a| &a.at),
        }
    }

    /// The pair with `item` ticked (or unticked) now by `device`.
    #[must_use]
    pub fn with_item(&self, item: &str, on: bool, now_ms: u64, device: &str) -> Self {
        let mut next = self.clone();
        let at = self.next_clock(now_ms, device);
        next.items.insert(item.to_owned(), Entry { on, at });
        next
    }

    /// The pair with the kind of settings `kind` ticked (or not).
    #[must_use]
    pub fn with_kind(&self, kind: &str, on: bool, now_ms: u64, device: &str) -> Self {
        let mut next = self.clone();
        let at = self.next_clock(now_ms, device);
        next.kinds.insert(kind.to_owned(), Entry { on, at });
        next
    }

    /// The pair with conflict `c` answered now by `device`; the answer
    /// counts for both devices. With Merge the pair shares the one that
    /// stays instead of the one that goes.
    #[must_use]
    pub fn answered(&self, c: &Conflict, answer: Answer, now_ms: u64, device: &str) -> Self {
        let mut next = self.clone();
        let at = self.next_clock(now_ms, device);
        let (from, into) = match answer {
            Answer::Merge => (c.goes().to_owned(), c.survivor().to_owned()),
            Answer::Rename => (String::new(), String::new()),
        };
        let record = Answered {
            answer,
            at: at.clone(),
            from,
            into,
        };
        let survivor = c.survivor_item();
        if answer == Answer::Merge {
            let gone = c.item_of(c.goes());
            // One that only came along with a collection goes on doing so.
            let ticked = self.on(&c.item);
            if gone != survivor {
                if ticked {
                    next.items.insert(
                        gone.clone(),
                        Entry {
                            on: false,
                            at: at.clone(),
                        },
                    );
                }
                next.answers.insert(gone, record.clone());
            }
            if ticked {
                next.items.insert(
                    survivor.clone(),
                    Entry {
                        on: true,
                        at: at.clone(),
                    },
                );
            }
            next.answers.insert(survivor, record.clone());
        }
        next.answers.insert(c.item.clone(), record);
        next
    }

    /// The merges answered: each one's kind, the id or key that goes and
    /// the one it goes into.
    pub fn merges(&self) -> Vec<(ConflictKind, String, String)> {
        let mut out: Vec<(ConflictKind, String, String)> = Vec::new();
        for (item, a) in &self.answers {
            if a.answer != Answer::Merge || a.from.is_empty() || a.into.is_empty() {
                continue;
            }
            let kind = if item.starts_with(COLLECTION) {
                ConflictKind::Collection
            } else {
                ConflictKind::List
            };
            let one = (kind, a.from.clone(), a.into.clone());
            if !out.contains(&one) {
                out.push(one);
            }
        }
        out
    }

    /// Whether `item` is ticked.
    pub fn on(&self, item: &str) -> bool {
        self.items.get(item).is_some_and(|e| e.on)
    }

    /// The ticked items.
    pub fn ticked(&self) -> impl Iterator<Item = &str> {
        self.items
            .iter()
            .filter(|(_, e)| e.on)
            .map(|(k, _)| k.as_str())
    }

    /// Whether nothing is ticked, neither music nor settings.
    pub fn is_empty(&self) -> bool {
        self.ticked().next().is_none() && self.kinds() == Switches::NONE
    }

    /// The ticked collections and lists, but those in `held` (a name
    /// conflict not answered yet). Neither those lists nor the unticked ones
    /// come along with a ticked collection.
    pub fn parts(&self, held: &BTreeSet<String>) -> Parts {
        let mut parts = Parts::default();
        for item in self.ticked().filter(|i| !held.contains(*i)) {
            if let Some(id) = item.strip_prefix(COLLECTION) {
                parts.collection_ids.insert(id.to_owned());
            } else if let Some(key) = item.strip_prefix(LIST) {
                parts.playlists.insert(key.to_owned());
            }
        }
        if !parts.collection_ids.is_empty() {
            let held = held.iter().filter_map(|i| i.strip_prefix(LIST));
            parts.without = held.map(str::to_owned).chain(self.unticked()).collect();
        }
        parts
    }

    /// The lists unticked by the person (by their sync key).
    fn unticked(&self) -> impl Iterator<Item = String> {
        let off = self.items.iter().filter(|(_, e)| !e.on);
        off.filter_map(|(k, _)| k.strip_prefix(LIST).map(str::to_owned))
    }

    /// The playlists of `s` that come along with a ticked collection and are
    /// not ticked themselves (by their sync key).
    pub fn along(&self, s: &Summary) -> BTreeSet<String> {
        let off: BTreeSet<String> = self.unticked().collect();
        let parents: BTreeMap<&str, &str> = s
            .lists
            .iter()
            .filter_map(|l| Some((l.key.as_str(), l.parent.as_deref()?)))
            .collect();
        s.lists
            .iter()
            .filter(|l| l.brought_by.iter().any(|id| self.on(&collection_item(id))))
            .filter(|l| !self.on(&list_item(&l.key)))
            .filter(|l| !within(&l.key, &off, |k| parents.get(k).copied()))
            .map(|l| l.key.clone())
            .collect()
    }

    /// The kinds of settings ticked.
    pub fn kinds(&self) -> Switches {
        let on = |k: &str| self.kinds.get(k).is_some_and(|e| e.on);
        Switches {
            mappings: on(MAPPINGS),
            kits: on(KITS),
            prefs: on(PREFS),
        }
    }

    /// Reads a pair, each register by itself: one this version cannot read
    /// is not there (never more than was ticked).
    fn from_value(v: &Value) -> Self {
        let entries =
            |name: &str| -> BTreeMap<String, Entry> { v.get(name).map_or_default(entries_of) };
        let answers = v
            .get("answers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, a)| {
                let answer = Answer::from_word(a.get("answer")?.as_str()?)?;
                let at = Clock::parse(a.get("at")?.as_str()?)?;
                let text = |name: &str| a.get(name).and_then(Value::as_str).map(str::to_owned);
                Some((
                    k.clone(),
                    Answered {
                        answer,
                        at,
                        from: text("from").unwrap_or_default(),
                        into: text("into").unwrap_or_default(),
                    },
                ))
            })
            .collect();
        Self {
            items: entries("items"),
            kinds: entries("kinds"),
            answers,
        }
    }

    fn to_value(&self) -> Value {
        let entries = |m: &BTreeMap<String, Entry>| -> serde_json::Map<String, Value> {
            m.iter().map(|(k, e)| (k.clone(), e.to_value())).collect()
        };
        let answers: serde_json::Map<String, Value> = self
            .answers
            .iter()
            .map(|(k, a)| {
                let v = json!({
                    "answer": a.answer.word(),
                    "at": a.at.text(),
                    "from": a.from,
                    "into": a.into,
                });
                (k.clone(), v)
            })
            .collect();
        json!({
            "items": entries(&self.items),
            "kinds": entries(&self.kinds),
            "answers": answers,
        })
    }
}

impl Serialize for Pair {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Pair {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::from_value(&Value::deserialize(d)?))
    }
}

/// The pairs of a summary, each read by itself: what cannot be read is not
/// there.
pub(crate) fn readable_pairs<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, Pair>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, p)| p.is_object())
        .map(|(k, p)| (k.clone(), Pair::from_value(p)))
        .collect())
}

/// Registers by key, each read by itself: one that cannot be read is not
/// there.
pub(crate) fn readable_entries<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, Entry>, D::Error> {
    Ok(entries_of(&Value::deserialize(d)?))
}

fn entries_of(v: &Value) -> BTreeMap<String, Entry> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, e)| Some((k.clone(), Entry::from_value(e)?)))
        .collect()
}

/// The tracks that left each collection, as a summary says it.
pub(crate) fn readable_left<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, BTreeMap<String, Entry>>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, e)| (k.clone(), entries_of(e)))
        .collect())
}

/// What kind of thing two same-named items are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    Collection,
    List,
}

/// Two different collections or lists with the same name, one on each
/// device, one of them ticked for the pair or coming along with a ticked
/// collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The ticked item, or the one that comes along.
    pub item: String,
    pub kind: ConflictKind,
    pub name: String,
    /// The id (collection) or key (list) of the one on this device, and of
    /// the one on the other.
    pub here: String,
    pub there: String,
}

impl Conflict {
    /// The id or key that stays when the two are merged: the smaller text,
    /// whichever device answers.
    pub fn survivor(&self) -> &str {
        self.here.as_str().min(self.there.as_str())
    }

    /// The id or key that goes into the survivor when the two are merged.
    pub fn goes(&self) -> &str {
        self.here.as_str().max(self.there.as_str())
    }

    /// The item id of `id` (a collection's identity or a list's key).
    pub fn item_of(&self, id: &str) -> String {
        match self.kind {
            ConflictKind::Collection => collection_item(id),
            ConflictKind::List => list_item(id),
        }
    }

    /// The item ids of the two.
    pub fn items(&self) -> [String; 2] {
        [self.item_of(&self.here), self.item_of(&self.there)]
    }

    /// Whether `other` is about the same two.
    fn is_about(&self, other: &Self) -> bool {
        (self.kind, &self.here, &self.there) == (other.kind, &other.here, &other.there)
    }

    /// The item id of the survivor.
    pub fn survivor_item(&self) -> String {
        self.item_of(self.survivor())
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The names of the folders above the list `key` in `s`, top first.
fn place(s: &Summary, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = s
        .lists
        .iter()
        .find(|l| l.key == key)
        .and_then(|l| l.parent.clone());
    // A broken tree never loops forever.
    while let Some(parent) = at.take().filter(|_| out.len() < 64) {
        let Some(l) = s.lists.iter().find(|l| l.key == parent) else {
            break;
        };
        out.push(l.name.trim().to_lowercase());
        at.clone_from(&l.parent);
    }
    out.reverse();
    out
}

fn is_folder(kind: Option<ListKind>) -> bool {
    kind == Some(ListKind::Folder)
}

/// The collection of `has` named like `id` in `named`, with another id.
fn namesake_collection(id: &str, named: &Summary, has: &Summary) -> Option<(String, String)> {
    let mine = named.collections.iter().find(|c| c.id == id)?;
    let other = has
        .collections
        .iter()
        .find(|c| !c.id.is_empty() && c.id != id && same_name(&c.name, &mine.name))?;
    Some((other.id.clone(), mine.name.clone()))
}

/// The list of `has` named like `key` in `named`, of the same family and in
/// folders of the same names, with another key.
fn namesake_list(key: &str, named: &Summary, has: &Summary) -> Option<(String, String)> {
    let mine = named.lists.iter().find(|l| l.key == key)?;
    let at = place(named, key);
    let other = has.lists.iter().find(|l| {
        l.key != key
            && same_name(&l.name, &mine.name)
            && is_folder(l.kind) == is_folder(mine.kind)
            && place(has, &l.key) == at
    })?;
    Some((other.key.clone(), mine.name.clone()))
}

/// The name conflicts of the pair, seen from this device (`here`: its
/// summary; `there`: the other's): each ticked item, and each playlist that
/// comes along with one, that one device has and the other lacks, while the
/// other has a different one of the same name. Answered items are not
/// conflicts any more, and the same two are one conflict.
pub fn conflicts(pair: &Pair, here: &Summary, there: &Summary) -> Vec<Conflict> {
    let mut out: Vec<Conflict> = Vec::new();
    let mut along = pair.along(here);
    along.extend(pair.along(there));
    let along: Vec<String> = along.iter().map(|k| list_item(k)).collect();
    let items = pair.ticked().chain(along.iter().map(String::as_str));
    for item in items.filter(|i| !pair.answers.contains_key(*i)) {
        let (kind, id) = if let Some(id) = item.strip_prefix(COLLECTION) {
            (ConflictKind::Collection, id)
        } else if let Some(key) = item.strip_prefix(LIST) {
            (ConflictKind::List, key)
        } else {
            continue;
        };
        let has = |s: &Summary| match kind {
            ConflictKind::Collection => s.collections.iter().any(|c| c.id == id),
            ConflictKind::List => s.lists.iter().any(|l| l.key == id),
        };
        let namesake = |named: &Summary, other: &Summary| match kind {
            ConflictKind::Collection => namesake_collection(id, named, other),
            ConflictKind::List => namesake_list(id, named, other),
        };
        let found = match (has(here), has(there)) {
            (true, false) => {
                namesake(here, there).map(|(other, name)| (id.to_owned(), other, name))
            }
            (false, true) => {
                namesake(there, here).map(|(other, name)| (other, id.to_owned(), name))
            }
            _ => None,
        };
        if let Some((here_id, there_id, name)) = found {
            let c = Conflict {
                item: item.to_owned(),
                kind,
                name,
                here: here_id,
                there: there_id,
            };
            let known = out.iter().any(|o| c.is_about(o));
            let answered = c.items().iter().any(|i| pair.answers.contains_key(i));
            if !known && !answered {
                out.push(c);
            }
        }
    }
    out
}

/// The items held back by `conflicts`: both of each.
pub fn held(conflicts: &[Conflict]) -> BTreeSet<String> {
    conflicts.iter().flat_map(Conflict::items).collect()
}

#[cfg(test)]
#[path = "pair_tests.rs"]
mod tests;
