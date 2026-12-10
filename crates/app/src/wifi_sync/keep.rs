//! "Keep on this device" (Wi-Fi sync, stage 2): which playlists of a paired
//! computer have their audio brought over, what that comes to, and starting
//! the transfer. The choice is kept in the library (`remote_keep`); the
//! numbers are worked out from the pulled tables and the tracks found here
//! by identity, again after each pull, transfer or change of choice.

use std::collections::BTreeMap;

use fades_library::Library;
use fades_library::remote::{RemoteListing, RemoteNode};
use fades_wifisync::Fingerprint;

use super::WifiSync;
use super::audio::{self, Plan};

/// What a set of kept playlists comes to, for the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    /// Tracks still to bring over.
    pub tracks: usize,
    /// Tracks whose audio is here already.
    pub here: usize,
    /// Tracks whose size the computer did not say.
    pub unknown: usize,
    pub bytes: u64,
}

impl Summary {
    fn of(plan: &Plan) -> Self {
        Self {
            tracks: plan.items.len(),
            here: plan.here,
            unknown: plan.unknown,
            bytes: plan.bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Entry {
    Folder {
        name: String,
        depth: usize,
    },
    Playlist {
        key: String,
        name: String,
        smart: bool,
        depth: usize,
        /// `Some` while the playlist is kept.
        kept: Option<Summary>,
    },
}

/// A paired computer's playlists with the kept ones marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Computer {
    pub fingerprint: Fingerprint,
    pub name: String,
    pub entries: Vec<Entry>,
    /// All the kept playlists together (a track in two counts once).
    pub total: Summary,
}

/// The tree of `nodes` in screen order: folders and playlists by position,
/// a folder's content right after it.
fn walk(
    nodes: &[RemoteNode],
    parent: Option<&str>,
    depth: usize,
    out: &mut Vec<(usize, RemoteNode)>,
) {
    let mut kids: Vec<&RemoteNode> = nodes
        .iter()
        .filter(|n| n.parent_key.as_deref() == parent)
        .collect();
    kids.sort_by_key(|n| n.position);
    for node in kids {
        out.push((depth, node.clone()));
        if node.kind == "folder" && depth < 16 {
            walk(nodes, Some(&node.key), depth + 1, out);
        }
    }
}

fn listings_of(lib: &Library, device: &str, key: &str) -> Vec<RemoteListing> {
    let uids = lib.remote_playlist_uids(device, key).unwrap_or_default();
    lib.remote_tracks_of(device, &uids).unwrap_or_default()
}

/// The lists of the kept playlists of `device`, each with its listings.
fn kept_lists(lib: &Library, device: &str) -> Vec<(String, Vec<RemoteListing>)> {
    lib.remote_kept(device)
        .unwrap_or_default()
        .into_iter()
        .map(|key| {
            let listings = listings_of(lib, device, &key);
            (key, listings)
        })
        .collect()
}

/// The plan of everything kept from `device`.
pub(super) fn plan_kept(lib: &Library, device: &str) -> Plan {
    let lists = kept_lists(lib, device);
    audio::plan_of(lists.iter().map(|(_, l)| l.as_slice()))
}

/// Reads one computer's playlists and the numbers of the kept ones; `None`
/// while nothing of it was pulled.
fn computer_of(lib: &Library, fingerprint: Fingerprint, name: &str) -> Option<Computer> {
    let device = fingerprint.to_hex();
    lib.remote_complete(&device).ok().flatten()?;
    let nodes = lib.remote_playlists(&device).unwrap_or_default();
    let lists: BTreeMap<String, Vec<RemoteListing>> =
        kept_lists(lib, &device).into_iter().collect();
    let mut ordered = Vec::new();
    walk(&nodes, None, 0, &mut ordered);
    let entries = ordered
        .into_iter()
        .map(|(depth, node)| {
            if node.kind == "folder" {
                return Entry::Folder {
                    name: node.name,
                    depth,
                };
            }
            let kept = lists
                .get(&node.key)
                .map(|listings| Summary::of(&audio::plan_of([listings.as_slice()])));
            Entry::Playlist {
                smart: node.kind == "smartlist",
                key: node.key,
                name: node.name,
                depth,
                kept,
            }
        })
        .collect();
    let total = Summary::of(&audio::plan_of(lists.values().map(Vec::as_slice)));
    Some(Computer {
        fingerprint,
        name: name.to_owned(),
        entries,
        total,
    })
}

impl WifiSync {
    /// Runs `f` on this device's library: a connection of its own, or the
    /// shared one (tests).
    pub(super) fn with_library<T>(&self, f: impl FnOnce(&mut Library) -> T) -> Option<T> {
        match &self.config.library {
            super::LibrarySource::File(path) => Library::open(path).ok().map(|mut lib| f(&mut lib)),
            super::LibrarySource::Shared(lib) => Some(f(&mut lib
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner))),
        }
    }

    /// Reads the keep lists again when something changed them (once a frame at most).
    pub(super) fn refresh_keep(&mut self) {
        if !std::mem::take(&mut self.keep_dirty) {
            return;
        }
        let computers = self.store.computers.list();
        self.keep = self
            .with_library(|lib| {
                computers
                    .iter()
                    .filter_map(|(fp, name)| computer_of(lib, *fp, name))
                    .collect()
            })
            .unwrap_or_default();
    }

    /// The identities of this device's own tracks changed what is here.
    pub(super) fn mark_keep_stale(&mut self) {
        self.keep_dirty = true;
    }
}
