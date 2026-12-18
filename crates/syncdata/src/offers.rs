//! What the other devices bring to this one now, as their catalog files say:
//! whether a track that left a shared collection still comes through a
//! playlist or another collection.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::scope::{Catalog, Parts, Scope};
use crate::scope_file::{self, Takes};
use crate::shard;

/// What one device brings.
#[derive(Debug, Clone, Default)]
struct Offer {
    /// Its ID.
    device: String,
    /// Each collection's members, by its identity.
    collections: BTreeMap<String, BTreeSet<String>>,
    /// The tracks of everything else it gives.
    rest: BTreeSet<String>,
    /// The members of its collections that are not shared with this device.
    unshared: BTreeSet<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Offers(Vec<Offer>);

impl Offer {
    fn of(device: &str, catalog: Catalog, scope: &Scope) -> Self {
        let device = device.to_owned();
        let Scope::Parts(parts) = scope else {
            return Self {
                device,
                rest: catalog.tracks,
                ..Self::default()
            };
        };
        let members = |id: &String| Some((id.clone(), catalog.members_of_id(id)?.clone()));
        let rest = Scope::Parts(Parts {
            collection_ids: BTreeSet::new(),
            ..parts.clone()
        });
        let kept = catalog
            .collection_info
            .iter()
            .filter(|c| !parts.collection_ids.contains(&c.id));
        Self {
            device,
            collections: parts.collection_ids.iter().filter_map(members).collect(),
            rest: catalog.resolve(&rest).tracks,
            unshared: kept
                .filter_map(|c| catalog.collections.get(&c.name))
                .flatten()
                .cloned()
                .collect(),
        }
    }
}

impl Offers {
    /// What the listed devices bring to `own` (its ID), read in the library
    /// folder `root`. One whose file is not here brings nothing.
    pub fn read(root: &Path, own: &str, takes: &Takes) -> Self {
        let agreed = scope_file::agreed(root, own, takes);
        let offers = agreed.iter().filter(|(_, l)| !l.held && !l.no_audio);
        Self(
            offers
                .filter_map(|(id, local)| {
                    let published = scope_file::read(root, &shard::device_dir(id)).ok()??;
                    Some(Offer::of(id, published.catalog, &local.scope))
                })
                .collect(),
        )
    }

    /// Whether one brings `uid`, other than as a member of the collections
    /// `left`, which it left.
    pub fn bring(&self, uid: &str, left: &BTreeSet<String>) -> bool {
        self.0.iter().any(|o| {
            let mut others = o.collections.iter().filter(|(id, _)| !left.contains(*id));
            o.rest.contains(uid) || others.any(|(_, members)| members.contains(uid))
        })
    }

    /// The device (its ID) that shares `uid` in the collection `id`.
    pub fn sharing(&self, uid: &str, id: &str) -> Option<&str> {
        let has = |o: &&Offer| o.collections.get(id).is_some_and(|m| m.contains(uid));
        self.0.iter().find(has).map(|o| o.device.as_str())
    }

    /// Whether `uid`, a track another device added, is no track of the shared
    /// collection `id`: a device sharing it has the track in a collection
    /// that is not shared with this one, and none has it in this one.
    pub fn only_unshared(&self, uid: &str, id: &str) -> bool {
        let mut sharing = self
            .0
            .iter()
            .filter_map(|o| Some((o, o.collections.get(id)?)));
        let unshared = sharing.clone().any(|(o, _)| o.unshared.contains(uid));
        unshared && !sharing.any(|(_, members)| members.contains(uid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scope::{CatalogList, CollectionInfo};

    fn set(uids: &[&str]) -> BTreeSet<String> {
        uids.iter().map(|u| (*u).to_owned()).collect()
    }

    #[test]
    fn a_track_still_comes_through_a_playlist_or_another_collection() {
        let info = |id: &str| CollectionInfo {
            id: id.to_owned(),
            name: id.to_uppercase(),
            ..CollectionInfo::default()
        };
        let catalog = Catalog {
            lists: [(
                "p".to_owned(),
                CatalogList {
                    key: "p".to_owned(),
                    tracks: set(&["u1"]),
                    ..CatalogList::default()
                },
            )]
            .into(),
            collections: [
                ("C".to_owned(), set(&["u1", "u2", "u3"])),
                ("D".to_owned(), set(&["u3"])),
                ("E".to_owned(), set(&["u4"])),
            ]
            .into(),
            collection_info: vec![info("c"), info("d"), info("e")],
            tracks: set(&["u1", "u2", "u3", "u4"]),
        };
        let parts = Scope::Parts(Parts {
            collection_ids: set(&["c", "d"]),
            playlists: set(&["p"]),
            ..Parts::default()
        });
        let offers = Offers(vec![Offer::of("MAC", catalog, &parts)]);
        let left = set(&["c"]);
        assert!(offers.bring("u1", &left), "in the playlist");
        assert!(!offers.bring("u2", &left), "only where it left");
        assert!(offers.bring("u2", &set(&[])));
        assert!(offers.bring("u3", &left), "in the other collection");
        assert!(!offers.bring("u3", &set(&["c", "d"])));
        assert!(!offers.bring("u4", &left), "not shared");
        assert_eq!(offers.sharing("u2", "c"), Some("MAC"));
        assert_eq!(offers.sharing("u2", "d"), None);
        assert_eq!(offers.sharing("u4", "e"), None, "not shared");
        assert!(offers.only_unshared("u4", "c"));
        assert!(!offers.only_unshared("u1", "c"), "a member");
        assert!(!offers.only_unshared("u3", "c"), "of two shared ones");
        assert!(!offers.only_unshared("u9", "c"), "in no collection there");
        assert!(!offers.only_unshared("u4", "e"), "nothing is said of it");
    }
}
