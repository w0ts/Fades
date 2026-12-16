//! Sharing collections, the host's side (the rules are `sharing`): the
//! other devices' summaries read once per arrival, what they offer this
//! device, and what the app puts in its collections by itself (offers of
//! the devices whose "Add what it offers" is on, names that changed there,
//! folders that joined a collection).

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::Takes;

use super::SyncHost;
use super::settings::SyncSettings;
use super::sharing::{self, Offer, Peer};
use crate::collections::Collections;

impl SyncHost {
    /// Each listed device's published collections (read again after a
    /// list arrived).
    pub(crate) fn shared_peers(&mut self, settings: &SyncSettings) -> Vec<Peer> {
        let mut cache = std::mem::take(&mut self.shared);
        let out = settings
            .devices
            .iter()
            .map(|d| {
                let collections = cache
                    .entry(d.id.clone())
                    .or_insert_with(|| {
                        let summary = self.peer_summary(&d.id).ok().flatten();
                        summary.map(|s| s.collections)
                    })
                    .clone();
                Peer {
                    id: d.id.clone(),
                    name: self.name_of(&d.id, &d.name),
                    collections,
                }
            })
            .collect();
        self.shared = cache;
        out
    }

    /// This device's ID as text (empty before it has one).
    fn own_text(&self) -> String {
        self.device_id()
            .map_or_else(String::new, |id| id.to_string())
    }

    /// What the other devices offer this one now (see `sharing::offers`).
    pub(crate) fn offers_here(
        &mut self,
        settings: &SyncSettings,
        collections: &Collections,
    ) -> Vec<Offer> {
        let peers = self.shared_peers(settings);
        let own = self.own_text();
        sharing::offers(&peers, &own, collections, &settings.ignored, self.unadded())
    }

    /// The collections after what follows by itself: the offers of the
    /// devices that add them, the newest names, the folders music was
    /// placed in. `None` when nothing changes.
    pub(crate) fn follow_collections(
        &mut self,
        settings: &SyncSettings,
        collections: &Collections,
    ) -> Option<Collections> {
        let mut next = collections.clone();
        if let Some(joined) = self.joined_folders(&next) {
            next = joined;
        }
        if !settings.devices.is_empty() {
            let offers = self.offers_here(settings, &next);
            let root = self.config.received_root.clone();
            if let Some(added) = sharing::auto_added(&next, &offers, settings, &root) {
                next = added;
            }
            let peers = self.shared_peers(settings);
            if let Some(named) = next.with_names_followed(&sharing::their_names(&peers)) {
                next = named;
            }
        }
        (&next != collections).then_some(next)
    }

    /// The listed devices whose Fades is too old to name its collections:
    /// their music waits, playable, until it is updated there.
    pub(crate) fn update_wanted(&mut self, settings: &SyncSettings) -> Vec<String> {
        let mut names: BTreeSet<String> = sharing::too_old(&self.shared_peers(settings))
            .into_iter()
            .collect();
        names.extend(self.too_old().iter().cloned());
        names.into_iter().collect()
    }

    /// What the device `id` shares with this one, added here or not.
    pub(crate) fn shared_here(&mut self, settings: &SyncSettings, id: &str) -> Vec<Offer> {
        let peers = self.shared_peers(settings);
        let own = self.own_text();
        peers
            .iter()
            .find(|p| p.id == id)
            .map_or_else(Vec::new, |p| sharing::shared_by(p, &own))
    }

    /// Where the folders of collections other devices share are made.
    pub(crate) fn received_root(&self) -> &std::path::Path {
        &self.config.received_root
    }

    /// What this device takes of each other one: its Music choice, and the
    /// collections shared with it that are added here.
    pub(crate) fn takes_now(&mut self, settings: &SyncSettings) -> Takes {
        let Some(collections) = self.placing.collections.clone() else {
            return settings.takes();
        };
        let peers = self.shared_peers(settings);
        let shares: BTreeMap<String, BTreeSet<String>> =
            sharing::taken_shares(&peers, &self.own_text(), &collections);
        sharing::with_shares(settings.takes(), &shares)
    }
}
