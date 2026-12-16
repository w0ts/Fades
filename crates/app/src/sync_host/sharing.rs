//! Sharing collections between the own devices, the rules: a collection is
//! shared with the devices ticked for it (on the device that has it); a
//! device lists what the others share with it as offers, and adds one with
//! the identity it has there, so both devices know it as the same
//! collection, whatever either names it. A device whose "Add what it
//! offers" is on (the own devices, unless switched off) has its offers
//! added by themselves, into the default folder. The newest name wins.
//! Nothing here deletes anything: an offer withdrawn, a collection
//! unticked or deleted on one side leaves the other side's as it is.

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::scope_file::SummaryCollection;
use fades_syncdata::{CollectionInfo, Takes};

use super::settings::{SyncDevice, SyncSettings};
use crate::collections::Collections;
use crate::received::destination::Base;

/// What one other device published of its collections, as this one reads
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Peer {
    /// Its ID.
    pub id: String,
    /// The name to show.
    pub name: String,
    /// Its collections as its summary lists them, when it arrived.
    pub collections: Option<Vec<SummaryCollection>>,
}

/// One collection another device offers this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    /// The device that offers it (ID) and its name.
    pub device: String,
    pub from: String,
    pub info: CollectionInfo,
    pub tracks: usize,
    pub bytes: u64,
}

/// Whether `d`'s offers are added by themselves: as set, else on (the
/// listed devices are the own ones).
pub(crate) fn adds_offers(d: &SyncDevice) -> bool {
    d.add_offers.unwrap_or(true)
}

/// Whether the pair with `d` shares the collection `id`.
pub(crate) fn pair_has(d: &SyncDevice, id: &str) -> bool {
    d.pair.on(&fades_syncdata::pair::collection_item(id))
}

/// The collections `peer` shares with this device (`own`, its ID), with
/// their counts.
pub(crate) fn shared_by(peer: &Peer, own: &str) -> Vec<Offer> {
    let Some(collections) = &peer.collections else {
        return Vec::new();
    };
    collections
        .iter()
        .filter(|c| !c.id.is_empty() && c.to.iter().any(|t| t == own))
        .map(|c| Offer {
            device: peer.id.clone(),
            from: peer.name.clone(),
            info: CollectionInfo {
                id: c.id.clone(),
                name: c.name.clone(),
                named: c.named,
                to: c.to.clone(),
            },
            tracks: c.tracks,
            bytes: c.bytes,
        })
        .collect()
}

/// What the other devices offer this one and it has not added nor
/// ignored: the collections they share with it, and those whose music came
/// anyway (`unadded`, by device ID: a device taken whole sends all), each
/// once.
pub(crate) fn offers(
    peers: &[Peer],
    own: &str,
    collections: &Collections,
    ignored: &[String],
    unadded: &BTreeMap<String, BTreeMap<String, CollectionInfo>>,
) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for peer in peers {
        let mut theirs = shared_by(peer, own);
        for info in unadded.get(&peer.id).into_iter().flat_map(BTreeMap::values) {
            if !theirs.iter().any(|o| o.info.id == info.id) {
                theirs.push(Offer {
                    device: peer.id.clone(),
                    from: peer.name.clone(),
                    info: info.clone(),
                    tracks: 0,
                    bytes: 0,
                });
            }
        }
        for offer in theirs {
            let id = offer.info.id.as_str();
            let known = collections.index_of_id(id).is_some()
                || ignored.iter().any(|i| i == id)
                || out.iter().any(|o| o.info.id == id);
            if !known {
                out.push(offer);
            }
        }
    }
    out
}

