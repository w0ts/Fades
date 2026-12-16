//! Deleting for good: only what the person confirmed as such, after the
//! trash did not take it.

use std::path::Path;

use super::{What, is_folder};

/// Why there is nothing to delete at `file`, when it is gone already.
pub fn gone_already(file: &Path, what: &What) -> Option<String> {
    let there = match what {
        What::Kit { .. } => is_folder(file),
        What::File | What::KitSound(_) => {
            std::fs::symlink_metadata(file).is_ok_and(|m| !m.is_dir())
        }
    };
    (!there).then(|| format!("The file {} could not be located!", file.display()))
}

/// Deletes `file`, and the track list beside a recording with it; of a kit,
/// its folder.
pub fn delete_for_good(file: &Path, what: &What) -> Result<(), String> {
    let deleted = match what {
        // (The links in it go, not what they name.)
        What::Kit { .. } if is_folder(file) => std::fs::remove_dir_all(file),
        _ => std::fs::remove_file(file),
    };
    if let Err(e) = deleted {
        log::warn!("cannot delete {}: {e}", file.display());
        return Err(format!(
            "The file {} could not be deleted! Make sure that it is not loaded in a deck or \
             opened in another application.",
            file.display()
        ));
    }
    if *what == What::File {
        crate::track_list::file::remove(file);
    }
    Ok(())
}
