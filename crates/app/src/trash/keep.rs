//! How long Fades' own trash keeps what is in it, and when what is due was
//! last looked for: a small file in the trash itself, not a setting. So a
//! reset of the settings, or a settings file that cannot be read, never
//! changes what is deleted for good.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::record::write_whole;
use super::rules::KeepFor;

const FILE: &str = "keep.json";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// What the person chose. Without it nothing else is believed.
    pub keep: KeepFor,
    #[serde(default)]
    pub looked_ms: Option<u64>,
}

/// What the trash in `root` says; `holds`: whether there is anything in it.
///
/// A choice that cannot be read, or that is gone while the trash holds
/// files, reads as "Until emptied" until the person chooses again: what was
/// chosen is not known, and waiting deletes nothing.
pub fn read(root: &Path, holds: bool) -> Kept {
    let lost = Kept {
        keep: KeepFor::Never,
        looked_ms: None,
    };
    match std::fs::read(root.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::warn!("trash: {FILE} cannot be read: {e}");
            lost
        }),
        Err(e) if e.kind() == ErrorKind::NotFound && !holds => Kept::default(),
        Err(e) => {
            log::warn!("trash: {FILE} cannot be read: {e}");
            lost
        }
    }
}

pub fn write(root: &Path, kept: &Kept) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    write_whole(&root.join(FILE), &serde_json::to_vec_pretty(kept)?)
}
