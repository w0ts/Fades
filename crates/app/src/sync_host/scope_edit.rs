//! The lists and collections of a summary as rows to tick, and what the
//! ticked ones come to. The Fades Sync page only draws them.

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::{Catalog, CatalogList, ListKind, Parts, Scope, Summary};

/// The page's questions, and whether it is on show.
#[derive(Debug, Default)]
pub(crate) struct Picker {
    /// Removing a device, waiting for its yes: the device's ID and name,
    /// and the question.
    pub forget: Option<(String, String, crate::modal::Ask<()>)>,
    /// The Add device dialog is open.
    pub adding: bool,
    /// The device just added in it, until the person says whose it is:
    /// nothing is listed before.
    pub whose: Option<super::terms::Added>,
    /// What waits for the person's yes to the sharing terms.
    pub agreeing: Option<super::terms::Pairing>,
    /// When the Fades Sync page last drew: while it shows, its questions
    /// and requests draw there; else the app draws them.
    pub page_seen: Option<std::time::Instant>,
    /// The name conflicts put off with Later (device ID, item): asked again
    /// on the device's card only, until the app starts again.
    pub later: std::collections::BTreeSet<(String, String)>,
    /// The questions about most of a collection gone at once put off with
    /// Later (the collection, the removal), likewise.
    pub removals_later: std::collections::BTreeSet<(String, u64)>,
    /// The name being typed to settle a name conflict.
    pub renaming: Option<crate::prefs::fades_sync_ask::Renaming>,
}

/// A summary's lists and collections, and which are ticked.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScopeEdit {
    /// What is ticked now.
    pub picked: Parts,
    /// The lists and collections (names and tree only).
    pub catalog: Catalog,
    /// Each list's (by key) and collection's (by name) tracks and audio
    /// bytes.
    lists: BTreeMap<String, (usize, u64)>,
    collections: BTreeMap<String, (usize, u64)>,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Row {
    Collection {
        name: String,
        tracks: usize,
        bytes: u64,
    },
    List {
        key: String,
        name: String,
        kind: ListKind,
        depth: usize,
        tracks: usize,
        bytes: u64,
    },
}

/// A catalog with the lists and collection names of a summary (no tracks).
pub(crate) fn catalog_of(summary: &Summary) -> Catalog {
    let mut cat = Catalog::default();
    for l in &summary.lists {
        cat.lists.insert(
            l.key.clone(),
            CatalogList {
                key: l.key.clone(),
                name: l.name.clone(),
                kind: l.kind.unwrap_or(ListKind::Playlist),
                parent: l.parent.clone(),
                ..CatalogList::default()
            },
        );
    }
    for c in &summary.collections {
        cat.collections.insert(c.name.clone(), BTreeSet::new());
    }
    cat
}

impl ScopeEdit {
    /// The list over `summary`, `picked` ticked.
    pub fn new(summary: &Summary, picked: Parts) -> Self {
        Self {
            picked,
            catalog: catalog_of(summary),
            lists: summary
                .lists
                .iter()
                .map(|l| (l.key.clone(), (l.tracks, l.bytes)))
                .collect(),
            collections: summary
                .collections
                .iter()
                .map(|c| (c.name.clone(), (c.tracks, c.bytes)))
                .collect(),
        }
    }

    /// The rows to show: the collections, then the lists as a tree (by
    /// name).
    pub fn rows(&self) -> Vec<Row> {
        let cat = &self.catalog;
        let mut out: Vec<Row> = cat
            .collections
            .keys()
            .map(|n| {
                let (tracks, bytes) = self.collections.get(n).copied().unwrap_or_default();
                Row::Collection {
                    name: n.clone(),
                    tracks,
                    bytes,
                }
            })
            .collect();
        let mut children: BTreeMap<Option<&str>, Vec<&str>> = BTreeMap::new();
        for l in cat.lists.values() {
            let parent = l.parent.as_deref().filter(|p| cat.lists.contains_key(*p));
            children.entry(parent).or_default().push(&l.key);
        }
        for kids in children.values_mut() {
            kids.sort_by_key(|k| cat.lists[*k].name.to_lowercase());
        }
        let mut todo: Vec<(&str, usize)> = children
            .get(&None)
            .map_or_else(Vec::new, |k| k.iter().rev().map(|k| (*k, 0)).collect());
        let mut seen = BTreeSet::new();
        while let Some((key, depth)) = todo.pop() {
            if !seen.insert(key) {
                continue;
            }
            let l = &cat.lists[key];
            let (tracks, bytes) = self.lists.get(key).copied().unwrap_or_default();
            out.push(Row::List {
                key: key.to_owned(),
                name: l.name.clone(),
                kind: l.kind,
                depth,
                tracks,
                bytes,
            });
            if let Some(kids) = children.get(&Some(key)) {
                todo.extend(kids.iter().rev().map(|k| (*k, depth + 1)));
            }
        }
        out
    }

