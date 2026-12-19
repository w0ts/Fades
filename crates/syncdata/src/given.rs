//! What a device shares with each of the person's other devices. The device
//! that shares decides, and says it in its catalog file ([`Gives`], one
//! entry per device); the other one takes exactly that ([`taken`]).
//!
//! Nothing here removes anything: what is no longer given stays where it
//! went, and no longer follows.
//!
//! **Settings kinds.** The settings folder is one folder for every device,
//! and a file left out of it would reach the others as a deletion. So a
//! kind is withheld by the device that receives: it passes over the files of
//! a device that does not give it that kind ([`kinds_from`]), as if they
//! were not there. Its ledger is not touched by them, so they are neither a
//! deletion nor a reason to write anything back.
//!
//! **Earlier versions** do not say what they give ([`Said::Older`]): what
//! was chosen on this device before counts for them until they are updated.
//! An earlier version does not read what it is given either, so the audio it
//! is offered is cut here ([`offered`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::scope::{Parts, Scope};
use crate::scope_file::{Local, Take};
use crate::settings::Switches;

/// What one device is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    /// The whole library, or the ticked playlists and collections, with
    /// their tracks and audio files.
    pub scope: Scope,
    /// The kinds of settings.
    pub kinds: Switches,
}

/// What a device gives each other one, by that one's directory name.
pub type Gives = BTreeMap<String, Given>;

impl Given {
    pub const fn nothing() -> Self {
        Self {
            scope: Scope::Parts(Parts {
                collections: BTreeSet::new(),
                collection_ids: BTreeSet::new(),
                playlists: BTreeSet::new(),
                without: BTreeSet::new(),
                unreadable: false,
            }),
            kinds: Switches::NONE,
        }
    }

    /// Reads what another device wrote, each part by itself: what this
    /// version cannot read is not given, never more than was meant.
    fn from_value(value: &Value) -> Self {
        let kind = |name: &str| value["settings"][name].as_bool().unwrap_or(false);
        Self {
            scope: Scope::from_value(&value["music"]),
            kinds: Switches {
                mappings: kind("mappings"),
                kits: kind("kits"),
                prefs: kind("prefs"),
            },
        }
    }
}

impl Serialize for Given {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        json!({ "music": self.scope, "settings": self.kinds }).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Given {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::from_value(&Value::deserialize(d)?))
    }
}

/// What another device's catalog file says it gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said<'a> {
    /// Its file is not here yet, or cannot be read.
    NotHere,
    /// It was written by a version that does not say.
    Older,
    Told(&'a Gives),
}

impl Said<'_> {
    fn to(&self, own: &str) -> Option<Given> {
        match self {
            Self::Told(gives) => Some(gives.get(own).cloned().unwrap_or_else(Given::nothing)),
            Self::NotHere | Self::Older => None,
        }
    }
}

/// What the device with the directory name `own` takes of another one that
/// says `said`. `before`: what was chosen here for it by an earlier version
/// of this app, and whether anything flows with it now (`held`: it is
/// paused, or syncing is off).
pub fn taken(said: Said<'_>, own: &str, before: &Local) -> Local {
    if before.held || said == Said::Older {
        return Local {
            // An earlier version does not say what it no longer gives.
            settled: false,
            ..before.clone()
        };
    }
    let Some(given) = said.to(own) else {
        return Local {
            held: true,
            settled: false,
            ..before.clone()
        };
    };
    let scope = match given.scope {
        Scope::Parts(mut parts) => {
            parts
                .collection_ids
                .retain(|id| !before.refused.contains(id));
            if parts.collection_ids.is_empty() {
                parts.without.clear();
            }
            Scope::Parts(parts)
        }
        Scope::Whole => Scope::Whole,
    };
    Local {
        no_audio: scope == Given::nothing().scope,
        scope,
        held: false,
        ..before.clone()
    }
}

/// The kinds of settings taken of a device that is not listed here, whose
/// files came through listed ones: what it gives to one of those, which
/// gives it on (`through`: each listed device and the kinds taken of it).
/// So an edit made two devices away still arrives.
pub fn kinds_through(
    said: Said<'_>,
    through: &BTreeMap<String, Switches>,
    before: Switches,
) -> Switches {
    let Said::Told(gives) = said else {
        return kinds_from(said, "", before);
    };
    through.iter().fold(Switches::NONE, |all, (dir, taken)| {
        let given = gives.get(dir).map_or(Switches::NONE, |g| g.kinds);
        all.or(given.and(*taken))
    })
}

/// The kinds of settings `own` takes of a device that says `said`;
/// `before`: this device's switches of an earlier version.
pub fn kinds_from(said: Said<'_>, own: &str, before: Switches) -> Switches {
    match said {
        Said::Older => before,
        _ => said.to(own).map_or(Switches::NONE, |g| g.kinds),
    }
}

