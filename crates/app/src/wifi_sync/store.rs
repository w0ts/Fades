//! What Wi-Fi sync keeps between runs, in `wifi-sync.json` beside the settings
//! file: this device's identity (a private key: never logged, never in the
//! settings or the library), the people who sent this device something, the
//! devices it blocked, and the address each sender was last
//! seen at. Read field by field, so a file written by an earlier or a later
//! version loads what it can.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fades_wifisync::{Fingerprint, Identity, Pins};
use serde_json::{Map, Value};

const VERSION: u32 = 1;

/// Where the file is: beside the settings file, so `FADES_SETTINGS` moves it
/// too.
pub(crate) fn path() -> PathBuf {
    crate::prefs::settings_path().with_file_name("wifi-sync.json")
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Store {
    /// Made the first time it is needed, not at the start of the app.
    pub identity: Option<Identity>,
    /// The devices this one trusts for an offer it accepted (the people
    /// who sent it something).
    pub computers: Pins,
    /// Where each computer (fingerprint, hex) was last reached: `host:port`.
    pub addresses: BTreeMap<String, String>,
    /// Send and accept: which of `computers` are people who sent this
    /// device something (fingerprints, hex) and not computers of this
    /// person's own.
    pub givers: BTreeSet<String>,
    /// Devices this one will not hear from again (fingerprint, name).
    pub blocked: Vec<(Fingerprint, String)>,
    /// The collection last picked for each sender's music (fingerprint,
    /// hex → collection name): offered first the next time.
    pub collections: BTreeMap<String, String>,
}

impl Store {
    /// The identity, made now when there is none yet.
    pub fn identity(&mut self) -> Result<Identity, String> {
        if let Some(identity) = &self.identity {
            return Ok(identity.clone());
        }
        let identity = Identity::generate().map_err(|e| e.to_string())?;
        self.identity = Some(identity.clone());
        Ok(identity)
    }

    /// Reads the file; a missing or unreadable one gives an empty store, and
    /// a field that cannot be read is left out without losing the others.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> Self {
        let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(text) else {
            log::warn!("wifi sync: the stored state is not readable, starting empty");
            return Self::default();
        };
        let identity = fields.get("identity").and_then(|v| {
            Identity::from_json(&v.to_string())
                .map_err(|e| log::warn!("wifi sync: the stored identity is unusable: {e}"))
                .ok()
        });
        let pins = |key: &str| {
            fields
                .get(key)
                .map_or_else(Pins::new, |v| Pins::from_json(&v.to_string()))
        };
        let addresses = fields
            .get("addresses")
            .and_then(Value::as_object)
            .map_or_default(|map| {
                map.iter()
                    .filter(|(fp, _)| Fingerprint::from_hex(fp).is_some())
                    .filter_map(|(fp, at)| Some((fp.clone(), at.as_str()?.to_owned())))
                    .collect()
            });
        // `guests`, `shared_playlists` and `shared_mappings` of the earlier
        // standing-guest design and the `allowed` devices of the earlier
        // own-device sync are not read, and are gone from the file at
        // its next save.
        let blocked = fields
            .get("blocked")
            .and_then(Value::as_array)
            .map_or_default(|list| {
                list.iter()
                    .filter_map(|entry| {
                        let fp = Fingerprint::from_hex(entry.get("fingerprint")?.as_str()?)?;
                        let name = entry
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        Some((fp, name.to_owned()))
                    })
                    .collect()
            });
        let collections = fields
            .get("collections")
            .and_then(Value::as_object)
            .map_or_default(|map| {
                map.iter()
                    .filter(|(fp, _)| Fingerprint::from_hex(fp).is_some())
                    .filter_map(|(fp, name)| Some((fp.clone(), name.as_str()?.to_owned())))
                    .collect()
            });
        let texts = |key: &str, keep: fn(&str) -> bool| -> BTreeSet<String> {
            fields
                .get(key)
                .and_then(Value::as_array)
                .map_or_default(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|t| keep(t))
                        .map(str::to_owned)
                        .collect()
                })
        };
        Self {
            identity,
            computers: pins("computers"),
            addresses,
            givers: texts("givers", |t| Fingerprint::from_hex(t).is_some()),
            blocked,
            collections,
        }
    }

    pub fn to_json(&self) -> String {
        let as_value = |text: String| serde_json::from_str(&text).unwrap_or(Value::Null);
        let mut fields = Map::new();
        fields.insert("version".into(), VERSION.into());
        if let Some(identity) = &self.identity {
            fields.insert("identity".into(), as_value(identity.to_json()));
        }
        fields.insert("computers".into(), as_value(self.computers.to_json()));
        fields.insert(
            "addresses".into(),
            Value::Object(
                self.addresses
                    .iter()
                    .map(|(fp, at)| (fp.clone(), Value::String(at.clone())))
                    .collect(),
            ),
        );
        let list =
            |set: &BTreeSet<String>| Value::Array(set.iter().cloned().map(Value::String).collect());
        fields.insert("givers".into(), list(&self.givers));
        fields.insert(
            "blocked".into(),
            Value::Array(
                self.blocked
                    .iter()
                    .map(|(fp, name)| {
                        serde_json::json!({ "fingerprint": fp.to_hex(), "name": name })
                    })
                    .collect(),
            ),
        );
        fields.insert(
            "collections".into(),
            Value::Object(
                self.collections
                    .iter()
                    .map(|(fp, name)| (fp.clone(), Value::String(name.clone())))
                    .collect(),
            ),
        );
        serde_json::to_string_pretty(&Value::Object(fields)).unwrap_or_default()
    }

    /// Writes the file for its owner only, through a temporary file so a
    /// crash never leaves half of it.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("json.part");
        write_private(&temporary, &self.to_json())?;
        std::fs::rename(&temporary, path)
    }
}

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(text.as_bytes())
}

