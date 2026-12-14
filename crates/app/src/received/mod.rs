//! Received music on this device: what another device sent lands in
//! `<received folder>/<sender's folder>/<place>` (the rules are
//! `fades_library::received`).
//!
//! The transfers keep writing into staging folders in the app's own data
//! (Fades Sync's engine folders, Fades Share's `.part` files), never in the
//! tree: once a file is whole, the placer moves it into the tree and points
//! the library at it (`placer`). A file whose received folder cannot be
//! reached (a drive unplugged, a picked folder no longer allowed) stays in
//! staging, linked there, and is placed by the next sweep (`sweep`) once
//! the folder is back. The sender's side never writes, renames or moves
//! anything.

pub(crate) mod placer;
pub(crate) mod sweep;

use std::path::{Path, PathBuf};

/// The received folder when the person picked none: `Documents/Received`,
/// apart from the imported music (in the Files app on an iPad: On My iPad ›
/// Fades › Received).
pub(crate) fn default_dir() -> PathBuf {
    crate::dirs::home().join("Documents").join("Received")
}

/// Whether files can be placed under `root` now: it is a folder, or its
/// parent is (it is made then). A folder on a drive that is not plugged in
/// is not: its parent is missing too, and nothing is made in its place.
pub(crate) fn reachable(root: &Path) -> bool {
    root.is_dir() || root.parent().is_some_and(Path::is_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_received_folder_is_documents_received_and_reachable_when_its_parent_is() {
        assert!(default_dir().ends_with("Documents/Received"));
        let dir = tempfile::tempdir().expect("dir");
        assert!(reachable(dir.path()));
        assert!(reachable(&dir.path().join("Received")), "made when needed");
        assert!(
            !reachable(&dir.path().join("Unplugged/Received")),
            "nothing made in place of a missing drive"
        );
    }
}
