//! API keys the user gives the app, in a file of their own, encrypted.
//!
//! The release database's token and the streaming catalogue's client secret are
//! kept in `secrets.json` beside the settings, encrypted with a key made for this
//! install (`secrets.key`, readable by the user alone); the settings file never
//! holds them. Anyone who can read the user's own files can read these too; nobody
//! else. The developer app's client id is not a secret: it is in `spotify.json`.
//!
//! The cipher: an `HMAC-SHA256` keystream (counter mode, a fresh 16-byte nonce per
//! value) mixed into the text by XOR, then an HMAC tag over nonce and ciphertext, checked
//! before decrypting. Stored as base64 of nonce, ciphertext and tag.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use sha2::{Digest, Sha256};

pub const DISCOGS_TOKEN: &str = "discogs-token";
pub const SPOTIFY_SECRET: &str = "spotify-client-secret";

const STORE_NAME: &str = "secrets.json";
const KEY_NAME: &str = "secrets.key";
const SPOTIFY_NAME: &str = "spotify.json";
const NONCE_BYTES: usize = 16;
const TAG_BYTES: usize = 32;
const KEY_BYTES: usize = 32;
const BLOCK: usize = 64;

/// HMAC-SHA256 of the parts, joined.
fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let mut inner = Sha256::new();
    inner.update(pad(0x36));
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(pad(0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn keystream(key: &[u8], nonce: &[u8], length: usize) -> Vec<u8> {
    let blocks = length.div_ceil(32) as u64;
    let mut stream: Vec<u8> = (0..blocks)
        .flat_map(|n| hmac(key, &[b"stream", nonce, &n.to_be_bytes()]))
        .collect();
    stream.truncate(length);
    stream
}

fn tag(key: &[u8], nonce: &[u8], cipher: &[u8]) -> [u8; 32] {
    hmac(key, &[b"tag", nonce, cipher])
}

/// Equal without telling how early they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn xor(data: &[u8], stream: &[u8]) -> Vec<u8> {
    data.iter().zip(stream).map(|(a, b)| a ^ b).collect()
}

/// `text` sealed with `key` and `nonce`.
pub fn seal(key: &[u8], nonce: &[u8; NONCE_BYTES], text: &str) -> String {
    let plain = text.as_bytes();
    let cipher = xor(plain, &keystream(key, nonce, plain.len()));
    let mut raw = nonce.to_vec();
    raw.extend_from_slice(&cipher);
    raw.extend_from_slice(&tag(key, nonce, &cipher));
    base64::engine::general_purpose::STANDARD.encode(raw)
}

/// The text; an error when it was not sealed with `key` or was altered.
pub fn open(key: &[u8], sealed: &str) -> Result<String, String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(sealed.trim())
        .map_err(|e| e.to_string())?;
    if raw.len() < NONCE_BYTES + TAG_BYTES {
        return Err("too short".into());
    }
    let (nonce, rest) = raw.split_at(NONCE_BYTES);
    let (cipher, mac) = rest.split_at(rest.len() - TAG_BYTES);
    if !same(mac, &tag(key, nonce, cipher)) {
        return Err("not this install's, or altered".into());
    }
    String::from_utf8(xor(cipher, &keystream(key, nonce, cipher.len()))).map_err(|e| e.to_string())
}

/// Write `data` readable by the user alone, swapped in whole.
fn private_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&part)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&part, path)
}

/// The secrets of one folder.
#[derive(Debug, Clone)]
pub struct Secrets {
    folder: PathBuf,
}

