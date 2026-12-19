//! What this device shares with each of the person's own devices: the
//! pair's one list (`fades_syncdata::pair`), the same on both devices. Each
//! device gives the other exactly the pair's ticked collections and lists
//! (and kinds of settings), so both share the same things both ways; the
//! device that receives takes what it is given (`fades_syncdata::given`). A
//! ticked collection brings the playlists that hold its tracks along.
//!
//! A ticked item in a name conflict is held: given by neither device until
//! one answers. Before both devices' summaries are here, no music is given:
//! a conflict cannot be told yet.
//!
//! Earlier versions kept a per-device choice here (`shared`) and on the
//! collections (`shared_with`): read, never carried over. Every pair starts
//! empty.

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::given::{Given, Gives};
use fades_syncdata::pair::{self, Pair};
use fades_syncdata::{ListKind, Parts, Scope, Summary, Switches};

use super::scope_edit::{Row, ScopeEdit};
use super::settings::{SyncDevice, SyncSettings};
use crate::collections::Collections;

/// What is held back of each device's pair (by its ID): the items in a name
/// conflict. A device missing here has no music given at all yet.
pub(crate) type Held = BTreeMap<String, BTreeSet<String>>;

/// The items of `pair` held back, from this device's summary and the
/// other's; `None` until both are here.
pub(crate) fn held(
    pair: &Pair,
    own: Option<&Summary>,
    theirs: Option<&Summary>,
) -> Option<BTreeSet<String>> {
    let (own, theirs) = (own?, theirs?);
    Some(pair::held(&pair::conflicts(pair, own, theirs)))
}

/// What device `d` is given: the pair's ticked items but those `held`
/// (`None`: no music yet), and its kinds of settings.
pub(crate) fn given(d: &SyncDevice, held: Option<&BTreeSet<String>>) -> Given {
    let parts = held.map_or_else(Parts::default, |held| d.pair.parts(held));
    Given {
        scope: Scope::Parts(parts),
        kinds: d.pair.kinds(),
    }
}

/// What this device gives each own device, by its directory name, as its
/// catalog file says it.
pub(crate) fn gives(settings: &SyncSettings, held: &Held) -> Gives {
    settings
        .devices
        .iter()
        .map(|d| {
            let dir = fades_syncdata::shard::device_dir(&d.id);
            (dir, given(d, held.get(&d.id)))
        })
        .collect()
}

/// The kinds of settings this device writes: those it shares with any own
/// device that takes part. The settings folder is one for every device, so
/// each device that receives passes over the kinds not given to it.
pub(crate) fn written(settings: &SyncSettings) -> Switches {
    settings
        .devices
        .iter()
        .filter(|d| settings.takes_part(d))
        .fold(Switches::NONE, |all, d| all.or(d.pair.kinds()))
}

/// The collections (by identity) shared with each device, by its ID: what
/// this device's summary says to the other ones (`SummaryCollection::to`),
/// so a device adds a shared collection it does not have yet. Not one a
/// name conflict holds back.
pub(crate) fn shared_collections(
    settings: &SyncSettings,
    held: &Held,
) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in &settings.devices {
        let Some(held) = held.get(&d.id) else {
            continue;
        };
        for id in d.pair.parts(held).collection_ids {
            out.entry(id).or_default().push(d.id.clone());
        }
    }
    out
}

/// The collections (by identity) ticked with each device, held back or
/// not: the mark in the left pane.
pub(crate) fn ticked_collections(settings: &SyncSettings) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in &settings.devices {
        for id in d
            .pair
            .ticked()
            .filter_map(|i| i.strip_prefix(pair::COLLECTION))
        {
            out.entry(id.to_owned()).or_default().push(d.id.clone());
        }
    }
    out
}

/// What brings a list that is not ticked itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum With {
    /// A ticked folder above it: it goes as long as the folder does.
    Folder,
    /// A ticked collection that has tracks of it: it brings no tracks of its
    /// own, and unticking it leaves it out.
    Collection,
}

/// One collection or list of the pair's block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    /// Its item id (see `pair`).
    pub item: String,
    pub name: String,
    /// `None`: a collection.
    pub kind: Option<ListKind>,
    pub depth: usize,
    /// Its tracks and their audio's size on this device and on the other,
    /// when it is there.
    pub here: Option<(usize, u64)>,
    pub there: Option<(usize, u64)>,
    pub on: bool,
    /// What brings it, when it is not ticked itself.
    pub with: Option<With>,
    /// A name conflict holds it back.
    pub held: bool,
}

impl Line {
    /// Its tracks and size: the larger of the two sides.
    pub fn size(&self) -> Option<(usize, u64)> {
        match (self.here, self.there) {
            (Some(h), Some(t)) => Some((h.0.max(t.0), h.1.max(t.1))),
            (h, t) => h.or(t),
        }
    }
}

