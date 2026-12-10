//! The conflict policy for the engine.
//!
//! Record files and settings files are written by one device each and never
//! collide, so the engine should never ask about them. If it does (someone
//! copied a file by hand, a device ID was reused), the answer is the same
//! deterministic rule on every device and never makes a conflict copy: a
//! change beats a deletion, then the newer edit wins, a tie goes to the
//! higher device. Audio files are bytes the user cannot rebuild: a deletion
//! never wins over our copy, and when both sides changed a file the newer one
//! is taken and ours is kept next to it.

use fades_bep::engine::{Conflict, ConflictResolver, Resolution};

/// The folder that holds the library's record files.
pub const FOLDER_LIBRARY: &str = "fades-library";
/// The folder that holds mappings, kits and portable preferences.
pub const FOLDER_SETTINGS: &str = "fades-settings";
/// The start of the folders that carry audio files: one per device that
/// offers its audio, `fades-audio-<its short ID>` (see [`audio_folder`]).
pub const FOLDER_AUDIO: &str = "fades-audio";
/// The small folder shared before any choice: each device's list of
/// playlists and collections (names, counts and sizes only), so the other
/// device's picker can show them.
pub const FOLDER_CATALOG: &str = "fades-catalog";

/// Resolves the conflicts of the three Fades Sync folders.
#[derive(Debug, Default, Clone, Copy)]
pub struct PolicyResolver;

impl ConflictResolver for PolicyResolver {
    fn resolve(&self, c: &Conflict) -> Resolution {
        if c.remote.deleted {
            return Resolution::KeepLocal;
        }
        let key = |m: &fades_bep::engine::FileMeta| (m.modified_s, m.modified_ns, m.modified_by);
        let remote_newer = key(&c.remote) > key(&c.local);
        match (c.folder.starts_with(FOLDER_AUDIO), remote_newer) {
            (true, true) => Resolution::KeepBoth,
            (false, true) => Resolution::TakeRemote,
            (_, false) => Resolution::Defer,
        }
    }
}

/// The folder through which the device whose short ID is `short` offers
/// its audio files (read in place, never copied on its side).
pub fn audio_folder(short: &str) -> String {
    format!("{FOLDER_AUDIO}-{short}")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fades_bep::DeviceId;
    use fades_bep::engine::FileMeta;

    use super::*;

    fn meta(deleted: bool, s: i64, by: u64) -> FileMeta {
        FileMeta {
            deleted,
            is_dir: false,
            size: 1,
            modified_s: s,
            modified_ns: 0,
            modified_by: by,
            version: Vec::new(),
        }
    }

    fn conflict(folder: &str, local: FileMeta, remote: FileMeta) -> Conflict {
        let id: DeviceId = "MFZWI3D-BONSGYC-YLTMRWG-C43ENR5-QXGZDMM-FZWI3DP-BONSGYY-LTMRWAD"
            .parse()
            .expect("id");
        Conflict {
            folder: folder.into(),
            name: "x".into(),
            local,
            remote,
            remote_device: id,
            local_path: PathBuf::new(),
            local_device: 1,
        }
    }

    #[test]
    fn rules_by_folder() {
        let r = PolicyResolver;
        assert_eq!(
            r.resolve(&conflict(
                FOLDER_LIBRARY,
                meta(false, 5, 1),
                meta(false, 9, 2)
            )),
            Resolution::TakeRemote
        );
        assert_eq!(
            r.resolve(&conflict(
                FOLDER_LIBRARY,
                meta(false, 9, 1),
                meta(false, 5, 2)
            )),
            Resolution::Defer
        );
        assert_eq!(
            r.resolve(&conflict(
                FOLDER_SETTINGS,
                meta(false, 5, 1),
                meta(true, 9, 2)
            )),
            Resolution::KeepLocal
        );
        assert_eq!(
            r.resolve(&conflict(
                FOLDER_AUDIO,
                meta(false, 5, 1),
                meta(false, 9, 2)
            )),
            Resolution::KeepBoth
        );
        assert_eq!(
            r.resolve(&conflict(FOLDER_AUDIO, meta(false, 5, 1), meta(true, 9, 2))),
            Resolution::KeepLocal
        );
    }
}
