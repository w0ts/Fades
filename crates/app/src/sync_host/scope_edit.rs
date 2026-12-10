//! Choosing what this device gets from the others, as rules the Fades Sync
//! page only draws: the Music choice (None / All / Some) made once for
//! every device, the list of Some (the OTHER devices' playlists, folders
//! and collections, merged from the small lists they share before any
//! choice), what waits instead of an empty list, and the question when a
//! smaller choice leaves something out.
//!
//! Decision (2026-12-08): with Some, only the picked lists, their tracks
//! (records) and those tracks' audio files come; the rest of the other
//! libraries, their history included, does not. All brings everything,
//! None everything but the audio files. Syncing a list always implies its
//! audio files.

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::scope::left;
use fades_syncdata::{Catalog, CatalogList, Left, ListKind, Parts, Scope, Summary};

use super::settings::{Music, SyncSettings};
use crate::i18n::tr;
use crate::wifi_sync::rules::group_digits;

/// The page's state for the choice: the choice being made before the first
/// start, the list of Some, and a smaller choice waiting for its answer.
#[derive(Debug, Default)]
pub(crate) struct Picker {
    /// The Music choice being made before anything syncs (not saved: Start
    /// syncing saves it). `None`: not made yet.
    pub draft: Option<Music>,
    /// The list of Some, while Some shows.
    pub edit: Option<ScopeEdit>,
    /// A smaller choice, waiting for Keep or Remove, and its question.
    pub change: Option<MusicChange>,
    pub ask: Option<crate::modal::Ask<ShrinkAnswer>>,
    /// Removing a device, waiting for its yes: the device's ID and name,
    /// and the question.
    pub forget: Option<(String, String, crate::modal::Ask<()>)>,
    /// When the Fades Sync page last drew: while it shows, its questions
    /// and requests draw there; else the app draws them.
    /// The Add device dialog is open.
    pub adding: bool,
    pub page_seen: Option<std::time::Instant>,
}

/// The three ways of the Music choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MusicKind {
    /// The library records, no audio file.
    None,
    /// Everything, with every audio file.
    All,
    /// The picked playlists and collections, with their tracks and audio.
    Some,
}

impl MusicKind {
    pub fn of(music: &Music) -> Self {
        match music {
            Music::NoAudio => Self::None,
            Music::All => Self::All,
            Music::Picked(_) => Self::Some,
        }
    }

    /// The choice of this kind; Some keeps the picks given.
    pub fn music(self, picks: &Parts) -> Music {
        match self {
            Self::None => Music::NoAudio,
            Self::All => Music::All,
            Self::Some => Music::Picked(picks.clone()),
        }
    }
}

/// The list of Some, over the other devices' merged lists.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScopeEdit {
    /// What is ticked now.
    pub picked: Parts,
    /// The other devices' lists and collections (names and tree only).
    pub catalog: Catalog,
    /// Why there is nothing to pick yet; `None`: the rows are there.
    pub waiting: Option<String>,
    /// Each list's (by key) and collection's (by name) tracks and audio
    /// bytes, as the other devices counted them.
    lists: BTreeMap<String, (usize, u64)>,
    collections: BTreeMap<String, (usize, u64)>,
    /// The devices that have each item, by its key (`holder_key`).
    holders: BTreeMap<String, Vec<String>>,
}