#[cfg(not(unix))]
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(n: u8) -> Fingerprint {
        Fingerprint::from_bytes([n; 32])
    }

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fades-wifi-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_file_is_an_empty_store_with_no_identity() {
        let dir = folder("missing");
        let store = Store::load(&dir.join("wifi-sync.json"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(store.identity.is_none());
        assert_eq!(store.computers.list(), Vec::new());
    }

    #[test]
    fn identity_pins_and_addresses_round_trip_and_the_file_is_private() {
        let dir = folder("round");
        let file = dir.join("wifi-sync.json");
        let mut store = Store::default();
        let identity = store.identity().unwrap();
        store.computers.add(fp(2), "Studio Mac");
        store
            .addresses
            .insert(fp(2).to_hex(), "192.168.1.9:4000".into());
        store.save(&file).unwrap();

        let back = Store::load(&file);
        assert_eq!(back.identity.unwrap().fingerprint(), identity.fingerprint());
        assert_eq!(
            back.computers.list(),
            vec![(fp(2), "Studio Mac".to_string())]
        );
        assert_eq!(back.addresses[&fp(2).to_hex()], "192.168.1.9:4000");
        assert!(
            !dir.join("wifi-sync.json.part").exists(),
            "no temporary left"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "the key is for its owner only");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_older_or_odd_file_loads_field_by_field() {
        // Only pins, an unknown field, an address of nothing, a broken identity.
        let text = format!(
            r#"{{"version":9,"future":true,"identity":{{"key_pkcs8_b64":"AAAA"}},
                "allowed":{{"devices":[{{"fingerprint":"{}","name":"iPad"}}]}},
                "addresses":{{"nope":"1.2.3.4:5","{}":"10.0.0.2:77","{}":4}}}}"#,
            fp(3).to_hex(),
            fp(4).to_hex(),
            fp(5).to_hex(),
        );
        let store = Store::from_json(&text);
        assert!(
            store.identity.is_none(),
            "a broken key is dropped, not trusted"
        );
        assert_eq!(store.computers.list().len(), 0);
        assert_eq!(store.addresses.len(), 1);
        assert_eq!(store.addresses[&fp(4).to_hex()], "10.0.0.2:77");
        assert_eq!(Store::from_json("not json").computers.list().len(), 0);
        assert!(Store::from_json("[1,2]").identity.is_none());
    }

    #[test]
    fn givers_and_the_blocked_list_round_trip_and_the_old_standing_guest_fields_are_dropped() {
        let mut store = Store::default();
        store.givers.insert(fp(2).to_hex());
        store.blocked.push((fp(5), "Spammer".into()));
        store.collections.insert(fp(2).to_hex(), "Friends".into());
        let back = Store::from_json(&store.to_json());
        assert_eq!(back.givers, store.givers);
        assert_eq!(back.blocked, store.blocked);
        assert_eq!(back.collections, store.collections);
        // A file with the earlier design's guests and shared lists loads
        // without error, ignores them, and writes them out no more.
        let old = Store::from_json(&format!(
            r#"{{"version":1,"allowed":{{"devices":[{{"fingerprint":"{}","name":"iPad"}}]}},
                "guests":{{"version":1,"guests":[{{"fingerprint":"{}","name":"Sam","playlists":["k1"]}}]}},
                "shared_playlists":["k1"],"shared_mappings":["m"]}}"#,
            fp(3).to_hex(),
            fp(4).to_hex()
        ));
        assert!(old.givers.is_empty() && old.blocked.is_empty());
        assert!(
            old.computers.list().is_empty(),
            "an allowed device is not trusted"
        );
        let text = old.to_json();
        assert!(!text.contains("guests") && !text.contains("shared_playlists"));
        assert!(!text.contains("allowed"));
        assert!(!text.contains("shared_mappings"));
        let odd = Store::from_json(
            r#"{"blocked":[1,{"fingerprint":"zz"},{"name":"x"}],"givers":["zz",5,null],
                "collections":{"zz":"A","00":7}}"#,
        );
        assert!(odd.givers.is_empty() && odd.blocked.is_empty());
        assert!(odd.collections.is_empty());
    }

    #[test]
    fn the_debug_text_never_holds_the_key() {
        let mut store = Store::default();
        let key = store.identity().unwrap().to_stored().key_pkcs8_b64;
        assert!(!format!("{store:?}").contains(&key));
    }
}
