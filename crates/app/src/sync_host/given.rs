//! What this device shares with each of the person's own devices, chosen on
//! that device's card: the music (Nothing / Everything / Some) and the kinds
//! of settings. One rule, [`given`], says what it comes to; the device that
//! receives takes exactly that (`fades_syncdata::given`).
//!
//! The ticked collections are kept with the collections
//! (`Collection::shared_with`), the ticked playlists and the rest with the
//! device ([`Shared`]). Nothing here is migrated: settings of an earlier
//! version have no choice, and read as Some with the collections ticked in
//! them (Nothing without any) and the switches of the settings that counted
//! for every device.

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::given::{Given, Gives};
use fades_syncdata::{ListKind, Parts, Scope, Summary, Switches};
use serde::{Deserialize, Serialize};

use super::device_shares::{Taken, Taking};
use super::scope_edit::{Row, ScopeEdit};
use super::settings::{SyncDevice, SyncSettings};
use crate::collections::Collections;

/// The music a device is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicKind {
    Nothing,
    /// The whole library, with every audio file.
    Everything,
    /// The ticked collections and playlists, with their tracks and audio.
    Some,
}

/// What was chosen for one own device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shared {
    /// `None`: as the ticks say.
    #[serde(deserialize_with = "readable", skip_serializing_if = "Option::is_none")]
    pub music: Option<MusicKind>,
    /// The ticked playlists, smart lists and folders, by key.
    #[serde(
        deserialize_with = "readable",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    pub playlists: BTreeSet<String>,
    /// `None`: the switches that counted for every device before.
    #[serde(
        deserialize_with = "readable_kinds",
        skip_serializing_if = "Option::is_none"
    )]
    pub kinds: Option<Switches>,
}

/// A part that cannot be read is as if it was not there: it never costs the
/// rest, and shares nothing that was not ticked.
pub(crate) fn readable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// The kinds, each read by itself: one that cannot be read is not shared.
fn readable_kinds<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Switches>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let on = |name: &str| value[name].as_bool().unwrap_or(false);
    Ok((!value.is_null()).then(|| Switches {
        mappings: on("mappings"),
        kits: on("kits"),
        prefs: on("prefs"),
    }))
}

/// The kinds of settings device `d` is given.
pub(crate) fn kinds(d: &SyncDevice, settings: &SyncSettings) -> Switches {
    d.shared.kinds.unwrap_or(settings.settings)
}

/// The music choice of device `d`, as its card shows it.
pub(crate) fn music(d: &SyncDevice, collections: &Collections) -> MusicKind {
    d.shared.music.unwrap_or_else(|| {
        let ticked = collections.list().iter().any(|c| c.shared_with(&d.id));
        if ticked || !d.shared.playlists.is_empty() {
            MusicKind::Some
        } else {
            MusicKind::Nothing
        }
    })
}

/// What device `d` is given: the one rule.
pub(crate) fn given(d: &SyncDevice, settings: &SyncSettings, collections: &Collections) -> Given {
    let scope = match music(d, collections) {
        MusicKind::Nothing => Scope::Parts(Parts::default()),
        MusicKind::Everything => Scope::Whole,
        MusicKind::Some => Scope::Parts(Parts {
            collection_ids: collections
                .list()
                .iter()
                .filter(|c| !c.id.is_empty() && c.shared_with(&d.id))
                .map(|c| c.id.clone())
                .collect(),
            playlists: d.shared.playlists.clone(),
            ..Parts::default()
        }),
    };
    Given {
        scope,
        kinds: kinds(d, settings),
    }
}

/// What this device gives each own device, by its directory name, as its
/// catalog file says it.
pub(crate) fn gives(settings: &SyncSettings, collections: &Collections) -> Gives {
    settings
        .devices
        .iter()
        .map(|d| {
            let dir = fades_syncdata::shard::device_dir(&d.id);
            (dir, given(d, settings, collections))
        })
        .collect()
}

/// The kinds of settings this device writes: those it gives any own device
/// that takes part. The settings folder is one for every device, so each
/// device that receives passes over the kinds not given to it.
pub(crate) fn written(settings: &SyncSettings) -> Switches {
    settings
        .devices
        .iter()
        .filter(|d| settings.takes_part(d))
        .fold(Switches::NONE, |all, d| all.or(kinds(d, settings)))
}

/// One thing that can be ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Item {
    /// By its place among the collections.
    Collection(usize),
    /// By its key.
    List(String),
}

/// One line of the choice of Some.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub item: Item,
    pub name: String,
    pub kind: Option<ListKind>,
    pub depth: usize,
    /// Its tracks and their audio's size, once counted.
    pub size: Option<(usize, u64)>,
    pub on: bool,
    /// It goes along with a ticked folder above it.
    pub within: bool,
    /// How much of it the device takes, as it said.
    pub taking: Taking,
}

