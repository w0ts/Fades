//! Which collection holds a track, by the collection's name: what a
//! smartlist rule on `COLLECTION` asks. Every collection is answerable,
//! switched on or not, by the same membership rule the lists use.
//!
//! A collection can also come from another device (Fades Sync sends the
//! collections a synced smart list names, with their members, since the
//! folders that define them are on that device): a track is in a
//! collection when this device's collection holds it or the one sent does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use fades_library::TrackRow;
use fades_library::smart::CollectionMembers;

use super::{Collections, Scope};

/// Each collection's name, folders and claim, worked out once for a pass
/// over the tracks, and the collections other devices sent.
#[derive(Debug, Clone, Default)]
pub struct CollectionScopes {
    each: Vec<(String, Vec<PathBuf>, Scope)>,
    synced: BTreeMap<String, BTreeSet<i64>>,
    /// The tracks another device added: never loose ones here.
    arrived: BTreeSet<i64>,
}

impl Collections {
    /// The scopes of every collection, for the smartlists' evaluation.
    pub fn scopes(&self) -> CollectionScopes {
        let each = self
            .list()
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let (folders, scope) = self.scope_for(&[i]);
                (c.name.clone(), folders, scope)
            })
            .collect();
        CollectionScopes {
            each,
            synced: BTreeMap::new(),
            arrived: BTreeSet::new(),
        }
    }
}

impl CollectionScopes {
    /// The names of the collections, in order (the editor's choices), then
    /// those only another device has.
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = self.each.iter().map(|(n, ..)| n.clone()).collect();
        for name in self.synced.keys() {
            if !out.iter().any(|n| n.eq_ignore_ascii_case(name.trim())) {
                out.push(name.clone());
            }
        }
        out
    }

    /// With the collections other devices sent: name and the rows of their
    /// members here.
    #[must_use]
    pub fn with_synced(mut self, synced: &BTreeMap<String, BTreeSet<i64>>) -> Self {
        self.synced.clone_from(synced);
        self
    }

    /// With the tracks another device added (their rows).
    #[must_use]
    pub fn with_arrived(mut self, arrived: &BTreeSet<i64>) -> Self {
        self.arrived.clone_from(arrived);
        self
    }
}

impl CollectionMembers for CollectionScopes {
    fn holds(&self, name: &str, track: &TrackRow) -> Option<bool> {
        let name = name.trim();
        let here = self
            .each
            .iter()
            .find(|(n, ..)| n.eq_ignore_ascii_case(name))
            .map(|(_, folders, scope)| {
                scope.holds_unclaimed(&track.path, folders, self.arrived.contains(&track.id))
            });
        let sent = self
            .synced
            .iter()
            .find(|(n, _)| n.trim().eq_ignore_ascii_case(name))
            .map(|(_, ids)| ids.contains(&track.id));
        match (here, sent) {
            (None, None) => None,
            (here, sent) => Some(here.unwrap_or(false) || sent.unwrap_or(false)),
        }
    }
}
