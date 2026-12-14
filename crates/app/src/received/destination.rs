//! Where received music goes: into a collection, in the folder the
//! collection marks for receiving. A collection with one folder uses it;
//! one with none marked and several (or no) folders is asked about once,
//! and the answer becomes its mark. The own devices' collections are paired
//! with collections here (asked once, remembered); someone else's music
//! goes into the collection picked when it was accepted.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::collections::{Collection, Collections};
use crate::sync_host::settings::Paired;

/// The folder made inside a picked folder when the music comes from the
/// own devices.
pub(crate) const SYNCED: &str = "Synced";
/// The same, for music someone else shared.
pub(crate) const SHARED: &str = "Shared";

/// Where a collection's received music goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Where {
    Folder(PathBuf),
    /// Not chosen yet: the person is asked.
    Ask,
}

/// The folder of `c` for received music: its mark when it lies in one of
/// its folders, else its only folder, else ask.
pub(crate) fn destination(c: &Collection) -> Where {
    if let Some(mark) = &c.receive
        && c.folders.iter().any(|f| mark.starts_with(f))
    {
        return Where::Folder(mark.clone());
    }
    match c.folders.as_slice() {
        [only] => Where::Folder(only.clone()),
        _ => Where::Ask,
    }
}

/// Each collection by its name in lower case, with its folder for
/// received music when it has one.
pub(crate) type Destinations = BTreeMap<String, Option<PathBuf>>;

pub(crate) fn destinations(collections: &Collections) -> Destinations {
    collections
        .list()
        .iter()
        .map(|c| {
            let at = match destination(c) {
                Where::Folder(f) => Some(f),
                Where::Ask => None,
            };
            (key(&c.name), at)
        })
        .collect()
}

/// A collection name as `Destinations` keys it.
pub(crate) fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Every destination folder (the places of what is sent on from them stay
/// as they were received).
pub(crate) fn folders(destinations: &Destinations) -> Vec<PathBuf> {
    destinations.values().flatten().cloned().collect()
}

/// What the person may pick for a collection that asks: each of its
/// folders, and inside each a folder named `sub` (made when picked).
pub(crate) fn choices(c: &Collection, sub: &str) -> Vec<PathBuf> {
    c.folders
        .iter()
        .flat_map(|f| [f.clone(), f.join(sub)])
        .collect()
}

/// The collection here paired with the other device's collection
/// `theirs`, when it still exists here.
pub(crate) fn paired<'a>(
    pairs: &'a [Paired],
    theirs: &str,
    destinations: &Destinations,
) -> Option<&'a str> {
    pairs
        .iter()
        .find(|p| key(&p.theirs) == key(theirs))
        .map(|p| p.ours.as_str())
        .filter(|ours| destinations.contains_key(&key(ours)))
}

/// A rename the other device made: one paired name of it gone from its
/// collections and one new name there, nothing else unpaired. `None` when
/// it is not that plain.
pub(crate) fn renamed(pairs: &[Paired], names: &[String]) -> Option<(String, String)> {
    let has = |n: &str| names.iter().any(|m| key(m) == key(n));
    let gone: Vec<&Paired> = pairs.iter().filter(|p| !has(&p.theirs)).collect();
    let new: Vec<&String> = names
        .iter()
        .filter(|n| !pairs.iter().any(|p| key(&p.theirs) == key(n)))
        .collect();
    match (gone.as_slice(), new.as_slice()) {
        ([old], [new]) => Some((old.theirs.clone(), (*new).clone())),
        _ => None,
    }
}

/// Whether `folder` can take files now (see `super::reachable`).
pub(crate) fn usable(folder: &Path) -> bool {
    super::reachable(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collection(folders: &[&str], receive: Option<&str>) -> Collection {
        Collection {
            name: "Techno".to_owned(),
            folders: folders.iter().map(PathBuf::from).collect(),
            receive: receive.map(PathBuf::from),
        }
    }

    #[test]
    fn a_collection_uses_its_mark_or_its_only_folder_or_asks() {
        assert_eq!(
            destination(&collection(&["/a", "/b"], Some("/b/Synced"))),
            Where::Folder(PathBuf::from("/b/Synced"))
        );
        assert_eq!(
            destination(&collection(&["/a"], None)),
            Where::Folder(PathBuf::from("/a"))
        );
        assert_eq!(destination(&collection(&["/a", "/b"], None)), Where::Ask);
        assert_eq!(destination(&collection(&[], None)), Where::Ask);
        assert_eq!(
            destination(&collection(&["/a", "/b"], Some("/elsewhere"))),
            Where::Ask,
            "a mark outside its folders (one removed since) is no mark"
        );
        assert_eq!(
            choices(&collection(&["/a"], None), SHARED),
            [PathBuf::from("/a"), PathBuf::from("/a/Shared")]
        );
    }

    #[test]
    fn every_collection_is_listed_by_name_with_its_folder() {
        let all = Collections::from_folders(vec![PathBuf::from("/m")])
            .created("Two")
            .expect("two");
        let got = destinations(&all);
        assert_eq!(got.get("collection"), Some(&Some(PathBuf::from("/m"))));
        assert_eq!(got.get("two"), Some(&None));
        assert_eq!(folders(&got), [PathBuf::from("/m")]);
        let marked = all
            .with_receive(1, Some(PathBuf::from("/new/Synced")))
            .expect("mark");
        assert_eq!(marked.list()[1].folders, [PathBuf::from("/new/Synced")]);
        assert_eq!(
            destinations(&marked).get("two"),
            Some(&Some(PathBuf::from("/new/Synced")))
        );
    }

    #[test]
    fn a_pairing_names_a_collection_here_and_a_plain_rename_is_seen() {
        let pairs = vec![
            Paired {
                theirs: "Techno".to_owned(),
                ours: "Club".to_owned(),
            },
            Paired {
                theirs: "House".to_owned(),
                ours: "Gone".to_owned(),
            },
        ];
        let here: Destinations = [("club".to_owned(), None)].into();
        assert_eq!(paired(&pairs, "techno", &here), Some("Club"));
        assert_eq!(paired(&pairs, "House", &here), None, "deleted here");
        assert_eq!(paired(&pairs, "Ambient", &here), None);
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            renamed(&pairs, &names(&["Techno 2", "House"])),
            Some(("Techno".to_owned(), "Techno 2".to_owned()))
        );
        assert_eq!(renamed(&pairs, &names(&["Techno", "House"])), None);
        assert_eq!(
            renamed(&pairs, &names(&["A", "B"])),
            None,
            "two gone: not plain"
        );
    }
}