/// The key of a row in the holders: a list's key, a collection's name.
fn holder_key(row: &Row) -> String {
    match row {
        Row::Collection { name, .. } => format!("c:{}", name.trim().to_lowercase()),
        Row::List { key, .. } => format!("l:{key}"),
    }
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

/// The answer to a smaller choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShrinkAnswer {
    /// The lists stay here and stop syncing (the default).
    Keep,
    /// The lists are removed from this device (never on the other one).
    Remove,
    /// As Remove, and the audio files sync brought here for the tracks left
    /// out are deleted (only those, in the sync's own audio folder).
    RemoveWithAudio,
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
    /// The list over the other devices' merged `summary`, `picked` ticked.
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
            ..Self::default()
        }
    }

    /// The same list, with the devices that have each item (`devices`: name
    /// and that device's summary).
    pub fn with_holders(mut self, devices: &[(String, Summary)]) -> Self {
        for (name, s) in devices {
            let keys = s.lists.iter().map(|l| format!("l:{}", l.key)).chain(
                s.collections
                    .iter()
                    .map(|c| format!("c:{}", c.name.trim().to_lowercase())),
            );
            for key in keys {
                self.holders.entry(key).or_default().push(name.clone());
            }
        }
        self
    }

    /// The names of the devices that have `row`'s item.
    pub fn held_by(&self, row: &Row) -> &[String] {
        self.holders
            .get(&holder_key(row))
            .map_or(&[], Vec::as_slice)
    }

    /// The list while there is nothing to pick yet, and why.
    pub fn waiting(why: String, picked: Parts) -> Self {
        Self {
            picked,
            waiting: Some(why),
            ..Self::default()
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

    /// Ticks or unticks a row.
    pub fn toggle(&mut self, row: &Row) {
        let (set, item) = match row {
            Row::Collection { name, .. } => (&mut self.picked.collections, name),
            Row::List { key, .. } => (&mut self.picked.playlists, key),
        };
        if !set.remove(item) {
            set.insert(item.clone());
        }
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

/// One other device, as the list of Some sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
    pub name: String,
    pub connected: bool,
    /// Its list of playlists and collections is here.
    pub shared: bool,
}

/// What the list of Some says instead of rows (`.0`, nothing to show yet)
/// and above them (`.1`, devices whose list is still to come).
pub(crate) fn catalog_wait(sources: &[Source]) -> (Option<String>, Option<String>) {
    let waiting: Vec<&str> = sources
        .iter()
        .filter(|s| s.connected && !s.shared)
        .map(|s| s.name.as_str())
        .collect();
    let waiting_text = (!waiting.is_empty()).then(|| {
        format!(
            "{} {} {}",
            tr("Waiting for"),
            waiting.join(", "),
            tr("to share its list…")
        )
    });
    if sources.iter().any(|s| s.shared) {
        return (None, waiting_text);
    }
    let instead = waiting_text.unwrap_or_else(|| {
        tr("Connect a device first: its playlists, folders and collections show here.").to_owned()
    });
    (Some(instead), None)
}

/// A change of the Music choice, one part per device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MusicChange {
    pub music: Music,
    pub devices: Vec<DeviceChange>,
}

/// What a change of the Music choice does with one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceChange {
    pub device: String,
    pub name: String,
    /// Every list of that device the new choice holds.
    pub holds: BTreeSet<String>,
    /// What the new choice leaves out of what came before.
    pub left: Left,
}

impl MusicChange {
    /// Whether it leaves something out: the person is asked first.
    pub fn asks(&self) -> bool {
        self.devices.iter().any(|d| !d.left.is_empty())
    }
}

/// Going from `before` to `music`, with each device's catalog (`id`, name,
/// catalog: its full one when here, else the lists of its small one).
pub(crate) fn plan_music(
    catalogs: &[(String, String, Catalog)],
    before: &Scope,
    music: Music,
) -> MusicChange {
    let after = music.applied().0;
    let devices = catalogs
        .iter()
        .map(|(device, name, cat)| {
            let then = cat.resolve(before);
            let now = cat.resolve(&after);
            DeviceChange {
                device: device.clone(),
                name: name.clone(),
                left: left(&then, &now),
                holds: now.lists,
            }
        })
        .collect();
    MusicChange { music, devices }
}

