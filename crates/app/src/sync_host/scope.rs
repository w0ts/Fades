//! What this device takes from each other device, the app's side. The
//! rules are in `fades_syncdata::scope` (what a choice holds) and
//! `scope_file` (how it is applied, here, by the receiver); here the app
//! adds what only it knows: what smart lists match (their rules need the
//! collections) and each collection's members.
//!
//! - [`ScopeWork`] gives a round this library's catalog (published for the
//!   other devices' pickers, with each track's audio size) and this
//!   device's choices.
//! - [`full_catalog`] is the library as a choice sees it.

use std::collections::BTreeMap;

use fades_library::smart::{CollectionMembers as _, Context};
use fades_library::{Library, Query};
use fades_syncdata::scope_db;
use fades_syncdata::given::Gives;
use fades_syncdata::{Catalog, ListKind, ScopeSource, Takes};

use crate::collections::Collections;

/// The lists, with what the smart lists match, and the collections with
/// their members.
pub(crate) fn full_catalog(
    lib: &mut Library,
    collections: &Collections,
) -> Result<Catalog, String> {
    let mut catalog = scope_db::catalog(lib).map_err(|e| e.to_string())?;
    let uids = scope_db::track_uids(lib.sync_connection()).map_err(|e| e.to_string())?;
    let tracks = lib.tracks().map_err(|e| e.to_string())?;
    let scopes = collections.scopes();
    let cx = Context {
        collections: Some(&scopes),
        ..Context::default()
    };
    for list in catalog
        .lists
        .values_mut()
        .filter(|l| l.kind == ListKind::Smart)
    {
        let Some(query) = list.query.as_deref().and_then(|q| Query::parse(q).ok()) else {
            continue;
        };
        list.tracks = tracks
            .iter()
            .filter(|t| query.matches_in(t, &cx))
            .filter_map(|t| uids.get(&t.id).cloned())
            .collect();
    }
    // A track that came from another device belongs to the collection it has
    // there, not to the local one its file happens to sit in.
    let arrived: std::collections::BTreeSet<i64> =
        scope_db::synced_collections(lib.sync_connection())
            .map_err(|e| e.to_string())?
            .into_values()
            .flatten()
            .collect();
    for name in scopes.names() {
        let members = tracks
            .iter()
            .filter(|t| !arrived.contains(&t.id))
            .filter(|t| scopes.holds(&name, t) == Some(true))
            .filter_map(|t| uids.get(&t.id).cloned())
            .collect();
        catalog.collections.insert(name, members);
    }
    catalog.collection_info = collection_info(collections);
    Ok(catalog)
}

/// Each collection of this device's identity, name and the devices it is
/// shared with, as the catalog publishes them.
pub(crate) fn collection_info(collections: &Collections) -> Vec<fades_syncdata::CollectionInfo> {
    collections
        .list()
        .iter()
        .filter(|c| !c.id.is_empty())
        .map(|c| fades_syncdata::CollectionInfo {
            id: c.id.clone(),
            name: c.name.clone(),
            named: c.named,
            to: c.shared_with.clone(),
        })
        .collect()
}

/// What a round needs of the choices and the collections.
#[derive(Debug, Clone)]
pub(crate) struct ScopeWork {
    takes: Takes,
    collections: Collections,
    /// What this device gives each own device (see `given`).
    gives: Option<Gives>,
}

impl ScopeWork {
    /// `takes`: what this device takes of each other one (its Music choice
    /// and the shares added here, see `SyncHost::takes_now`).
    pub fn new(takes: Takes, collections: &Collections) -> Self {
        Self {
            takes,
            collections: collections.clone(),
            gives: None,
        }
    }

    /// The work with what this device gives each own device, published in
    /// its catalog file.
    #[must_use]
    pub fn giving(self, gives: Gives) -> Self {
        Self {
            gives: Some(gives),
            ..self
        }
    }
}

impl ScopeSource for ScopeWork {
    fn catalog(&self, lib: &mut Library) -> Result<(Catalog, BTreeMap<String, u64>), String> {
        let catalog = full_catalog(lib, &self.collections)?;
        let sizes = scope_db::audio_files(lib.sync_connection())
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(uid, _, bytes)| (uid, bytes))
            .collect();
        Ok((catalog, sizes))
    }

    fn takes(&self) -> Takes {
        self.takes.clone()
    }

    fn gives(&self) -> Option<Gives> {
        self.gives.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fades_library::NodeKind;

    use super::*;
    use crate::sync_host::settings::{SyncDevice, SyncSettings};

    fn library() -> Library {
        let mut lib = Library::open_in_memory().expect("lib");
        let conn = lib.sync_connection();
        for (path, uid) in [
            ("/music/gig/a.mp3", "ua"),
            ("/music/home/b.mp3", "ub"),
            ("fades-sync:uc", "uc"),
        ] {
            conn.execute(
                "INSERT INTO tracks (path, title, uid, filesize_kib) VALUES (?1, 'T', ?2, 2)",
                [path, uid],
            )
            .expect("track");
        }
        lib
    }

    fn collections() -> Collections {
        Collections::from_folders(vec![PathBuf::from("/music/home")])
            .created("Gig")
            .expect("created")
            .with_folder(1, PathBuf::from("/music/gig"))
            .expect("folder")
    }

    #[test]
    fn smart_lists_and_collections_are_filled_in_with_audio_sizes() {
        let mut lib = library();
        lib.create_node(
            None,
            NodeKind::Smartlist,
            "Gig only",
            Some(r#"$COLLECTION == "Gig""#),
        )
        .expect("smart");
        let work = ScopeWork::new(SyncSettings::default().takes(), &collections());
        let (catalog, sizes) = work.catalog(&mut lib).expect("catalog");
        let smart = catalog
            .lists
            .values()
            .find(|l| l.name == "Gig only")
            .expect("smart");
        assert_eq!(smart.tracks, ["ua".to_owned()].into());
        assert_eq!(smart.collections, ["Gig"]);
        assert_eq!(catalog.collections["Gig"], ["ua".to_owned()].into());
        assert_eq!(sizes.get("ua"), Some(&2048));
        assert!(!sizes.contains_key("uc"), "a stand-in has no audio here");
    }

    #[test]
    fn the_choices_are_this_devices_own() {
        let mut settings = SyncSettings::default();
        settings.devices.push(SyncDevice {
            id: "BBB".to_owned(),
            ..SyncDevice::default()
        });
        settings.devices.push(SyncDevice {
            id: "CCC".to_owned(),
            paused: true,
            ..SyncDevice::default()
        });
        let takes = ScopeWork::new(settings.takes(), &collections()).takes();
        assert!(takes["BBB"].held && takes["CCC"].held, "nothing chosen yet");
        let chosen = settings.with_music(crate::sync_host::settings::Music::All);
        let takes = ScopeWork::new(chosen.takes(), &collections()).takes();
        assert!(!takes["BBB"].held && takes["CCC"].held);
    }
}