/// The lines for a device: the collections, then the playlists as a tree.
/// `lists`: what this library holds; `taken`: what the device said it takes.
pub(crate) fn lines(
    given: &Given,
    collections: &Collections,
    lists: &Summary,
    taken: &Taken,
) -> Vec<Line> {
    let nothing = Parts::default();
    let picked = match &given.scope {
        Scope::Parts(picked) => picked,
        Scope::Whole => &nothing,
    };
    let counted: BTreeMap<&str, (usize, u64)> = lists
        .collections
        .iter()
        .map(|c| (c.id.as_str(), (c.tracks, c.bytes)))
        .collect();
    let mut out: Vec<Line> = collections
        .list()
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.id.is_empty())
        .map(|(i, c)| Line {
            item: Item::Collection(i),
            name: c.name.clone(),
            kind: None,
            depth: 0,
            size: counted.get(c.id.as_str()).copied(),
            on: picked.collection_ids.contains(&c.id),
            within: false,
            taking: taken.of(&c.id),
        })
        .collect();
    // The depth of the ticked folder the rows are in, while they are.
    let mut folder: Option<usize> = None;
    for row in ScopeEdit::new(lists, Parts::default()).rows() {
        let Row::List {
            key,
            name,
            kind,
            depth,
            tracks,
            bytes,
        } = row
        else {
            continue;
        };
        folder = folder.filter(|f| depth > *f);
        let within = folder.is_some();
        let ticked = picked.playlists.contains(&key);
        if ticked && !within {
            folder = Some(depth);
        }
        out.push(Line {
            item: Item::List(key),
            name,
            kind: Some(kind),
            depth,
            size: Some((tracks, bytes)),
            on: ticked || within,
            within,
            taking: Taking::Unknown,
        });
    }
    out
}

/// What the ticked lines come to, "up to" (a track in two of them counts
/// twice): how many are ticked, their tracks and audio bytes.
pub(crate) fn total(lines: &[Line]) -> (usize, usize, u64) {
    lines
        .iter()
        .filter(|l| l.on && !l.within)
        .fold((0, 0, 0), |(n, tracks, bytes), l| {
            let (t, b) = l.size.unwrap_or_default();
            (n + 1, tracks + t, bytes + b)
        })
}

/// Whether the device goes on with what was chosen on it before this version
/// and nobody chose here yet what it is given: it took more than the ticks.
pub(crate) fn chosen_there(d: &SyncDevice, collections: &Collections, taken: &Taken) -> bool {
    d.shared.music.is_none()
        && (taken.whole() || (taken.some() && music(d, collections) == MusicKind::Nothing))
}

impl SyncSettings {
    /// These settings with what device `id` is given changed.
    pub(crate) fn with_shared(&self, id: &str, change: impl Fn(&Shared) -> Shared) -> Self {
        let mut next = self.clone();
        for d in next.devices.iter_mut().filter(|d| d.id == id) {
            d.shared = change(&d.shared);
        }
        next
    }

    /// These settings with a playlist, smart list or folder ticked or
    /// unticked for device `id`.
    pub(crate) fn with_shared_list(&self, id: &str, key: &str, on: bool) -> Self {
        self.with_shared(id, |was| {
            let mut playlists = was.playlists.clone();
            if on {
                playlists.insert(key.to_owned());
            } else {
                playlists.remove(key);
            }
            Shared {
                music: Some(MusicKind::Some),
                playlists,
                ..was.clone()
            }
        })
    }
}

