//! How many block bytes moved with each peer, both ways and per folder,
//! since the engine started: counted on the block path with one atomic add
//! per message, read by the interface through
//! [`crate::engine::SyncEngine::transferred`] and
//! [`crate::engine::SyncEngine::transferred_by_folder`].

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::device_id::DeviceId;

/// The block bytes received from and sent to one peer, over every
/// connection with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transferred {
    pub received: u64,
    pub sent: u64,
}

/// The counters of one peer for one folder, shared by its connections.
#[derive(Debug, Default)]
pub(crate) struct PeerTraffic {
    received: AtomicU64,
    sent: AtomicU64,
}

impl PeerTraffic {
    pub(crate) fn add_received(&self, bytes: usize) {
        self.received.fetch_add(as_u64(bytes), Ordering::Relaxed);
    }

    pub(crate) fn add_sent(&self, bytes: usize) {
        self.sent.fetch_add(as_u64(bytes), Ordering::Relaxed);
    }

    fn read(&self) -> Transferred {
        Transferred {
            received: self.received.load(Ordering::Relaxed),
            sent: self.sent.load(Ordering::Relaxed),
        }
    }
}

fn as_u64(bytes: usize) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

/// Every peer's counters, folder by folder. The map is locked only when a
/// connection takes a folder up and when the interface reads; the block path
/// holds its folder's `Arc`.
#[derive(Debug, Default)]
pub(crate) struct Traffic {
    peers: Mutex<HashMap<DeviceId, BTreeMap<String, Arc<PeerTraffic>>>>,
}

impl Traffic {
    /// The counters of `peer` for `folder`, made the first time.
    pub(crate) fn of(&self, peer: DeviceId, folder: &str) -> Arc<PeerTraffic> {
        self.peers.lock().map_or_else(
            |_| Arc::new(PeerTraffic::default()),
            |mut map| {
                let folders = map.entry(peer).or_default();
                Arc::clone(folders.entry(folder.to_owned()).or_default())
            },
        )
    }

    /// What moved with `peer` so far, by folder (nothing for a peer never
    /// connected).
    pub(crate) fn by_folder(&self, peer: DeviceId) -> BTreeMap<String, Transferred> {
        self.peers
            .lock()
            .ok()
            .and_then(|map| {
                let folders = map.get(&peer)?;
                Some(folders.iter().map(|(f, t)| (f.clone(), t.read())).collect())
            })
            .unwrap_or_default()
    }

    /// What moved with `peer` so far, over every folder.
    pub(crate) fn read(&self, peer: DeviceId) -> Transferred {
        self.by_folder(peer)
            .values()
            .fold(Transferred::default(), |sum, t| Transferred {
                received: sum.received + t.received,
                sent: sum.sent + t.sent,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_add_up_per_peer_and_survive_a_new_connection() {
        let traffic = Traffic::default();
        let a = DeviceId::from_bytes([1; 32]);
        let b = DeviceId::from_bytes([2; 32]);
        assert_eq!(traffic.read(a), Transferred::default());
        let first = traffic.of(a, "x");
        first.add_received(100);
        first.add_sent(7);
        let again = traffic.of(a, "y");
        again.add_received(28);
        traffic.of(b, "x").add_sent(5);
        assert_eq!(
            traffic.read(a),
            Transferred {
                received: 128,
                sent: 7
            }
        );
        assert_eq!(
            traffic.read(b),
            Transferred {
                received: 0,
                sent: 5
            }
        );
        let folders = traffic.by_folder(a);
        assert_eq!((folders["x"].received, folders["x"].sent), (100, 7));
        assert_eq!((folders["y"].received, folders["y"].sent), (28, 0));
    }
}
