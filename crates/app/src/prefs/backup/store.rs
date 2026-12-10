//! What the Backup page remembers, in a file of its own beside the settings
//! (`backup.json`): the folder, the switches, this device's id, and how the
//! last backup went. It is not in `Settings`, so it is never in a backup's
//! settings and never travels by sync.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How the last backup went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Last {
    pub at_unix: u64,
    pub ok: bool,
    /// What a person reads: the file, or what went wrong.
    pub text: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Stored {
    /// The chosen folder; none until one is chosen (then the default).
    pub folder: Option<String>,
    /// Back up once a day, when Fades starts.
    pub daily: bool,
    /// Keep the overview and transients in the library copy.
    pub waveforms: bool,
    /// This device's id in the backup's manifest, made once.
    pub device_id: String,
    pub last: Option<Last>,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            folder: None,
            daily: true,
            waveforms: true,
            device_id: String::new(),
            last: None,
        }
    }
}

impl Stored {
    /// Reads the file; a missing or unreadable one gives the defaults.
    pub fn load(path: &Path) -> Self {
        let mut stored: Self = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if stored.device_id.is_empty() {
            stored.device_id = new_id();
        }
        stored
    }

    pub fn save(&self, path: &Path) {
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        if std::fs::write(&part, text).is_ok() && std::fs::rename(&part, path).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }

    /// The folder to write to: the chosen one, or `default`.
    pub fn folder_or(&self, default: &Path) -> PathBuf {
        self.folder
            .as_deref()
            .filter(|f| !f.is_empty())
            .map_or_else(|| default.to_owned(), PathBuf::from)
    }
}

/// A random-looking id, made once per device (no secret: it names the device
/// in a backup).
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    format!("{:016x}", h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_what_it_wrote_and_survives_a_missing_or_newer_file() {
        let dir = std::env::temp_dir().join(format!("fades-backup-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("backup.json");
        let fresh = Stored::load(&path);
        assert!(fresh.daily && fresh.waveforms && fresh.folder.is_none());
        assert_eq!(fresh.device_id.len(), 16);
        let mut s = fresh;
        s.folder = Some("/x".to_owned());
        s.daily = false;
        s.save(&path);
        let again = Stored::load(&path);
        assert_eq!((again.folder.as_deref(), again.daily), (Some("/x"), false));
        assert_eq!(again.device_id, s.device_id);
        std::fs::write(&path, r#"{"daily":false,"later":{"a":1}}"#).unwrap();
        assert!(!Stored::load(&path).daily);
        std::fs::write(&path, "not json").unwrap();
        assert!(Stored::load(&path).daily);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
