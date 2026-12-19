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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use fades_library::smart::{CollectionMembers as _, Context};
use fades_library::{Library, Query};
use fades_syncdata::given::Gives;
use fades_syncdata::scope_db;
use fades_syncdata::{Catalog, ListKind, ScopeSource, Summary, Takes};

use super::leaving;
use crate::collections::Collections;

/// The collections (by identity) shared with each own device (their IDs).
pub(crate) type SharedTo = BTreeMap<String, Vec<String>>;

/// The lists, with what the smart lists match, and the collections with
/// their members. `shared`: whom each collection is shared with; `wanted`:
/// what those devices want back of it.
pub(crate) fn full_catalog(
    lib: &mut Library,
    collections: &Collections,
    (shared, wanted): (&SharedTo, &WantedBack),
) -> Result<Catalog, String> {
    let mut catalog = scope_db::catalog(lib).map_err(|e| e.to_string())?;
    let uids = scope_db::track_uids(lib.sync_connection()).map_err(|e| e.to_string())?;
    let tracks = lib.tracks().map_err(|e| e.to_string())?;
    // A track that came from another device belongs to the collection it has
    // there, not to the local one its file happens to sit in; and it is
    // never one of this device's own, even once no device sends it any
    // more (whoever sent it, listed or not).
    let mut arrived = fades_syncdata::arrived::arrived_tracks(lib.sync_connection())
        .map_err(|e| e.to_string())?;
    let scopes = collections.scopes().with_arrived(&arrived);
    let places = fades_syncdata::place_db::elsewhere(lib.sync_connection(), None)
        .map_err(|e| e.to_string())?;
    let cx = Context {
        collections: Some(&scopes),
        places: Some(&places),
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
    arrived.extend(
        scope_db::synced_collections(lib.sync_connection())
            .map_err(|e| e.to_string())?
            .into_values()
            .flatten(),
    );
    let untouched = collections.untouched_first()
        && shared
            .get(&collections.list()[0].id)
            .is_none_or(Vec::is_empty);
    let mut all: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (i, name) in scopes.names().into_iter().enumerate() {
        // One that arrived is offered again where another device lost it.
        let wanted = collections.list().get(i).and_then(|c| wanted.get(&c.id));
        let offered = |id: &i64| {
            !arrived.contains(id)
                || wanted.is_some_and(|w| uids.get(id).is_some_and(|uid| w.contains(uid)))
        };
        let here: Vec<i64> = tracks
            .iter()
            .filter(|t| scopes.holds(&name, t) == Some(true))
            .map(|t| t.id)
            .collect();
        let uid = |id: &i64| uids.get(id).cloned();
        all.insert(name.clone(), here.iter().filter_map(uid).collect());
        let offers = here.iter().filter(|id| offered(id));
        let members: BTreeSet<String> = offers.filter_map(uid).collect();
        // The empty collection of a fresh install is nothing to share, nor
        // one of the same name as another device's.
        if i == 0 && untouched && members.is_empty() {
            continue;
        }
        catalog.collections.insert(name, members);
    }
    catalog.collection_info = collection_info(collections, shared)
        .into_iter()
        .filter(|c| catalog.collections.contains_key(&c.name))
        .collect();
    Ok(catalog.with_brought(&all))
}

/// Each collection of this device's identity, name and the devices it is
/// shared with, as the catalog publishes them.
pub(crate) fn collection_info(
    collections: &Collections,
    shared: &SharedTo,
) -> Vec<fades_syncdata::CollectionInfo> {
    collections
        .list()
        .iter()
        .filter(|c| !c.id.is_empty())
        .map(|c| fades_syncdata::CollectionInfo {
            id: c.id.clone(),
            name: c.name.clone(),
            named: c.named,
            to: shared.get(&c.id).cloned().unwrap_or_default(),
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
    /// Whom each collection is shared with.
    shared: SharedTo,
    /// What the summary says besides the lists: the pairs, whether this
    /// device syncs, what waits for space (see `SyncHost::summary_extras`).
    extras: Summary,
    /// The tracks other own devices want back, by shared collection.
    wanted: WantedBack,
    /// Following the tracks that left a shared collection, when files may
    /// move.
    leave: Option<leaving::Job>,
    /// What following them found and did, for the summary and the app.
    left: LeftHere,
}

/// The tracks (identities) other own devices want back of each shared
/// collection (its identity), whoever added them.
pub(crate) type WantedBack = BTreeMap<String, BTreeSet<String>>;

/// What a round's look at the shared collections did, read by the host once
/// the round ends.
pub(crate) type LeftHere = Arc<Mutex<leaving::Done>>;

impl ScopeWork {
    /// `takes`: what this device takes of each other one (its Music choice
    /// and the shares added here, see `SyncHost::takes_now`).
    pub fn new(takes: Takes, collections: &Collections) -> Self {
        Self {
            takes,
            collections: collections.clone(),
            gives: None,
            shared: SharedTo::new(),
            extras: Summary::default(),
            wanted: WantedBack::new(),
            leave: None,
            left: LeftHere::default(),
        }
    }

    /// The work following what left the shared collections; what it did is
    /// put in `left`.
    #[must_use]
    pub fn leaving(self, job: leaving::Job, left: &LeftHere) -> Self {
        Self {
            leave: Some(job),
            left: Arc::clone(left),
            ..self
        }
    }

    /// The work with what this device gives each own device, published in
    /// its catalog file, and whom each collection is shared with.
    #[must_use]
    pub fn giving(self, gives: Gives, shared: SharedTo) -> Self {
        Self {
            gives: Some(gives),
            shared,
            ..self
        }
    }

    /// The work offering again what other own devices want back.
    #[must_use]
    pub fn offering(self, wanted: WantedBack) -> Self {
        Self { wanted, ..self }
    }

    /// The work with what the summary says besides the lists.
    #[must_use]
    pub fn telling(self, extras: Summary) -> Self {
        Self { extras, ..self }
    }
}

impl ScopeSource for ScopeWork {
    fn catalog(&self, lib: &mut Library) -> Result<(Catalog, BTreeMap<String, u64>), String> {
        let mut collections = None;
        let mut out = WantedBack::new();
        if let Some(job) = &self.leave {
            let done = leaving::run(lib, &self.collections, job)?;
            collections = self.collections.with_left_folders(done.folders.iter());
            out.clone_from(&done.out);
            *self.left.lock().unwrap_or_else(PoisonError::into_inner) = done;
        }
        let collections = collections.as_ref().unwrap_or(&self.collections);
        let mut catalog = full_catalog(lib, collections, (&self.shared, &self.wanted))?;
        for (id, uids) in &out {
            let name = collections
                .index_of_id(id)
                .map(|i| &collections.list()[i].name);
            if let Some(members) = name.and_then(|n| catalog.collections.get_mut(n)) {
                members.retain(|uid| !uids.contains(uid));
            }
        }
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

    fn summary(&self, summary: Summary) -> Summary {
        let left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        Summary {
            holds: left.holds.clone(),
            left: left.left.clone(),
            asks: left
                .asks
                .iter()
                .map(|(id, a)| (id.clone(), a.tracks.len()))
                .collect(),
            wants: left.wants.clone(),
            pairs: self.extras.pairs.clone(),
            off: self.extras.off,
            paused: self.extras.paused.clone(),
            waiting: self.extras.waiting.clone(),
            ..summary
        }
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

    /// Its folder has that name on the other device only.
    #[test]
    fn a_file_path_list_counts_the_tracks_filed_elsewhere_here() {
        let mut lib = library();
        lib.create_node(
            None,
            NodeKind::Smartlist,
            "Ingrid",
            Some(r#"$FILEPATH % "Ingrid""#),
        )
        .expect("smart");
        let conn = lib.sync_connection();
        fades_syncdata::db::install(conn).expect("install");
        conn.execute(
            "INSERT INTO sync_places (source, uid, place) VALUES ('MAC', 'ua', '(ingrid)/A.mp3')",
            [],
        )
        .expect("place");
        let work = ScopeWork::new(SyncSettings::default().takes(), &collections());
        let (catalog, _) = work.catalog(&mut lib).expect("catalog");
        let list = catalog.lists.values().find(|l| l.name == "Ingrid");
        assert_eq!(list.expect("smart").tracks, ["ua".to_owned()].into());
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
