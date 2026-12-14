//! Received music on this device: what another device sent lands in a
//! collection, in `<its folder for receiving>/<sender's folder>/<place>`
//! (where: `destination`; the rules of names and places:
//! `fades_library::received`).
//!
//! The transfers keep writing into staging folders in the app's own data
//! (Fades Sync's engine folders, Fades Share's `.part` files), never in the
//! tree: once a file is whole, the placer moves it into the tree and points
//! the library at it (`placer`). A file whose destination is not chosen
//! yet, or cannot be reached (a drive unplugged, a picked folder no longer allowed) stays in
//! staging, linked there, and is placed by the next sweep (`sweep`) once
//! the folder is back. The sender's side never writes, renames or moves
//! anything.

pub(crate) mod answer;
pub(crate) mod destination;
pub(crate) mod moving;
pub(crate) mod placer;
pub(crate) mod sweep;

use std::path::Path;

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
    fn a_destination_is_reachable_when_it_or_its_parent_is() {
        let dir = tempfile::tempdir().expect("dir");
        assert!(reachable(dir.path()));
        assert!(reachable(&dir.path().join("Received")), "made when needed");
        assert!(
            !reachable(&dir.path().join("Unplugged/Received")),
            "nothing made in place of a missing drive"
        );
    }
}