/// The audio a device is offered: what it says it takes, and no more than it
/// is given (`given`: the tracks of that; `None`: the whole library).
pub fn offered(take: &Take, given: Option<&BTreeSet<String>>) -> Take {
    match (take, given) {
        (_, None) => take.clone(),
        (Take::Whole, Some(given)) => Take::Tracks(given.clone()),
        (Take::Tracks(take), Some(given)) => {
            Take::Tracks(take.intersection(given).cloned().collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    fn parts(collections: &[&str], playlists: &[&str]) -> Scope {
        Scope::Parts(Parts {
            collection_ids: set(collections),
            playlists: set(playlists),
            ..Parts::default()
        })
    }

    fn gives(scope: Scope, kinds: Switches) -> Gives {
        [("pad".to_owned(), Given { scope, kinds })].into()
    }

    /// Chosen here by an earlier version: everything.
    fn all_before() -> Local {
        Local::default()
    }

    #[test]
    fn a_device_takes_exactly_what_it_is_given() {
        let some = gives(parts(&["c1"], &["p1"]), Switches::default());
        let now = taken(Said::Told(&some), "pad", &all_before());
        assert_eq!(now.scope, parts(&["c1"], &["p1"]));
        assert!(!now.held && !now.no_audio, "with its audio");
        let whole = gives(Scope::Whole, Switches::NONE);
        let none_before = Local {
            scope: parts(&[], &[]),
            no_audio: true,
            ..Local::default()
        };
        let now = taken(Said::Told(&whole), "pad", &none_before);
        assert!(now.scope.is_whole() && !now.no_audio, "the sender decides");
    }

    #[test]
    fn a_device_that_is_not_named_takes_nothing() {
        let other = gives(Scope::Whole, Switches::default());
        let now = taken(Said::Told(&other), "phone", &all_before());
        assert_eq!(now.scope, parts(&[], &[]));
        assert!(now.no_audio && !now.held);
        let kinds = kinds_from(Said::Told(&other), "phone", Switches::default());
        assert_eq!(kinds, Switches::NONE);
    }

    #[test]
    fn an_earlier_version_is_taken_as_was_chosen_before() {
        assert_eq!(taken(Said::Older, "pad", &all_before()), all_before());
        let before = Switches {
            kits: false,
            ..Switches::default()
        };
        assert_eq!(kinds_from(Said::Older, "pad", before), before);
    }

    #[test]
    fn nothing_is_taken_before_the_list_is_here_or_while_paused() {
        assert!(taken(Said::NotHere, "pad", &all_before()).held);
        assert_eq!(
            kinds_from(Said::NotHere, "pad", Switches::default()),
            Switches::NONE
        );
        let paused = Local {
            held: true,
            ..Local::default()
        };
        let whole = gives(Scope::Whole, Switches::default());
        assert!(taken(Said::Told(&whole), "pad", &paused).held);
    }

    #[test]
    fn an_earlier_version_is_offered_no_more_than_it_is_given() {
        let given = set(&["u1", "u2"]);
        let ask = Take::Tracks(set(&["u2", "u3"]));
        assert_eq!(
            offered(&Take::Whole, Some(&given)),
            Take::Tracks(given.clone())
        );
        assert_eq!(offered(&ask, Some(&given)), Take::Tracks(set(&["u2"])));
        assert_eq!(offered(&ask, None), ask);
    }

    #[test]
    fn a_collection_left_out_here_is_not_taken() {
        let some = gives(parts(&["c1", "c2"], &[]), Switches::default());
        let before = Local {
            refused: set(&["c1"]),
            ..Local::default()
        };
        assert_eq!(
            taken(Said::Told(&some), "pad", &before).scope,
            parts(&["c2"], &[])
        );
    }

    #[test]
    fn a_kind_comes_through_a_device_that_gives_it_on() {
        let mac = |prefs| {
            let kinds = Switches {
                prefs,
                ..Switches::NONE
            };
            BTreeMap::from([("mac".to_owned(), kinds)])
        };
        let there: Gives = [(
            "mac".to_owned(),
            Given {
                scope: parts(&[], &[]),
                kinds: Switches::default(),
            },
        )]
        .into();
        let before = Switches::default();
        let got = kinds_through(Said::Told(&there), &mac(true), before);
        assert!(got.prefs && !got.kits, "only what the Mac gives on");
        let none = kinds_through(Said::Told(&there), &mac(false), before);
        assert_eq!(none, Switches::NONE);
        assert_eq!(kinds_through(Said::Older, &mac(true), before), before);
    }

    #[test]
    fn what_cannot_be_read_is_not_given() {
        let there = gives(
            parts(&["c1"], &["p1"]),
            Switches {
                kits: false,
                ..Switches::default()
            },
        );
        let text = serde_json::to_string(&there).expect("written");
        assert_eq!(serde_json::from_str::<Gives>(&text).expect("read"), there);
        let odd =
            r#"{"pad":{"music":{"kind":"later"},"settings":{"mappings":1,"prefs":true}},"tv":7}"#;
        let odd: Gives = serde_json::from_str(odd).expect("read");
        assert_eq!(odd["tv"].kinds, Switches::NONE);
        assert!(!odd["pad"].scope.is_whole());
        let kinds = odd["pad"].kinds;
        assert!(kinds.prefs && !kinds.mappings && !kinds.kits);
    }
}
