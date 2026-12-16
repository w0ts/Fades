//! Restoring from a backup: the dry run (a new library file built from the
//! backup beside the live one, and a list of what the settings part would
//! do), and the apply, which keeps copies of everything it replaces first.
//!
//! The order of the apply: what is here is backed up into the backup folder
//! (where the device keeps backups); the current settings, mappings and kits
//! are kept the way
//! Fades Sync's "Take now" keeps what it replaces (`sync-backups`); then the
//! library file is swapped; then the settings are put in. Per-device settings
//! (audio device selection, buffer, routing, music and other folders) are
//! left as they are unless the person ticked the box in the dry run.

use std::path::PathBuf;

use fades_library::backup::{Archive, Live, Plan, audio_exists};
use serde_json::Value;

use crate::prefs::Settings;

/// Settings that belong to this device and are put back only on request:
/// audio device selection and the folders.
pub(crate) const DEVICE_KEYS: &[&str] = &[
    "device",
    "buffer_frames",
    "sample_rate",
    "monitor",
    "master_mono",
    "monitor_mono",
    "input_routing",
    "external_mixer",
    "inactive_devices",
    "audio_switch",
    "midi_clock_outputs",
    "midi_clock_all_ports",
    "midi_clock_offsets",
    "collections",
    "folder_scans",
    "storage_root",
    "storage_root_kind",
    "storage_before",
    "storage_move",
    "setup",
    "recordings_dir",
    "samples_dir",
    "sets_dir",
    "stems_dir",
    "foreign_stems_dir",
    "music_xml",
    "library_xml",
    "wifi_sync",
];

/// The entry names of a backup's settings part.
pub(crate) const SETTINGS_ENTRY: &str = "data/settings.json";
pub(crate) const MAPPINGS_ENTRY: &str = "data/mappings.json";
pub(crate) const KITS_FOLDER: &str = "data/Kits";

/// The settings with the backup's values, field by field: a value that this
/// version cannot read is left as it was and listed. Device fields only when
/// `with_device`. Returns the new settings and the fields not taken.
pub(crate) fn merge_settings(
    current: &Settings,
    backup: &[u8],
    with_device: bool,
) -> Result<(Settings, Vec<String>), String> {
    let theirs: Value = serde_json::from_slice(backup).map_err(|e| e.to_string())?;
    let Value::Object(theirs) = theirs else {
        return Err("the settings in the backup are not readable".to_owned());
    };
    let mut mine = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let (mut result, mut refused) = (current.clone(), Vec::new());
    for (key, value) in theirs {
        if !with_device && DEVICE_KEYS.contains(&key.as_str()) {
            continue;
        }
        let Some(slot) = mine.get_mut(&key) else {
            continue;
        };
        let old = std::mem::replace(slot, value);
        if let Ok(next) = serde_json::from_value::<Settings>(mine.clone()) {
            result = next;
        } else {
            refused.push(key.clone());
            mine[&key] = old;
        }
    }
    Ok((result, refused))
}

/// The ids of the kits in a backup, sorted.
pub(crate) fn kit_ids(archive: &Archive) -> Vec<String> {
    let mut ids: Vec<String> = archive
        .under(KITS_FOLDER)
        .iter()
        .filter_map(|n| n.strip_prefix("data/Kits/")?.split('/').next())
        .map(str::to_owned)
        .collect();
    ids.dedup();
    ids
}

/// What the dry run found, for the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub zip: PathBuf,
    pub device_name: String,
    pub created: String,
    pub waveforms: bool,
    pub plan: Plan,
    /// The new library file, waiting beside the live one.
    pub target: PathBuf,
    pub has_settings: bool,
    pub has_mappings: bool,
    pub kits_new: Vec<String>,
    pub kits_replaced: Vec<String>,
}

/// What the dry run starts from.
#[derive(Debug, Clone)]
pub(crate) struct PrepareJob {
    pub zip: PathBuf,
    pub live: Live,
    pub target: PathBuf,
    pub kits_here: Vec<String>,
}

/// Checks the backup completely, builds the new library file, and gives the
/// dry run. Nothing live is touched.
pub(crate) fn prepare(job: &PrepareJob) -> Result<Prepared, String> {
    let archive = Archive::open(&job.zip).map_err(|e| e.to_string())?;
    if let Some(dir) = job.target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fades_library::backup::remove_library_files(&job.target);
    let plan = archive
        .prepare_library(&job.live, &audio_exists, &job.target)
        .map_err(|e| e.to_string())?;
    let kits = kit_ids(&archive);
    let (kits_replaced, kits_new) = kits.into_iter().partition(|k| job.kits_here.contains(k));
    Ok(Prepared {
        zip: job.zip.clone(),
        device_name: archive.manifest.device_name.clone(),
        created: archive.manifest.created.clone(),
        waveforms: archive.manifest.waveforms,
        plan,
        target: job.target.clone(),
        has_settings: archive.entry(SETTINGS_ENTRY).is_some(),
        has_mappings: archive.entry(MAPPINGS_ENTRY).is_some(),
        kits_new,
        kits_replaced,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_device_keys_are_settings_that_exist() {
        let Ok(Value::Object(all)) = serde_json::to_value(Settings::default()) else {
            panic!("Settings is not an object");
        };
        let missing: Vec<&&str> = DEVICE_KEYS
            .iter()
            .filter(|k| !all.contains_key(**k))
            .collect();
        assert_eq!(missing, Vec::<&&str>::new(), "named but not in Settings");
    }

    #[test]
    fn settings_come_back_except_what_belongs_to_this_device() {
        let mine = Settings {
            buffer_frames: Some(256),
            ..Settings::default()
        };
        let theirs = Settings {
            buffer_frames: Some(1024),
            tempo_range: 16.0,
            recordings_dir: PathBuf::from("/elsewhere/Recordings"),
            storage_root: Some(PathBuf::from("/elsewhere/Fades")),
            setup: crate::setup::SetupState {
                seen: crate::setup::VERSION,
                ..crate::setup::SetupState::default()
            },
            ..Settings::default()
        };
        let bytes = serde_json::to_vec(&theirs).unwrap();
        let (merged, refused) = merge_settings(&mine, &bytes, false).unwrap();
        assert_eq!(refused, Vec::<String>::new());
        assert_eq!(merged.buffer_frames, Some(256));
        assert_ne!(merged.recordings_dir, theirs.recordings_dir);
        assert_eq!(merged.storage_root, None);
        assert_eq!(merged.setup, mine.setup, "this device is set up by itself");
        assert!((merged.tempo_range - 16.0).abs() < 1e-9);
        let (all, _) = merge_settings(&mine, &bytes, true).unwrap();
        assert_eq!(all.buffer_frames, Some(1024));
        assert_eq!(all.recordings_dir, theirs.recordings_dir);
    }

    #[test]
    fn a_value_this_version_cannot_read_is_left_and_listed() {
        let mine = Settings::default();
        let bytes = serde_json::to_vec(
            &json!({"tempo_range": "wide", "bend_sensitivity": 0.5, "later_field": 1}),
        )
        .unwrap();
        let (merged, refused) = merge_settings(&mine, &bytes, false).unwrap();
        assert_eq!(refused, ["tempo_range"]);
        assert!((merged.tempo_range - mine.tempo_range).abs() < 1e-9);
        assert!((merged.bend_sensitivity - 0.5).abs() < 1e-9);
        assert!(merge_settings(&mine, b"[1]", false).is_err());
        assert!(merge_settings(&mine, b"nope", false).is_err());
    }
}
