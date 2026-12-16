//! Sharing collections, the host's side (the rules are `sharing`): the
//! other devices' summaries read once per arrival, what they offer this
//! device, and what the app puts in its collections by itself (offers of
//! the devices whose "Add what it offers" is on, names that changed there,
//! folders that joined a collection).

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::{Summary, Takes};

use super::SyncHost;
use super::settings::SyncSettings;
use super::sharing::{self, Offer, Peer};
use crate::collections::Collections;

impl SyncHost {
    /// The summary device `id` published (this one's own included), read
    /// once per arrival.
    pub(crate) fn summary_of(&mut self, id: &str) -> Option<&Summary> {
        if !self.shared.contains_key(id) {
            let read = self.peer_summary(id).ok().flatten();
            self.shared.insert(id.to_owned(), read);
        }
        self.shared.get(id).and_then(Option::as_ref)
    }

    /// Each listed device's published collections (read again after a
    /// list arrived).
    pub(crate) fn shared_peers(&mut self, settings: &SyncSettings) -> Vec<Peer> {
        settings
            .devices
            .iter()
            .map(|d| Peer {
                id: d.id.clone(),
                name: self.name_of(&d.id, &d.name),
                collections: self.summary_of(&d.id).map(|s| s.collections.clone()),
            })
            .collect()
    }

    /// What the other devices offer this one now (see `sharing::offers`).
    pub(crate) fn offers_here(
        &mut self,
        settings: &SyncSettings,
        collections: &Collections,
    ) -> Vec<Offer> {
        let peers = self.shared_peers(settings);
        let own = self.own_text();
        // What a pair shares is on both devices, whatever was ignored once.
        let ignored: Vec<String> = settings
            .ignored
            .iter()
            .filter(|id| !settings.devices.iter().any(|d| sharing::pair_has(d, id)))
            .cloned()
            .collect();
        sharing::offers(&peers, &own, collections, &ignored, self.unadded())
    }

    /// The collections after what follows by itself: the offers of the
    /// devices that add them, the newest names, the folders music was
    /// placed in. `None` when nothing changes.
    pub(crate) fn follow_collections(
        &mut self,
        settings: &SyncSettings,
        collections: &Collections,
    ) -> Option<Collections> {
        // A merge answered on the other device comes first: the collection
        // that stays is this one's, not one to add.
        let followed = self.followed_pairs(settings);
        let settings = followed.as_ref().unwrap_or(settings);
        let mut next =
            Self::merged_collections(settings, collections).unwrap_or_else(|| collections.clone());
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

    /// What this device takes of each other one: what it is given, the
    /// collections shared with it that are added here, and whether what
    /// the two share is known the same on both.
    pub(crate) fn takes_now(&mut self, settings: &SyncSettings) -> Takes {
        let held = self.held_now(settings);
        let audio_here = self.audio_here();
        let mut takes = self.takes_chosen(settings);
        for d in &settings.devices {
            let settled = self.settled(d, &held);
            if let Some(local) = takes.get_mut(&d.id) {
                local.settled = settled;
                local.audio_here.clone_from(&audio_here);
            }
        }
        takes
    }

    fn takes_chosen(&mut self, settings: &SyncSettings) -> Takes {
        let Some(collections) = self.placing.collections.clone() else {
            return settings.takes();
        };
        let peers = self.shared_peers(settings);
        let shares: BTreeMap<String, BTreeSet<String>> =
            sharing::taken_shares(&peers, &self.own_text(), &collections);
        sharing::with_shares(settings.takes(), &shares)
    }
}