/// The lines of a pair: both libraries' collections (this device's in
/// order, then those only the other has), then both libraries' lists as one
/// tree, each once. `own`: this library's summary; `theirs`: the other's.
pub(crate) fn lines(
    pair: &Pair,
    held: &BTreeSet<String>,
    collections: &Collections,
    own: &Summary,
    theirs: &Summary,
) -> Vec<Line> {
    // Of a shared collection, all that is there; else what the device's own
    // summary offers of it.
    let count = |s: &Summary, id: &str| {
        let offered = s.collections.iter().find(|c| c.id == id);
        let holds = s.holds.get(id).map(|h| (h.tracks, h.bytes));
        holds.or(offered.map(|c| (c.tracks, c.bytes)))
    };
    let line = |item: String, name: &str, kind, depth, here, there| Line {
        on: pair.on(&item),
        held: held.contains(&item),
        item,
        name: name.to_owned(),
        kind,
        depth,
        here,
        there,
        with: None,
    };
    // Not the empty collection of a fresh install.
    let shown = |i: usize, id: &str| {
        let holds = count(own, id).is_some_and(|(tracks, _)| tracks > 0);
        !collections.hidden_row(i, holds) || pair.on(&pair::collection_item(id))
    };
    let mut out: Vec<Line> = collections
        .list()
        .iter()
        .enumerate()
        .filter(|(i, c)| !c.id.is_empty() && shown(*i, &c.id))
        .map(|(_, c)| {
            let item = pair::collection_item(&c.id);
            let here = Some(count(own, &c.id).unwrap_or((0, 0)));
            line(item, &c.name, None, 0, here, count(theirs, &c.id))
        })
        .collect();
    for c in theirs.collections.iter().filter(|c| !c.id.is_empty()) {
        if collections.index_of_id(&c.id).is_none() {
            let item = pair::collection_item(&c.id);
            out.push(line(
                item,
                &c.name,
                None,
                0,
                None,
                Some((c.tracks, c.bytes)),
            ));
        }
    }
    let both = Summary::merged([own, theirs]);
    let size_in = |s: &Summary, key: &str| {
        s.lists
            .iter()
            .find(|l| l.key == key)
            .map(|l| (l.tracks, l.bytes))
    };
    let mut brought = pair.along(own);
    brought.extend(pair.along(theirs));
    // The depth of the ticked folder the rows are in, while they are.
    let mut folder: Option<usize> = None;
    for row in ScopeEdit::new(&both, Parts::default()).rows() {
        let Row::List {
            key,
            name,
            kind,
            depth,
            ..
        } = row
        else {
            continue;
        };
        folder = folder.filter(|f| depth > *f);
        let within = folder.is_some();
        let item = pair::list_item(&key);
        let ticked = pair.on(&item);
        let with = if within {
            Some(With::Folder)
        } else {
            brought.contains(&key).then_some(With::Collection)
        };
        if ticked && !within {
            folder = Some(depth);
        }
        let (here, there) = (size_in(own, &key), size_in(theirs, &key));
        out.push(Line {
            on: ticked || with.is_some(),
            with,
            ..line(item, &name, Some(kind), depth, here, there)
        });
    }
    out
}

/// What the ticked lines come to, "up to" (a track in two of them counts
/// twice): how many are ticked, their tracks and audio bytes. What comes
/// along counts with its collection.
pub(crate) fn total(lines: &[Line]) -> (usize, usize, u64) {
    lines
        .iter()
        .filter(|l| l.on && l.with.is_none())
        .fold((0, 0, 0), |(n, tracks, bytes), l| {
            let (t, b) = l.size().unwrap_or_default();
            (n + 1, tracks + t, bytes + b)
        })
}

impl SyncSettings {
    /// These settings with what this device and device `id` share changed.
    pub(crate) fn with_pair(&self, id: &str, change: impl Fn(&Pair) -> Pair) -> Self {
        let mut next = self.clone();
        for d in next.devices.iter_mut().filter(|d| d.id == id) {
            d.pair = change(&d.pair);
        }
        next
    }

    /// These settings with `item` ticked or unticked for the pair with
    /// device `id`, by this device (`own`, its ID) now.
    pub(crate) fn with_ticked(&self, id: &str, item: &str, on: bool, own: &str) -> Self {
        let now = crate::collections::now_ms();
        self.with_pair(id, |p| p.with_item(item, on, now, own))
    }

    /// These settings with the collection `id` unticked for every pair that
    /// shares it.
    pub(crate) fn with_collection_unticked(&self, id: &str, own: &str) -> Self {
        let item = pair::collection_item(id);
        self.devices
            .iter()
            .filter(|d| d.pair.on(&item))
            .fold(self.clone(), |s, d| s.with_ticked(&d.id, &item, false, own))
    }

    /// These settings with a kind of settings ticked or unticked for the
    /// pair with device `id`.
    pub(crate) fn with_kind_ticked(&self, id: &str, kind: &str, on: bool, own: &str) -> Self {
        let now = crate::collections::now_ms();
        self.with_pair(id, |p| p.with_kind(kind, on, now, own))
    }

    /// These settings with each device's pair folded with what the device
    /// published of it (`theirs`, by device ID); `None` when nothing
    /// changes.
    pub(crate) fn with_pairs_followed(&self, theirs: &BTreeMap<String, Pair>) -> Option<Self> {
        let mut next = self.clone();
        let mut changed = false;
        for d in &mut next.devices {
            let Some(other) = theirs.get(&d.id) else {
                continue;
            };
            let merged = d.pair.merged(other);
            if merged != d.pair {
                d.pair = merged;
                changed = true;
            }
        }
        changed.then_some(next)
    }
}

#[cfg(test)]
impl SyncSettings {
    /// Syncing on, and every collection of `collections` ticked with every
    /// own device listed: tests of two hosts.
    pub(crate) fn sharing_all(&self, collections: &Collections, own: &str) -> Self {
        let on = self.with_music(super::settings::Music::NoAudio);
        let ids: Vec<String> = on.devices.iter().map(|d| d.id.clone()).collect();
        ids.iter().fold(on, |all, id| {
            collections
                .list()
                .iter()
                .filter(|c| !c.id.is_empty())
                .fold(all, |s, c| {
                    s.with_ticked(id, &pair::collection_item(&c.id), true, own)
                })
        })
    }
}

#[cfg(test)]
#[path = "given_tests.rs"]
mod tests;
