//! What someone else shares with this device, and what the person said to
//! it: each newly shared playlist (or folder) is asked about once, and
//! nothing of it comes in before a yes. A no is remembered until the host
//! unshares it and shares it anew. The rules only; the manifest is read by
//! `syncdata::share_in` and the answers live in the settings.

use std::collections::{BTreeMap, BTreeSet};

use fades_syncdata::share_in::ManifestList;

use super::guests::{Answered, Fetched, Guest};
use super::settings::SyncSettings;

/// What each guest offers, by its ID as listed.
pub(crate) type Offered = BTreeMap<String, Vec<ManifestList>>;

/// One thing a guest shares, as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Theirs {
    pub list: String,
    pub since: u64,
    pub name: String,
    /// `None`: not answered yet.
    pub accepted: Option<bool>,
}

/// One question: what to ask about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    /// The guest's ID as listed.
    pub host: String,
    /// Who to name in the question.
    pub from: String,
    pub list: String,
    pub since: u64,
    pub name: String,
}

fn shown(l: &ManifestList) -> String {
    if l.name.is_empty() {
        crate::i18n::tr("a playlist").to_owned()
    } else {
        l.name.clone()
    }
}

/// The answer given about `l`, as it is shared now.
fn answer_of(guest: &Guest, l: &ManifestList) -> Option<bool> {
    guest
        .answers
        .iter()
        .find(|a| a.list == l.key && a.since == l.since)
        .map(|a| a.accepted)
}

/// What `guest` shares, with what was said to each.
pub(crate) fn theirs(guest: &Guest, offered: &[ManifestList]) -> Vec<Theirs> {
    offered
        .iter()
        .map(|l| Theirs {
            list: l.key.clone(),
            since: l.since,
            name: shown(l),
            accepted: answer_of(guest, l),
        })
        .collect()
}

/// The guest once its list of what it shares was read: answers about what is
/// no longer shared are forgotten (shared anew, it is asked again), and what
/// needs no question counts as accepted: what an earlier version's "receive
/// their playlists" switch covered, and what is here already (`held`).
pub(crate) fn reconciled(
    guest: &Guest,
    offered: &[ManifestList],
    held: &BTreeSet<String>,
) -> Guest {
    let mut next = guest.clone();
    next.answers.retain(|a| {
        offered
            .iter()
            .any(|l| l.key == a.list && l.since == a.since)
    });
    for l in offered {
        if answer_of(&next, l).is_none() && (guest.takes_shares || held.contains(&l.key)) {
            next.answers.push(Answered {
                list: l.key.clone(),
                since: l.since,
                accepted: true,
            });
            next.fetched = Fetched::All;
        }
    }
    if guest.takes_shares {
        next.fetched = Fetched::All;
    }
    next.takes_shares = false;
    next
}

/// The keys of what the person accepted from `guest`.
pub(crate) fn accepted(guest: &Guest) -> BTreeSet<String> {
    guest
        .answers
        .iter()
        .filter(|a| a.accepted)
        .map(|a| a.list.clone())
        .collect()
}

/// The next question: the first thing not answered of a guest that is
/// listed and not paused, while syncing is not switched off.
pub(crate) fn waiting(settings: &SyncSettings, offered: &Offered) -> Option<Offer> {
    if settings.off {
        return None;
    }
    settings
        .listed_guests()
        .filter(|g| g.connects())
        .find_map(|g| {
            let l = offered
                .get(&g.id)?
                .iter()
                .find(|l| answer_of(g, l).is_none())?;
            let from = if g.name.is_empty() {
                g.id.chars().take(7).collect()
            } else {
                g.name.clone()
            };
            Some(Offer {
                host: g.id.clone(),
                from,
                list: l.key.clone(),
                since: l.since,
                name: shown(l),
            })
        })
}

#[cfg(test)]
mod tests {
    use fades_bep::DeviceId;

    use super::*;

    fn list(key: &str, since: u64) -> ManifestList {
        ManifestList {
            key: key.into(),
            access: "read".into(),
            name: key.to_uppercase(),
            since,
        }
    }

    fn sam() -> (SyncSettings, String) {
        let sam = DeviceId::from_bytes([2; 32]);
        let s = SyncSettings::default()
            .with_guest_accepted(sam, "Sam", DeviceId::from_bytes([1; 32]))
            .expect("guest");
        (s, sam.to_string())
    }

    fn asked(s: &SyncSettings, offered: &[ManifestList]) -> Option<String> {
        let id = s.guests[0].id.clone();
        waiting(s, &[(id, offered.to_vec())].into()).map(|o| o.name)
    }

    #[test]
    fn each_new_share_is_asked_once_one_after_another() {
        let (s, id) = sam();
        let two = [list("a", 1), list("b", 1)];
        assert_eq!(asked(&s, &two).as_deref(), Some("A"));
        let s = s.with_answer(&id, "a", 1, false);
        assert_eq!(asked(&s, &two).as_deref(), Some("B"));
        let s = s.with_answer(&id, "b", 1, true);
        assert_eq!(asked(&s, &two), None);
        assert_eq!(accepted(&s.guests[0]), ["b".to_owned()].into());
        let states: Vec<_> = theirs(&s.guests[0], &two)
            .into_iter()
            .map(|t| t.accepted)
            .collect();
        assert_eq!(states, [Some(false), Some(true)]);
        assert_eq!(asked(&s.with_off(true), &[list("c", 1)]), None);
        assert_eq!(asked(&s.with_paused(&id, true), &[list("c", 1)]), None);
    }

    #[test]
    fn a_no_holds_until_the_host_unshares_and_shares_anew() {
        let (s, id) = sam();
        let s = s.with_answer(&id, "a", 1, false);
        let still = reconciled(&s.guests[0], &[list("a", 1)], &BTreeSet::new());
        assert_eq!(still.answers, s.guests[0].answers);
        // Unshared: forgotten.
        let gone = reconciled(&s.guests[0], &[], &BTreeSet::new());
        assert_eq!(gone.answers, []);
        // Shared anew without this device seeing the untick: asked too.
        let anew = reconciled(&s.guests[0], &[list("a", 2)], &BTreeSet::new());
        assert_eq!(anew.answers, []);
        let mut next = s.clone();
        next.guests[0] = anew;
        assert_eq!(asked(&next, &[list("a", 2)]).as_deref(), Some("A"));
    }

    #[test]
    fn the_old_switch_and_what_is_here_count_as_accepted() {
        let (s, _) = sam();
        let two = [list("a", 0), list("b", 0)];
        let mut old = s.guests[0].clone();
        old.takes_shares = true;
        let now = reconciled(&old, &two, &BTreeSet::new());
        assert!(!now.takes_shares);
        assert_eq!(now.fetched, Fetched::All);
        assert_eq!(accepted(&now).len(), 2);
        // What it shares later is asked about.
        let three = [list("a", 0), list("b", 0), list("c", 5)];
        let later = reconciled(&now, &three, &BTreeSet::new());
        assert_eq!(later, now);
        // A list that came as part of an accepted folder needs no question.
        let held = ["b".to_owned()].into();
        let part = reconciled(&s.guests[0], &two, &held);
        assert_eq!(accepted(&part), held);
        assert_eq!(part.fetched, Fetched::All);
    }
}
