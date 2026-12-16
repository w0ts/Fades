//! What on this device points to a file whose track left a shared collection
//! on another one. As with the names of a file on a disk: for as long as one
//! points to it, it stays.
//!
//! A pointer is another collection whose folders the file is in, a playlist,
//! a set of samples, or what another device still brings here (it would come
//! again at once). Not the collections the track left, nor a history (it
//! says what was), nor a drum kit (it has copies of its own).
//!
//! **Playlists that are shared** are pointers like the others. But the other
//! device may have taken the track off them too, and its edits are taken in
//! at the end of a round, after the collections are looked at. So a file
//! that only playlists hold is looked at again in the next round
//! ([`Fate::Wait`]): what still holds it then, holds it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::collections::{Collections, Scope};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Pointer {
    Collection,
    SampleSet,
    Playlist,
    /// Another device brings it, other than through what it left.
    Brought,
}

/// What becomes of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
    Keep,
    /// Nothing now: the next round decides.
    Wait,
    Trash,
}

/// What becomes of a file `pointers` point to. `waited`: a round went by
/// since it was found that its track left.
pub(super) fn fate(pointers: &BTreeSet<Pointer>, waited: bool) -> Fate {
    let sure = |p: &Pointer| matches!(p, Pointer::Collection | Pointer::SampleSet);
    if pointers.is_empty() {
        Fate::Trash
    } else if waited || pointers.iter().any(sure) {
        Fate::Keep
    } else {
        Fate::Wait
    }
}

/// The collections of this device and what each holds.
pub(super) struct Places(Vec<(String, Vec<PathBuf>, Scope)>);

impl Places {
    pub fn new(collections: &Collections) -> Self {
        let each = collections.list().iter().enumerate().map(|(i, c)| {
            let (folders, scope) = collections.scope_for(&[i]);
            (c.id.clone(), folders, scope)
        });
        Self(each.collect())
    }

    /// The collections the file `path` is in, but those in `left`.
    /// `arrived`: another device added its track.
    pub fn holding(&self, path: &Path, left: &BTreeSet<String>, arrived: bool) -> BTreeSet<&str> {
        let path = path.to_string_lossy();
        let holds = |(id, folders, scope): &&(String, Vec<PathBuf>, Scope)| {
            !left.contains(id) && scope.holds_unclaimed(&path, folders, arrived)
        };
        self.0.iter().filter(holds).map(|e| e.0.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_goes_only_when_nothing_points_to_it() {
        use Pointer::{Brought, Collection, Playlist, SampleSet};
        let both = |p: &[Pointer]| {
            let pointers = p.iter().copied().collect();
            (fate(&pointers, false), fate(&pointers, true))
        };
        assert_eq!(both(&[]), (Fate::Trash, Fate::Trash));
        assert_eq!(both(&[Collection]), (Fate::Keep, Fate::Keep));
        assert_eq!(both(&[SampleSet, Playlist]), (Fate::Keep, Fate::Keep));
        // A playlist may have let go of it too: its edits first.
        assert_eq!(both(&[Playlist]), (Fate::Wait, Fate::Keep));
        assert_eq!(both(&[Brought]), (Fate::Wait, Fate::Keep));
    }

    #[test]
    fn a_collection_holds_what_is_in_its_folders_unless_it_left_it() {
        let collections = Collections::default()
            .adopted("c", "Ingrid", 1, PathBuf::from("/m/Ingrid"))
            .and_then(|c| c.adopted("all", "All", 2, PathBuf::from("/m")))
            .expect("added");
        let places = Places::new(&collections);
        let none = BTreeSet::new();
        let file = Path::new("/m/Ingrid/a.mp3");
        assert_eq!(places.holding(file, &none, false), ["all", "c"].into());
        let left = ["c".to_owned()].into();
        assert_eq!(places.holding(file, &left, false), ["all"].into());
        // The first collection holds what is in none, but not what came
        // from another device.
        let loose = Path::new("/elsewhere/b.mp3");
        assert_eq!(places.holding(loose, &none, false).len(), 1);
        assert!(places.holding(loose, &none, true).is_empty());
    }
}