    pub fn is_picked(&self, row: &Row) -> bool {
        match row {
            Row::Collection { name, .. } => self.picked.collections.contains(name),
            Row::List { key, .. } => self.picked.playlists.contains(key),
        }
    }

    /// What the ticked parts come to, "up to": lists, tracks and audio
    /// bytes, the picks' counts added up (a track in two picks counts
    /// twice: only the small lists are known here).
    pub fn totals(&self) -> (usize, usize, u64) {
        let r = self.catalog.resolve(&Scope::Parts(self.picked.clone()));
        let mut tracks = 0;
        let mut bytes = 0;
        for key in &self.picked.playlists {
            let (t, b) = self.lists.get(key).copied().unwrap_or_default();
            tracks += t;
            bytes += b;
        }
        for name in &self.picked.collections {
            let (t, b) = self.collections.get(name).copied().unwrap_or_default();
            tracks += t;
            bytes += b;
        }
        (r.lists.len(), tracks, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> Catalog {
        let list =
            |key: &str, name: &str, kind, parent: Option<&str>, tracks: &[&str]| CatalogList {
                key: key.to_owned(),
                id: 0,
                name: name.to_owned(),
                kind,
                parent: parent.map(str::to_owned),
                query: None,
                tracks: tracks.iter().map(|s| (*s).to_owned()).collect(),
                collections: Vec::new(),
                brought_by: Vec::new(),
            };
        let lists = [
            list("f", "Gigs", ListKind::Folder, None, &[]),
            list("b", "b-side", ListKind::Playlist, Some("f"), &["u1", "u2"]),
            list("a", "Alpha", ListKind::Smart, Some("f"), &["u3"]),
            list("z", "Zed", ListKind::Playlist, None, &["u4"]),
        ];
        Catalog {
            lists: lists.into_iter().map(|l| (l.key.clone(), l)).collect(),
            collections: [("Home".to_owned(), ["u4".to_owned()].into())].into(),
            tracks: ["u1", "u2", "u3", "u4"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            ..Catalog::default()
        }
    }

    fn summary_of(c: &Catalog) -> Summary {
        let sizes = c.tracks.iter().map(|u| (u.clone(), 100)).collect();
        Summary::of(c, &sizes)
    }

    fn edit(picked: Parts) -> ScopeEdit {
        ScopeEdit::new(&summary_of(&cat()), picked)
    }

    fn names(rows: &[Row]) -> Vec<(String, usize, usize)> {
        rows.iter()
            .map(|r| match r {
                Row::Collection { name, tracks, .. } => (name.clone(), 0, *tracks),
                Row::List {
                    name,
                    depth,
                    tracks,
                    ..
                } => (name.clone(), *depth, *tracks),
            })
            .collect()
    }

    #[test]
    fn rows_are_the_collections_then_the_tree_of_lists() {
        let e = edit(Parts::default());
        assert_eq!(
            names(&e.rows()),
            [
                ("Home".to_owned(), 0, 1),
                ("Gigs".to_owned(), 0, 3),
                ("Alpha".to_owned(), 1, 1),
                ("b-side".to_owned(), 1, 2),
                ("Zed".to_owned(), 0, 1),
            ]
        );
    }

    #[test]
    fn the_ticked_ones_count_tracks_and_size_up_to() {
        let e = edit(Parts {
            playlists: ["z".to_owned()].into(),
            collections: ["Home".to_owned()].into(),
            ..Parts::default()
        });
        let rows = e.rows();
        assert!(e.is_picked(&rows[4]) && e.is_picked(&rows[0]));
        assert!(!e.is_picked(&rows[1]));
        assert_eq!(e.totals(), (1, 2, 200), "Zed and Home: added up");
    }
}
