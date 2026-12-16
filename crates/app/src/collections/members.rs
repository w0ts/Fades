//! Which tracks a set of collections holds together: the one rule the
//! browser's Collection list and an add-on's export follow.
//!
//! A set holds the tracks inside its collections' folders (and, with the
//! first collection, the loose ones), plus the tracks of the collections
//! other devices sent that go with it. A track a collection of another
//! device holds is in that one, not also loose in the first collection; a
//! track another device added is never a loose one.
//! Guest drives are not library tracks and never count here.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::Collections;

/// The id an add-on knows a collection only another device sent by.
const SYNCED: &str = "synced:";

/// One collection as an add-on sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionInfo {
    /// Stays the same while the collection lives.
    pub id: String,
    pub name: String,
    /// Ticked in the library.
    pub active: bool,
}

/// What a set of collections is made of: collections of this device (their
/// indices) and those other devices sent (their names).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picked {
    pub own: Vec<usize>,
    pub synced: Vec<String>,
}

impl Collections {
    /// The ids of `tracks` (id, path) the collections `picked` hold
    /// together; `synced`: the collections other devices sent (name and
    /// members); `arrived`: the tracks another device added, never loose
    /// ones here. `None` when they hold every track whatever its path.
    pub fn members_of<'a>(
        &self,
        picked: &Picked,
        synced: &BTreeMap<String, BTreeSet<i64>>,
        arrived: &BTreeSet<i64>,
        tracks: impl Iterator<Item = (i64, &'a str)>,
    ) -> Option<HashSet<i64>> {
        let (folders, scope) = self.scope_for(&picked.own);
        if synced.is_empty() && arrived.is_empty() {
            return scope.members(tracks, &folders);
        }
        let claimed: HashSet<i64> = synced.values().flatten().chain(arrived).copied().collect();
        let shown: HashSet<i64> = picked
            .synced
            .iter()
            .filter_map(|n| synced.get(n))
            .flatten()
            .copied()
            .collect();
        Some(
            tracks
                .filter(|&(id, path)| {
                    shown.contains(&id)
                        || scope.holds_unclaimed(path, &folders, claimed.contains(&id))
                })
                .map(|(id, _)| id)
                .collect(),
        )
    }

    /// The active collections, those other devices sent included (`synced`:
    /// their names): what the Collection list shows.
    pub fn active_picked(&self, synced: &[String]) -> Picked {
        Picked {
            own: self.active.clone(),
            synced: self
                .synced_active(synced)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }

    /// The collections in order, then those only another device sent
    /// (`synced`: their names), each with its id and whether it is on.
    pub fn infos(&self, synced: &[String]) -> Vec<CollectionInfo> {
        let own = self.list().iter().enumerate().map(|(i, c)| CollectionInfo {
            id: own_id(&c.id, i),
            name: c.name.clone(),
            active: self.is_active(i),
        });
        let sent = synced
            .iter()
            .filter(|n| self.namesake(n).is_none())
            .map(|n| CollectionInfo {
                id: format!("{SYNCED}{n}"),
                name: n.clone(),
                active: self.synced_on(n),
            });
        own.chain(sent).collect()
    }

    /// The collections `ids` name (ids of [`Collections::infos`]): a
    /// collection of this device brings the one of the same name other
    /// devices sent (`synced`: their names). Ids no longer known are left
    /// out.
    pub fn picked(&self, ids: &[String], synced: &[String]) -> Picked {
        let mut out = Picked::default();
        for (i, c) in self.list().iter().enumerate() {
            if ids.contains(&own_id(&c.id, i)) {
                out.own.push(i);
            }
        }
        for name in synced {
            let mine = self.namesake(name).is_some_and(|i| out.own.contains(&i));
            if mine || ids.contains(&format!("{SYNCED}{name}")) {
                out.synced.push(name.clone());
            }
        }
        out
    }

    /// The collection of this device named `name` (ignoring case).
    fn namesake(&self, name: &str) -> Option<usize> {
        let name = name.trim();
        self.list()
            .iter()
            .position(|c| c.name.trim().eq_ignore_ascii_case(name))
    }
}

/// A collection's id for an add-on: its identity, or its place while it has
/// none yet.
fn own_id(id: &str, index: usize) -> String {
    if id.is_empty() {
        format!("#{index}")
    } else {
        id.to_owned()
    }
}

#[cfg(test)]
mod tests;
