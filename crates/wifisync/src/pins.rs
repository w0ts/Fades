//! The devices this one trusts, by certificate fingerprint. Shared between
//! the running server or client and the app, which saves `to_json` after a
//! pairing and calls `forget` for "Forget this device".

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::identity::Fingerprint;

#[derive(Debug, Clone, Default)]
pub struct Pins(Arc<Mutex<BTreeMap<Fingerprint, String>>>);

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Stored {
    version: u32,
    devices: Vec<StoredDevice>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct StoredDevice {
    fingerprint: String,
    name: String,
}

impl Pins {
    pub fn new() -> Self {
        Self::default()
    }

    fn map(&self) -> MutexGuard<'_, BTreeMap<Fingerprint, String>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn add(&self, fingerprint: Fingerprint, name: &str) {
        self.map().insert(fingerprint, name.to_string());
    }

    /// "Forget this device": `true` when it was pinned.
    pub fn forget(&self, fingerprint: &Fingerprint) -> bool {
        self.map().remove(fingerprint).is_some()
    }

    pub fn contains(&self, fingerprint: &Fingerprint) -> bool {
        self.map().contains_key(fingerprint)
    }

    /// Each pinned device: its fingerprint and the name it gave.
    pub fn list(&self) -> Vec<(Fingerprint, String)> {
        self.map().iter().map(|(f, n)| (*f, n.clone())).collect()
    }

    pub fn to_json(&self) -> String {
        let stored = Stored {
            version: 1,
            devices: self
                .list()
                .into_iter()
                .map(|(f, name)| StoredDevice {
                    fingerprint: f.to_hex(),
                    name,
                })
                .collect(),
        };
        serde_json::to_string_pretty(&stored).unwrap_or_default()
    }

    /// Reads field by field: an entry that is not a fingerprint is skipped
    /// (and logged); a file that is not JSON gives no pins.
    pub fn from_json(text: &str) -> Self {
        let pins = Self::new();
        match serde_json::from_str::<Stored>(text) {
            Ok(stored) => {
                for d in stored.devices {
                    match Fingerprint::from_hex(&d.fingerprint) {
                        Some(f) => pins.add(f, &d.name),
                        None => log::warn!("wifisync: skipped a pin that is not a fingerprint"),
                    }
                }
            }
            Err(e) => log::warn!("wifisync: unreadable pins: {e}"),
        }
        pins
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(n: u8) -> Fingerprint {
        Fingerprint::from_bytes([n; 32])
    }

    #[test]
    fn add_forget_and_clones_share() {
        let a = Pins::new();
        let b = a.clone();
        a.add(fp(1), "Mac");
        assert!(b.contains(&fp(1)));
        assert!(b.forget(&fp(1)));
        assert!(!a.contains(&fp(1)));
        assert!(!a.forget(&fp(1)));
    }

    #[test]
    fn json_round_trips_and_reads_tolerantly() {
        let a = Pins::new();
        a.add(fp(7), "iPad");
        let back = Pins::from_json(&a.to_json());
        assert_eq!(back.list(), vec![(fp(7), "iPad".to_string())]);
        let odd = format!(
            r#"{{"version":9,"extra":1,"devices":[{{"fingerprint":"zz"}},{{"fingerprint":"{}","new_field":true}}]}}"#,
            fp(2).to_hex()
        );
        let tolerant = Pins::from_json(&odd);
        assert_eq!(tolerant.list(), vec![(fp(2), String::new())]);
        assert_eq!(Pins::from_json("not json").list(), Vec::new());
    }
}