#[cfg(test)]
impl SyncSettings {
    /// Syncing on, and everything given to every own device listed: tests
    /// of two hosts where each takes all of the other.
    pub(crate) fn giving_all(&self) -> Self {
        let on = self.with_music(super::settings::Music::All);
        on.devices.iter().fold(on.clone(), |all, d| {
            all.with_shared(&d.id, |was| Shared {
                music: Some(MusicKind::Everything),
                ..was.clone()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fades_syncdata::{SummaryCollection, SummaryList};

    use super::*;

    const PAD: &str = "PAD";

    fn collections(ticked: bool) -> Collections {
        let c = Collections::from_folders(vec![PathBuf::from("/m")])
            .adopted("t", "Tracks", 1, PathBuf::from("/t"))
            .expect("added");
        let i = c.index_of_id("t").expect("there");
        c.with_shared(i, PAD, ticked).expect("ticked")
    }

    /// Settings as an earlier version wrote them, everything taken here.
    fn earlier() -> SyncSettings {
        serde_json::from_str(
            r#"{"devices":[{"id":"PAD","name":"iPad","scope":{"kind":"whole"}}],
                "settings":{"mappings":true,"kits":false,"prefs":true},
                "music":{"kind":"all"}}"#,
        )
        .expect("read")
    }

    fn some(ids: &[&str], lists: &[&str]) -> Scope {
        let set = |of: &[&str]| of.iter().map(|s| (*s).to_owned()).collect();
        Scope::Parts(Parts {
            collection_ids: set(ids),
            playlists: set(lists),
            ..Parts::default()
        })
    }

    #[test]
    fn earlier_settings_share_what_was_ticked_and_no_more() {
        let s = earlier();
        let d = &s.devices[0];
        let now = given(d, &s, &collections(true));
        assert_eq!(now.scope, some(&["t"], &[]), "the ticked collection");
        assert_eq!(now.kinds, s.settings, "the switches of every device");
        // All was what came HERE: it shares nothing from here.
        let now = given(d, &s, &collections(false));
        assert_eq!(now.scope, some(&[], &[]));
        assert_eq!(music(d, &collections(false)), MusicKind::Nothing);
        // What was chosen here stays, for a device not updated yet.
        assert!(d.scope.is_whole() && s.chosen());
        let text = serde_json::to_string(&s).expect("written");
        assert_eq!(
            serde_json::from_str::<SyncSettings>(&text).expect("read"),
            s
        );
    }

    #[test]
    fn the_choice_says_what_a_device_is_given() {
        let s = earlier().with_shared_list(PAD, "p1", true);
        let c = collections(true);
        assert_eq!(given(&s.devices[0], &s, &c).scope, some(&["t"], &["p1"]));
        let set = |kind| {
            s.with_shared(PAD, |was| Shared {
                music: Some(kind),
                ..was.clone()
            })
        };
        let all = set(MusicKind::Everything);
        assert_eq!(given(&all.devices[0], &all, &c).scope, Scope::Whole);
        let none = set(MusicKind::Nothing);
        assert_eq!(given(&none.devices[0], &none, &c).scope, some(&[], &[]));
        assert_eq!(
            none.devices[0].shared.playlists, s.devices[0].shared.playlists,
            "the ticks are kept for Some"
        );
        let off = s.with_shared_list(PAD, "p1", false);
        assert_eq!(given(&off.devices[0], &off, &c).scope, some(&["t"], &[]));
    }

    #[test]
    fn the_kinds_are_per_device_once_chosen() {
        let kinds_now = Switches {
            mappings: false,
            ..Switches::default()
        };
        let s = earlier().with_shared(PAD, |was| Shared {
            kinds: Some(kinds_now),
            ..was.clone()
        });
        assert_eq!(kinds(&s.devices[0], &s), kinds_now);
        assert!(s.settings.mappings, "the old switches stay");
    }

    #[test]
    fn a_part_that_cannot_be_read_costs_only_itself() {
        let read: Shared = serde_json::from_str(
            r#"{"music":"later","playlists":["p1"],"kinds":{"mappings":"x","prefs":true}}"#,
        )
        .expect("read");
        assert_eq!(read.music, None);
        assert_eq!(read.playlists, ["p1".to_owned()].into());
        let kinds = read.kinds.expect("chosen");
        assert!(kinds.prefs && !kinds.mappings && !kinds.kits, "{kinds:?}");
    }

    fn library() -> Summary {
        let list = |key: &str, kind, parent: Option<&str>, tracks| SummaryList {
            key: key.to_owned(),
            name: key.to_owned(),
            kind: Some(kind),
            parent: parent.map(str::to_owned),
            tracks,
            bytes: 10,
        };
        Summary {
            lists: vec![
                list("a folder", ListKind::Folder, None, 5),
                list("inside", ListKind::Playlist, Some("a folder"), 5),
                list("z", ListKind::Playlist, None, 2),
            ],
            collections: vec![SummaryCollection {
                id: "t".to_owned(),
                name: "Tracks".to_owned(),
                tracks: 7,
                bytes: 70,
                ..SummaryCollection::default()
            }],
            ..Summary::default()
        }
    }

    #[test]
    fn a_ticked_folder_takes_its_playlists_along_and_counts_once() {
        let s = earlier().with_shared_list(PAD, "a folder", true);
        let c = collections(true);
        let now = given(&s.devices[0], &s, &c);
        let lines = lines(&now, &c, &library(), &Taken::default());
        let seen = |name: &str| {
            let l = lines.iter().find(|l| l.name == name).expect(name);
            (l.on, l.within)
        };
        assert_eq!(seen("Tracks"), (true, false));
        assert_eq!(seen("a folder"), (true, false));
        assert_eq!(seen("inside"), (true, true));
        assert_eq!(seen("z"), (false, false));
        assert_eq!(total(&lines), (2, 12, 80));
    }

    #[test]
    fn a_choice_made_on_the_other_device_before_is_told_until_one_is_made_here() {
        let whole = Taken::new(Some(&fades_syncdata::Take::Whole), None);
        let s = earlier();
        assert!(chosen_there(&s.devices[0], &collections(true), &whole));
        let made = s.with_shared_list(PAD, "p1", true);
        assert!(!chosen_there(&made.devices[0], &collections(true), &whole));
        let silent = Taken::default();
        assert!(!chosen_there(&s.devices[0], &collections(false), &silent));
    }
}
