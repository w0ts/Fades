//! Where received music goes: into a collection, in its folder for
//! receiving, never asked. A collection with one folder receives there;
//! with several, into the one it marks, else its first; with none, into a
//! folder named after it in the default folder (see `default_root`), which
//! then joins it. An own device's music goes into the collection here that
//! has the identity of its collection there; someone else's into the
//! collection picked when it was accepted.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::collections::{Collection, Collections};
use crate::storage::folders::is_anothers;
use crate::storage::layout::{Layout, Receiver, path_key};

/// The folder of `c` for received music, when it has a folder: its mark
/// when it lies in one of its folders, else its only or first folder.
/// `None`: it has no folder (it receives into the default folder).
pub(crate) fn destination(c: &Collection) -> Option<PathBuf> {
    marked(c).or_else(|| c.folders.first().cloned())
}

/// The folder of `c` marked for receiving, when it lies in one of its
/// folders.
pub(crate) fn marked(c: &Collection) -> Option<PathBuf> {
    let mark = c.receive.as_ref()?;
    let inside = c.folders.iter().any(|f| mark.starts_with(f));
    inside.then(|| mark.clone())
}

/// Where music received goes when its collection says nothing: into the
/// music folder the person chose (each collection has its folder there), or,
/// while none is chosen, into the collection's first folder, else the
/// default one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Base {
    root: PathBuf,
    chosen: bool,
}

impl Base {
    /// No music folder is chosen; `root` is the default folder.
    pub fn before(root: PathBuf) -> Self {
        Self {
            root,
            chosen: false,
        }
    }

    pub fn of(settings: &crate::prefs::Settings) -> Self {
        settings
            .storage_root
            .clone()
            .map_or_else(|| Self::before(default_root()), Self::chosen)
    }

    pub fn chosen(root: PathBuf) -> Self {
        Self { root, chosen: true }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The music folder chosen.
    pub fn layout(&self) -> Option<Layout> {
        self.chosen.then(|| Layout::new(self.root.clone()))
    }

    /// The folder `c` receives into.
    pub fn folder_of(&self, c: &Collection) -> PathBuf {
        match self.layout() {
            Some(layout) => layout.receives_in(Receiver::Collection(c)),
            None => destination(c).unwrap_or_else(|| default_folder(&self.root, &c.name)),
        }
    }

    /// The folder of a collection called `name` that joins `all`.
    pub fn folder_for(&self, all: &Collections, name: &str) -> PathBuf {
        let Some(layout) = self.layout() else {
            return default_folder(&self.root, name);
        };
        let given: Vec<PathBuf> = all.list().iter().map(|c| layout.collection(c)).collect();
        let taken = |n: &str| {
            let key = path_key(&self.root.join(n));
            given.iter().any(|g| path_key(g) == key)
        };
        let new = Collection::new(name);
        let taken = |n: &str| taken(n) || is_anothers(&new, &self.root.join(n));
        self.root.join(layout.home(&new, &taken))
    }
}

/// The folder of the default folder `root` a collection called `name`
/// receives into when it has no folder of its own.
pub(crate) fn default_folder(root: &Path, name: &str) -> PathBuf {
    let part = fades_library::received::rules::clean_part(name)
        .unwrap_or_else(|| crate::collections::FIRST.to_owned());
    root.join(part)
}

/// The default folder for received music and new collections: the app's
/// own folder in the Files app on an iPhone or iPad (`Documents`, shown as
/// On My iPhone › Fades), the Fades folder of the music folder elsewhere.
pub(crate) fn default_root() -> PathBuf {
    if crate::folder_choices::IOS {
        crate::dirs::home().join("Documents")
    } else {
        crate::dirs::music()
    }
}

/// One collection's folder for received music.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spot {
    pub folder: PathBuf,
    /// Not one of its folders yet (the default folder): it joins the
    /// collection once music is placed there.
    pub joins: bool,
}

/// Each collection's folder for received music, by its identity, and the
/// identities by name in lower case (someone else's music names its
/// collection here).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Destinations {
    by_id: BTreeMap<String, Spot>,
    by_name: BTreeMap<String, String>,
}

impl Destinations {
    /// The spot of the collection whose identity is `id`.
    pub fn of_id(&self, id: &str) -> Option<&Spot> {
        self.by_id.get(id)
    }

    /// The identity of the collection called `name` (any case).
    pub fn id_of_name(&self, name: &str) -> Option<&str> {
        self.by_name.get(&key(name)).map(String::as_str)
    }

    /// With collection `id` called `name` receiving in its folder `folder`
    /// (tests).
    #[cfg(test)]
    #[must_use]
    pub fn with(mut self, id: &str, name: &str, folder: PathBuf) -> Self {
        let joins = false;
        self.by_id.insert(id.to_owned(), Spot { folder, joins });
        self.by_name.insert(key(name), id.to_owned());
        self
    }

    /// Every destination folder (the places of what is sent on from them
    /// stay as they were received).
    pub fn folders(&self) -> Vec<PathBuf> {
        self.by_id.values().map(|s| s.folder.clone()).collect()
    }
}

/// Each collection's folder for received music (see [`Base`]).
pub(crate) fn destinations(collections: &Collections, base: &Base) -> Destinations {
    let mut out = Destinations::default();
    for c in collections.list() {
        let folder = base.folder_of(c);
        let joins = !c.folders.iter().any(|f| folder.starts_with(f));
        let spot = Spot { folder, joins };
        out.by_id.insert(c.id.clone(), spot);
        out.by_name.insert(key(&c.name), c.id.clone());
    }
    out
}

/// A collection name as `Destinations` keys it.
pub(crate) fn key(name: &str) -> String {
    name.trim().to_lowercase()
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
            folders: folders.iter().map(PathBuf::from).collect(),
            receive: receive.map(PathBuf::from),
            ..Collection::new("Techno")
        }
    }

    #[test]
    fn a_collection_uses_its_mark_or_its_only_or_first_folder() {
        assert_eq!(
            destination(&collection(&["/a", "/b"], Some("/b/Synced"))),
            Some(PathBuf::from("/b/Synced"))
        );
        assert_eq!(
            destination(&collection(&["/a"], None)),
            Some(PathBuf::from("/a"))
        );
        assert_eq!(
            destination(&collection(&["/a", "/b"], None)),
            Some(PathBuf::from("/a")),
            "several folders, none marked: the first"
        );
        assert_eq!(destination(&collection(&[], None)), None);
        assert_eq!(
            destination(&collection(&["/a", "/b"], Some("/elsewhere"))),
            Some(PathBuf::from("/a")),
            "a mark outside its folders (one removed since) is no mark"
        );
    }

    #[test]
    fn every_collection_is_listed_by_identity_and_one_without_folder_gets_the_default() {
        let all = Collections::from_folders(vec![PathBuf::from("/m")])
            .created("Two/Three")
            .expect("two");
        let got = destinations(&all, &Base::before("/d".into()));
        let (first, two) = (&all.list()[0], &all.list()[1]);
        assert_eq!(
            got.of_id(&first.id),
            Some(&Spot {
                folder: PathBuf::from("/m"),
                joins: false
            })
        );
        let spot = got.of_id(&two.id).expect("listed");
        assert!(spot.joins);
        assert_eq!(spot.folder.parent(), Some(Path::new("/d")));
        assert_eq!(spot.folder.components().count(), 3, "one safe folder name");
        assert_eq!(got.id_of_name(" two/three "), Some(two.id.as_str()));
        assert_eq!(got.folders().len(), 2);
    }
}