/// `collections` with the offers of the devices that add them by
/// themselves added, each into its folder (see `Base::folder_for`).
/// `None` when nothing is added.
pub(crate) fn auto_added(
    collections: &Collections,
    offers: &[Offer],
    settings: &SyncSettings,
    base: &Base,
) -> Option<Collections> {
    let mut next = collections.clone();
    for offer in offers {
        let from = settings
            .devices
            .iter()
            .find(|d| d.id == offer.device && !d.paused);
        let Some(from) = from else {
            continue;
        };
        let pairs = pair_has(from, &offer.info.id);
        let one = pairs
            .then(|| taken_over(&next, offer, base))
            .flatten()
            .or_else(|| {
                (pairs || adds_offers(from))
                    .then(|| added(&next, offer, base))
                    .flatten()
            });
        if let Some(one) = one {
            next = one;
        }
    }
    (&next != collections).then_some(next)
}

/// `collections` with one offer added, into its own folder; `None` when it
/// is there already.
pub(crate) fn added(collections: &Collections, offer: &Offer, base: &Base) -> Option<Collections> {
    let folder = base.folder_for(collections, &offer.info.name);
    let info = &offer.info;
    collections.adopted(&info.id, &info.name, info.named, folder)
}

/// `collections` with the offer of a collection the pair shares in the place
/// of the default one, when that is the empty one of a fresh install with
/// the same name (had it held anything, the two would be a name conflict).
fn taken_over(collections: &Collections, offer: &Offer, base: &Base) -> Option<Collections> {
    let info = &offer.info;
    let first = collections.list().first()?;
    if !collections.untouched_first()
        || !first.name.eq_ignore_ascii_case(info.name.trim())
        || collections.index_of_id(&info.id).is_some()
    {
        return None;
    }
    // Its own folder, not one beside it: it is that collection now.
    let folder = base.folder_of(first);
    collections
        .with_id_changed(&first.id, &info.id)?
        .with_folder(0, folder)
}

/// The names the other devices give the collections this one has too
/// (identity, name, when named), to follow the newest.
pub(crate) fn their_names(peers: &[Peer]) -> Vec<(String, String, u64)> {
    peers
        .iter()
        .filter_map(|p| p.collections.as_ref())
        .flatten()
        .filter(|c| !c.id.is_empty() && c.named > 0)
        .map(|c| (c.id.clone(), c.name.clone(), c.named))
        .collect()
}

/// The devices (names) whose Fades is too old to name its collections: a
/// summary with collections, none of them with an identity.
pub(crate) fn too_old(peers: &[Peer]) -> Vec<String> {
    peers
        .iter()
        .filter(|p| {
            p.collections
                .as_ref()
                .is_some_and(|s| !s.is_empty() && s.iter().all(|c| c.id.is_empty()))
        })
        .map(|p| p.name.clone())
        .collect()
}

/// The collections each device shares with this one that are added here
/// (by device ID): what this device takes of it beside its Music choice.
pub(crate) fn taken_shares(
    peers: &[Peer],
    own: &str,
    collections: &Collections,
) -> BTreeMap<String, BTreeSet<String>> {
    peers
        .iter()
        .map(|p| {
            let ids = shared_by(p, own)
                .into_iter()
                .map(|o| o.info.id)
                .filter(|id| collections.index_of_id(id).is_some())
                .collect();
            (p.id.clone(), ids)
        })
        .collect()
}

/// `takes` with the shared collections added here taken too, with their
/// audio, whatever the Music choice leaves out (a device taken whole takes
/// them already; one not chosen yet takes nothing).
pub(crate) fn with_shares(mut takes: Takes, shares: &BTreeMap<String, BTreeSet<String>>) -> Takes {
    for (id, local) in &mut takes {
        let Some(ids) = shares.get(id).filter(|ids| !ids.is_empty()) else {
            continue;
        };
        if local.held {
            continue;
        }
        let fades_syncdata::Scope::Parts(parts) = &mut local.scope else {
            continue;
        };
        if local.no_audio {
            // "None" takes nothing but the shares: no picks of its own.
            *parts = fades_syncdata::Parts::default();
            local.no_audio = false;
        }
        parts.collection_ids.extend(ids.iter().cloned());
    }
    takes
}

#[cfg(test)]
#[path = "sharing_tests.rs"]
mod tests;