impl Secrets {
    pub fn in_folder(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// Beside the settings file. Tests never see the real one: theirs is an
    /// empty folder of their own.
    pub fn beside_settings() -> Self {
        if cfg!(test) {
            return Self::in_folder(
                std::env::temp_dir().join(format!("fades-no-secrets-{}", std::process::id())),
            );
        }
        let settings = crate::prefs::settings_path();
        Self::in_folder(
            settings
                .parent()
                .map_or_else(crate::dirs::data, Path::to_path_buf),
        )
    }

    fn existing_key(&self) -> Option<Vec<u8>> {
        std::fs::read(self.folder.join(KEY_NAME))
            .ok()
            .filter(|k| !k.is_empty())
    }

    /// This install's key, made the first time a secret is saved.
    fn key(&self) -> std::io::Result<Vec<u8>> {
        if let Some(key) = self.existing_key() {
            return Ok(key);
        }
        let mut key = vec![0u8; KEY_BYTES];
        getrandom::fill(&mut key).map_err(std::io::Error::other)?;
        private_write(&self.folder.join(KEY_NAME), &key)?;
        Ok(key)
    }

    fn read_store(&self) -> BTreeMap<String, String> {
        let Ok(text) = std::fs::read_to_string(self.folder.join(STORE_NAME)) else {
            return BTreeMap::new();
        };
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(&text) {
            map.into_iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_owned())))
                .collect()
        } else {
            log::warn!("secrets file unreadable");
            BTreeMap::new()
        }
    }

    /// The stored value, or "" when there is none (or it cannot be read).
    pub fn get(&self, name: &str) -> String {
        let (Some(sealed), Some(key)) = (self.read_store().remove(name), self.existing_key())
        else {
            return String::new();
        };
        open(&key, &sealed).unwrap_or_else(|e| {
            log::warn!("secret {name} unreadable: {e}");
            String::new()
        })
    }

    /// Store `value`, or forget it when it is empty.
    pub fn set(&self, name: &str, value: &str) -> Result<(), String> {
        let saved = (|| -> std::io::Result<()> {
            let mut store = self.read_store();
            if value.is_empty() {
                if store.remove(name).is_none() {
                    return Ok(());
                }
            } else {
                let mut nonce = [0u8; NONCE_BYTES];
                getrandom::fill(&mut nonce).map_err(std::io::Error::other)?;
                store.insert(name.to_owned(), seal(&self.key()?, &nonce, value));
            }
            let text = serde_json::to_string_pretty(&store).map_err(std::io::Error::other)?;
            private_write(&self.folder.join(STORE_NAME), text.as_bytes())
        })();
        saved.map_err(|e| format!("could not save it: {e}"))
    }

    /// The developer app's client id; "" when none is set or it cannot be read.
    pub fn spotify_client_id(&self) -> String {
        let Ok(text) = std::fs::read_to_string(self.folder.join(SPOTIFY_NAME)) else {
            return String::new();
        };
        serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("client_id")?.as_str().map(|s| s.trim().to_owned()))
            .unwrap_or_default()
    }

    pub fn set_spotify_client_id(&self, value: &str) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&serde_json::json!({"client_id": value.trim()}))
            .map_err(|e| e.to_string())?;
        private_write(&self.folder.join(SPOTIFY_NAME), text.as_bytes())
            .map_err(|e| format!("could not save it: {e}"))
    }

    /// The developer app's id and secret, when both are set.
    pub fn spotify_key(&self) -> Option<(String, String)> {
        let (id, secret) = (self.spotify_client_id(), self.get(SPOTIFY_SECRET));
        (!id.is_empty() && !secret.is_empty()).then_some((id, secret))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("fades-secrets-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn hmac_matches_the_standard_vector() {
        // RFC 4231, test case 2.
        let mac = hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        let hex: String = mac
            .iter()
            .flat_map(|b| [b >> 4, b & 15])
            .map(|n| char::from_digit(u32::from(n), 16).unwrap())
            .collect();
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_sealed_value_opens_only_with_its_key_and_untouched() {
        let key = [7u8; 32];
        let sealed = seal(
            &key,
            &[1; NONCE_BYTES],
            "a token longer than one block of 32 bytes",
        );
        assert_eq!(
            open(&key, &sealed).unwrap(),
            "a token longer than one block of 32 bytes"
        );
        assert!(open(&[8u8; 32], &sealed).is_err());
        let mut raw = base64::engine::general_purpose::STANDARD
            .decode(&sealed)
            .unwrap();
        raw[NONCE_BYTES] ^= 1;
        let altered = base64::engine::general_purpose::STANDARD.encode(raw);
        assert!(open(&key, &altered).is_err());
        assert!(open(&key, "c2hvcnQ=").is_err());
    }

    #[test]
    fn secrets_are_kept_encrypted_and_forgotten_when_emptied() {
        let dir = folder("store");
        let secrets = Secrets::in_folder(dir.clone());
        assert_eq!(secrets.get(DISCOGS_TOKEN), "");
        secrets.set(DISCOGS_TOKEN, "t0k3n").unwrap();
        assert_eq!(secrets.get(DISCOGS_TOKEN), "t0k3n");
        let text = std::fs::read_to_string(dir.join(STORE_NAME)).unwrap();
        assert!(!text.contains("t0k3n"), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(KEY_NAME))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        secrets.set(DISCOGS_TOKEN, "").unwrap();
        assert_eq!(secrets.get(DISCOGS_TOKEN), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_spotify_key_needs_both_halves() {
        let dir = folder("spotify");
        let secrets = Secrets::in_folder(dir.clone());
        secrets.set_spotify_client_id(" id ").unwrap();
        assert_eq!(secrets.spotify_client_id(), "id");
        assert_eq!(secrets.spotify_key(), None);
        secrets.set(SPOTIFY_SECRET, "s").unwrap();
        assert_eq!(secrets.spotify_key(), Some(("id".into(), "s".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