/// The settings with `change` made: the Music choice for every device, and
/// with Remove the lists it leaves out to be removed here.
pub(crate) fn applied(
    settings: &SyncSettings,
    change: &MusicChange,
    answer: ShrinkAnswer,
) -> SyncSettings {
    let scope = change.music.applied().0;
    let mut next = settings.with_music(change.music.clone());
    for d in &change.devices {
        let remove = match answer {
            ShrinkAnswer::Keep => BTreeSet::new(),
            ShrinkAnswer::Remove | ShrinkAnswer::RemoveWithAudio => d.left.lists.clone(),
        };
        next = next.with_scope(&d.device, &scope, &remove, &d.holds);
    }
    next
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        group_digits(n),
        tr(if n == 1 { one } else { many })
    )
}

/// The question when a smaller choice leaves something out.
pub(crate) fn shrink_question(change: &MusicChange) -> String {
    let gone: Vec<&DeviceChange> = change
        .devices
        .iter()
        .filter(|d| !d.left.is_empty())
        .collect();
    let lists: usize = gone.iter().map(|d| d.left.lists.len()).sum();
    let tracks: usize = gone.iter().map(|d| d.left.tracks.len()).sum();
    let names: Vec<&str> = gone.iter().map(|d| d.name.as_str()).collect();
    let mut what = Vec::new();
    if lists > 0 {
        what.push(count(lists, "playlist", "playlists"));
    }
    if tracks > 0 {
        what.push(count(tracks, "track", "tracks"));
    }
    let what = if what.is_empty() {
        tr("Some parts").to_owned()
    } else {
        what.join(&format!(" {} ", tr("and")))
    };
    format!(
        "{what} {} {}.\n\n{}\n\n{}\n\n{}",
        tr("no longer come to this device from"),
        names.join(", "),
        tr("Keep them: they stay on this device and stop syncing."),
        tr(
            "Remove them: the playlists are removed from this device only (never on the other \
             one). Their tracks stay in this library."
        ),
        tr(
            "Remove them and their audio: also deletes the audio files sync brought to this \
             device for the tracks left out. Only files in the sync's own audio folder are \
             deleted, never any other file."
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_host::settings::AudioFiles;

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
        }
    }

    fn summary_of(c: &Catalog) -> Summary {
        let sizes = c.tracks.iter().map(|u| (u.clone(), 100)).collect();
        Summary::of(c, &sizes)
    }

    fn edit() -> ScopeEdit {
        ScopeEdit::new(&summary_of(&cat()), Parts::default())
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
    fn rows_are_the_other_devices_collections_then_their_tree() {
        let e = edit();
        assert!(e.waiting.is_none());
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
        let w = ScopeEdit::waiting("Waiting".into(), Parts::default());
        assert!(w.rows().is_empty() && w.waiting.is_some());
    }

    #[test]
    fn ticking_counts_tracks_and_size_up_to() {
        let mut e = edit();
        let rows = e.rows();
        e.toggle(&rows[4]);
        e.toggle(&rows[0]);
        assert!(e.is_picked(&rows[4]));
        assert_eq!(e.totals(), (1, 2, 200), "Zed and Home: added up");
        e.toggle(&rows[4]);
        assert!(!e.is_picked(&rows[4]));
    }

    #[test]
    fn the_list_says_what_it_waits_for_instead_of_being_empty() {
        let source = |name: &str, connected, shared| Source {
            name: name.to_owned(),
            connected,
            shared,
        };
        let (instead, _) = catalog_wait(&[]);
        assert!(instead.is_some_and(|t| t.starts_with("Connect a device first")));
        let (instead, _) = catalog_wait(&[source("iPad", false, false)]);
        assert!(instead.is_some_and(|t| t.starts_with("Connect a device first")));
        let (instead, _) = catalog_wait(&[source("iPad", true, false)]);
        assert_eq!(
            instead.as_deref(),
            Some("Waiting for iPad to share its list…")
        );
        let (instead, above) =
            catalog_wait(&[source("Mac", true, true), source("iPad", true, false)]);
        assert_eq!(instead, None, "the list shows");
        assert_eq!(
            above.as_deref(),
            Some("Waiting for iPad to share its list…")
        );
    }

    fn two_devices() -> Vec<(String, String, Catalog)> {
        vec![
            ("DEV".to_owned(), "Mac".to_owned(), cat()),
            ("EMPTY".to_owned(), "iPad".to_owned(), Catalog::default()),
        ]
    }

    #[test]
    fn a_smaller_choice_asks_with_what_leaves_and_a_larger_one_does_not() {
        let picks = Parts {
            playlists: ["b".to_owned()].into(),
            ..Parts::default()
        };
        let change = plan_music(&two_devices(), &Scope::Whole, Music::Picked(picks.clone()));
        assert!(change.asks());
        let mac = &change.devices[0];
        assert_eq!(mac.left.lists.len(), 2, "Alpha and Zed");
        assert_eq!(mac.left.tracks.len(), 2, "u3 and u4");
        assert_eq!(mac.holds.len(), 2, "b-side and its folder");
        assert!(change.devices[1].left.is_empty(), "nothing came from it");
        let text = shrink_question(&change);
        assert!(
            text.starts_with("2 playlists and 2 tracks no longer come to this device from Mac."),
            "{text}"
        );
        assert!(text.contains("never any other file"));
        let grow = plan_music(&two_devices(), &Scope::Parts(picks), Music::All);
        assert!(!grow.asks(), "growing never asks");
        let none = plan_music(&two_devices(), &Scope::Whole, Music::NoAudio);
        assert!(
            none.asks(),
            "None leaves every list and track out, so it asks"
        );
    }

    #[test]
    fn a_change_applies_to_every_device_and_remove_removes_only_what_left() {
        let own = fades_bep::DeviceId::from_bytes([1; 32]);
        let ids: Vec<String> = [2_u8, 3]
            .iter()
            .map(|n| fades_bep::DeviceId::from_bytes([*n; 32]).to_string())
            .collect();
        let s = SyncSettings::default()
            .with_device(&ids[0], own)
            .and_then(|s| s.with_device(&ids[1], own))
            .expect("two")
            .with_music(Music::All);
        let picks = Parts {
            playlists: ["b".to_owned()].into(),
            ..Parts::default()
        };
        let catalogs = vec![(ids[0].clone(), "Mac".to_owned(), cat())];
        let change = plan_music(&catalogs, &Scope::Whole, Music::Picked(picks.clone()));
        let kept = applied(&s, &change, ShrinkAnswer::Keep);
        assert_eq!(kept.music, Some(Music::Picked(picks.clone())));
        assert!(
            kept.devices
                .iter()
                .all(|d| d.scope == Scope::Parts(picks.clone()))
        );
        assert!(kept.devices.iter().all(|d| d.remove.is_empty()));
        let removed = applied(&s, &change, ShrinkAnswer::Remove);
        assert_eq!(
            removed.devices[0].remove,
            ["a".to_owned(), "z".to_owned()].into()
        );
        assert!(removed.devices[1].remove.is_empty());
        // None: no list and no track, no audio file, nothing removed.
        let back = plan_music(&catalogs, &Scope::Parts(picks), Music::NoAudio);
        let none = applied(&kept, &back, ShrinkAnswer::Keep);
        assert!(
            none.devices
                .iter()
                .all(|d| d.scope == Scope::Parts(Parts::default())
                    && d.remove.is_empty()
                    && d.audio_files == AudioFiles::Left)
        );
    }

    #[test]
    fn the_three_kinds_map_to_the_choice() {
        let picks = Parts {
            collections: ["Home".to_owned()].into(),
            ..Parts::default()
        };
        for kind in [MusicKind::None, MusicKind::All, MusicKind::Some] {
            assert_eq!(MusicKind::of(&kind.music(&picks)), kind);
        }
        assert_eq!(MusicKind::Some.music(&picks), Music::Picked(picks));
    }
}
