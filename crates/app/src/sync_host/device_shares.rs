//! How much another own device says it takes of each collection here.

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::{Catalog, Take};

/// How much the device takes of a collection here, as it published.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Taking {
    /// It did not say (its list is not here, or an earlier version's).
    #[default]
    Unknown,
    Nothing,
    /// Some of its tracks: how many.
    Some(usize),
    All,
}

impl Taking {
    /// What `take` holds of the tracks `members` (`None`: not known).
    fn of(take: &Take, members: Option<&BTreeSet<String>>) -> Self {
        let taken = match take {
            Take::Whole => return Self::All,
            Take::Tracks(taken) if taken.is_empty() => return Self::Nothing,
            Take::Tracks(taken) => taken,
        };
        let Some(members) = members.filter(|m| !m.is_empty()) else {
            return Self::Unknown;
        };
        match members.intersection(taken).count() {
            0 => Self::Nothing,
            n if n == members.len() => Self::All,
            n => Self::Some(n),
        }
    }
}

/// How much one device takes of each collection here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Taken {
    /// By the collection's identity.
    by: BTreeMap<String, Taking>,
    /// Of any other.
    other: Taking,
    /// It takes something.
    some: bool,
}

impl Taken {
    /// From what the device says it takes (`None`: it does not say) and
    /// this device's own list, `own`.
    pub fn new(take: Option<&Take>, own: Option<&Catalog>) -> Self {
        let Some(take) = take else {
            return Self::default();
        };
        let by = own.into_iter().flat_map(|own| {
            own.collection_info
                .iter()
                .filter(|c| !c.id.is_empty())
                .map(|c| (c.id.clone(), Taking::of(take, own.collections.get(&c.name))))
        });
        Self {
            by: by.collect(),
            other: Taking::of(take, None),
            some: *take != Take::Tracks(BTreeSet::new()),
        }
    }

    /// It takes the whole library.
    pub fn whole(&self) -> bool {
        self.other == Taking::All
    }

    /// It takes some of the library's audio.
    pub fn some(&self) -> bool {
        self.some
    }

    /// How much it takes of the collection with this identity.
    pub fn of(&self, collection: &str) -> Taking {
        self.by.get(collection).copied().unwrap_or(self.other)
    }
}

/// The most letters of a device's name inside a sentence of its card.
const NAME_LETTERS: usize = 18;

/// A device's name, cut with an ellipsis when it is too long for a row that
/// is to stay on one line on a phone.
pub(crate) fn short_name(name: &str) -> String {
    if name.chars().count() <= NAME_LETTERS {
        return name.to_owned();
    }
    let start: String = name.chars().take(NAME_LETTERS - 1).collect();
    format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_cut_for_a_sentence() {
        assert_eq!(short_name("Exactly 18 letters"), "Exactly 18 letters");
        assert_eq!(
            short_name("The laptop in the back room"),
            "The laptop in the…"
        );
    }

    #[test]
    fn what_is_taken_is_told_per_collection() {
        let set = |uids: &[&str]| uids.iter().map(|u| (*u).to_owned()).collect();
        let info = |id: &str, name: &str| fades_syncdata::scope::CollectionInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            ..Default::default()
        };
        let own = Catalog {
            collections: [
                ("House".to_owned(), set(&["u1", "u2"])),
                ("Old".to_owned(), set(&["u3"])),
                ("Both".to_owned(), set(&["u1", "u3"])),
                ("Empty".to_owned(), set(&[])),
            ]
            .into(),
            collection_info: vec![
                info("h", "House"),
                info("o", "Old"),
                info("b", "Both"),
                info("e", "Empty"),
            ],
            ..Catalog::default()
        };
        let all_of = |taken: &Taken| ["h", "o", "b", "e", "?"].map(|id| taken.of(id));
        let some = Taken::new(Some(&Take::Tracks(set(&["u1", "u2"]))), Some(&own));
        assert_eq!(
            all_of(&some),
            [
                Taking::All,
                Taking::Nothing,
                Taking::Some(1),
                Taking::Unknown,
                Taking::Unknown
            ]
        );
        let none = Taken::new(Some(&Take::Tracks(set(&[]))), Some(&own));
        assert_eq!(
            all_of(&none),
            [Taking::Nothing; 5],
            "picked nothing is none"
        );
        let whole = Taken::new(Some(&Take::Whole), None);
        assert_eq!(all_of(&whole), [Taking::All; 5]);
        assert_eq!(all_of(&Taken::new(None, Some(&own))), [Taking::Unknown; 5]);
    }
}
