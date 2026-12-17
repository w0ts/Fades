//! Tracks that leave a shared collection, the rules: a track that is no
//! longer in a shared collection's folders on one device leaves it on the
//! other too. What becomes of its file there is the app's: it goes to the
//! trash, or is kept for as long as something else there points to it
//! ([`Kept`]).
//!
//! Each device compares the tracks a shared collection holds with those it
//! held at the last look ([`Shared::looked`]); one that is gone is said as a
//! last-writer-wins register ("left", in the summary), and one put back says
//! so too. The other device folds the registers in ([`Shared::merged`]) and
//! does what they say ([`Shared::due`]).
//!
//! Nothing leaves on a guess: the first look at a collection and a folder
//! taken off it only note what is there, a track whose file or folder cannot
//! be looked at stays in it, and most of it gone at once waits for the
//! person's answer ([`Removal`], [`Shared::replied`]): until then the other
//! device is told nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::clock::Clock;
use crate::pair::Entry;

/// Which tracks (by identity) left a collection: `on`, it left.
pub type Left = BTreeMap<String, Entry>;

/// No more than this many tracks gone at once are always taken as removed.
const FEW: usize = 20;

/// Tracks found gone within this long of each other count as one removal:
/// a look while files are still being deleted sees only part of them.
const AT_ONCE_MS: u64 = 10 * 60 * 1000;

/// Most of a collection gone at once here: the person is asked whether it
/// leaves the other devices too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Removal {
    /// When these tracks were found gone (another value when they change):
    /// an answer is about this removal and no later one.
    pub at: u64,
    pub tracks: BTreeSet<String>,
    /// How many tracks the collection had.
    pub of: usize,
}

/// What the person says about a [`Removal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// The tracks leave the other devices too.
    Remove,
    /// They stay there, and come back here.
    Keep,
}

/// The answer to the removal found at `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replied {
    pub at: u64,
    pub reply: Reply,
}

/// The answers no round went by yet, by collection.
pub type Replies = BTreeMap<String, Replied>;

/// A collection as a look finds it: its folders, and each track of it with
/// its audio here, by identity, with its file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    pub folders: BTreeSet<String>,
    pub members: BTreeMap<String, String>,
    /// Tracks of the last look that are not here any more but have not left:
    /// their file still is where it was (an older library put back, a track
    /// removed from the library only), or their folder cannot be read now (a
    /// drive that is not connected).
    pub in_place: BTreeSet<String>,
}

/// What one shared collection held at the last look, and what left it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shared {
    /// It was looked at before.
    pub looked: bool,
    pub folders: BTreeSet<String>,
    pub members: BTreeMap<String, String>,
    #[serde(deserialize_with = "crate::pair::readable_entries")]
    pub left: Left,
    /// The tracks that left it here too (taken out here, or moved out
    /// because they left on another device).
    pub gone: BTreeSet<String>,
    /// Where the files moved out were, and where they are now (the app's).
    pub moved: BTreeMap<String, (String, String)>,
    /// Most of it gone at once, waiting for the person's answer. Its tracks
    /// stay in `members`.
    pub asks: Option<Removal>,
    /// Tracks that are to come back here (the person keeps them on the other
    /// devices, or they were put back there and have no file here any more):
    /// those devices offer them again, whoever added them.
    pub back: BTreeSet<String>,
    /// Tracks that left on another device and that only playlists hold here:
    /// looked at again next time, once that device's edits of the playlists
    /// are in too.
    pub waits: BTreeSet<String>,
    /// The tracks a look here found gone and passed on, with when (ms):
    /// those of the last [`AT_ONCE_MS`] count with the next ones found.
    pub recent: BTreeMap<String, u64>,
}

/// A file that stayed on this device though its track left a shared
/// collection, because something else here pointed to it then. Once nothing
/// does it goes to the trash, as it would have at once: the only files a
/// later look ever takes. The state is about this file at this very place
/// and this track: of any other, or once it is moved, nothing here speaks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub file: String,
    /// The collections it left (their identities).
    pub from: BTreeSet<String>,
    /// The device that removed it (its ID).
    pub by: String,
    /// It is still in those collections' folders, which are another
    /// collection's too: it is no member of them any more all the same.
    pub in_place: bool,
}

impl Kept {
    /// Keeps only the collections `still` is true of; whether the state is
    /// to stay: in the folder of no collection it left, a file is like any
    /// other.
    pub fn retain_from(&mut self, still: impl Fn(&String) -> bool) -> bool {
        if self.in_place {
            self.from.retain(still);
        }
        !(self.in_place && self.from.is_empty())
    }
}

/// What a collection's registers ask of this device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Due {
    /// Tracks to take out: identity and file.
    pub leave: Vec<(String, String)>,
    /// Tracks to put back (they left here because of another device).
    pub back: Vec<String>,
}

impl Shared {
    fn say(&mut self, uid: &str, on: bool, now_ms: u64, device: &str) {
        let at = Clock::after(self.left.values().map(|e| &e.at).max(), now_ms, device);
        self.left.insert(uid.to_owned(), Entry { on, at });
    }

    /// Says that `uids` left, now.
    fn say_left(&mut self, uids: &BTreeSet<String>, now_ms: u64, device: &str) {
        let mut last = self.left.values().map(|e| &e.at).max().cloned();
        for uid in uids {
            let at = Clock::after(last.as_ref(), now_ms, device);
            last = Some(at.clone());
            self.left.insert(uid.clone(), Entry { on: true, at });
            self.gone.insert(uid.clone());
        }
    }

    /// With the person's answer to the removal that waits: passed on to the
    /// other devices, or forgotten, and then the tracks to bring back here.
    /// An answer to another removal changes nothing.
    #[must_use]
    pub fn replied(&self, r: &Replied, now_ms: u64, device: &str) -> (Self, BTreeSet<String>) {
        let mut next = self.clone();
        let Some(asked) = next.asks.take_if(|a| a.at == r.at) else {
            return (next, BTreeSet::new());
        };
        next.members.retain(|uid, _| !asked.tracks.contains(uid));
        next.recent.retain(|uid, _| !asked.tracks.contains(uid));
        match r.reply {
            Reply::Remove => {
                next.say_left(&asked.tracks, now_ms, device);
                (next, BTreeSet::new())
            }
            Reply::Keep => {
                // Pieces passed on before the question stay there too.
                let passed: Vec<String> = asked
                    .tracks
                    .iter()
                    .filter(|u| self.has_left(u))
                    .cloned()
                    .collect();
                for uid in passed {
                    next.say(&uid, false, now_ms, device);
                }
                (next, asked.tracks)
            }
        }
    }

    fn has_left(&self, uid: &str) -> bool {
        self.left.get(uid).is_some_and(|e| e.on)
    }

    /// Whether the collection let go of `uid`: it left on some device, and
    /// this is no first look, which puts both devices' tracks together.
    pub fn let_go(&self, uid: &str) -> bool {
        self.looked && self.has_left(uid)
    }

    /// With what another device said, the later word of each track's.
    #[must_use]
    pub fn merged(&self, theirs: &Left) -> Self {
        let mut next = self.clone();
        for (uid, e) in theirs {
            if next.left.get(uid).is_none_or(|mine| mine.at < e.at) {
                next.left.insert(uid.clone(), e.clone());
            }
        }
        next
    }

    /// After a look: what was taken out or put back here since the last one
    /// is said, by `device` now.
    #[must_use]
    pub fn looked(&self, now: &Look, now_ms: u64, device: &str) -> Self {
        let mut next = self.clone();
        next.looked = true;
        next.back
            .retain(|u| !now.members.contains_key(u) && !self.has_left(u));
        next.folders.clone_from(&now.folders);
        next.members.clone_from(&now.members);
        for (uid, file) in &self.members {
            if now.in_place.contains(uid) {
                next.members.insert(uid.clone(), file.clone());
            }
        }
        if !self.looked {
            // Sharing starts: both devices' tracks together, whatever left
            // an earlier share.
            let there = now.members.keys().filter(|u| self.has_left(u));
            for uid in there.cloned().collect::<Vec<_>>() {
                next.say(&uid, false, now_ms, device);
            }
            return next;
        }
        // A file still here under another identity (two tracks found to be
        // the same one) has not left.
        let files: BTreeSet<&String> = now.members.values().collect();
        let missing: Vec<&String> = self
            .members
            .iter()
            .filter(|(uid, file)| {
                !now.members.contains_key(*uid)
                    && !files.contains(file)
                    && !now.in_place.contains(*uid)
            })
            .map(|(uid, _)| uid)
            .collect();
        let (said, unsaid): (BTreeSet<String>, BTreeSet<String>) =
            missing.into_iter().cloned().partition(|u| self.has_left(u));
        next.gone.extend(said);
        next.asks = None;
        // What this device passed on lately and is still gone.
        next.recent.retain(|uid, at| {
            now_ms.saturating_sub(*at) < AT_ONCE_MS && !now.members.contains_key(uid)
        });
        if self.folders.is_subset(&now.folders) {
            next.asks = self.to_ask(&unsaid, &next.recent, now_ms);
            if next.asks.is_some() {
                // Still of the collection until the answer.
                let kept = unsaid.iter().filter_map(|u| self.members.get_key_value(u));
                next.members
                    .extend(kept.map(|(u, f)| (u.clone(), f.clone())));
            } else {
                next.say_left(&unsaid, now_ms, device);
                next.recent
                    .extend(unsaid.iter().map(|u| (u.clone(), now_ms)));
            }
        }
        let back = now
            .members
            .keys()
            .filter(|u| !self.members.contains_key(*u) && self.gone.contains(*u));
        for uid in back {
            next.gone.remove(uid);
            if self.has_left(uid) {
                next.say(uid, false, now_ms, device);
            }
        }
        next
    }

    /// The question about the tracks `gone` now and not said: most of the
    /// collection at once (with what was passed on in the last minutes,
    /// `recent`), or more of what is asked about already (which waits for
    /// its answer however few come to be left of it).
    fn to_ask(
        &self,
        gone: &BTreeSet<String>,
        recent: &BTreeMap<String, u64>,
        now_ms: u64,
    ) -> Option<Removal> {
        let before = self.asks.as_ref();
        let waits = before.is_some_and(|a| !a.tracks.is_disjoint(gone));
        if waits {
            return Some(self.removal(gone.clone(), self.members.len(), now_ms));
        }
        if gone.is_empty() {
            return None;
        }
        let pieces = gone.len() + recent.len();
        let of = self.members.len() + recent.len();
        if pieces > FEW && pieces * 2 > of {
            let tracks = gone.iter().chain(recent.keys()).cloned().collect();
            return Some(self.removal(tracks, of, now_ms));
        }
        None
    }

    /// The question about `tracks` of a collection of `of`: the one asked
    /// already when it is about the same tracks.
    fn removal(&self, tracks: BTreeSet<String>, of: usize, now_ms: u64) -> Removal {
        let at = match self.asks.as_ref() {
            Some(a) if a.tracks == tracks => a.at,
            Some(a) => now_ms.max(a.at + 1),
            None => now_ms,
        };
        Removal { at, tracks, of }
    }

    /// What the registers ask of this device, where `now` is what the
    /// collection holds. Nothing before the first look.
    pub fn due(&self, now: &Look) -> Due {
        if !self.looked {
            return Due::default();
        }
        let leave = self
            .left
            .iter()
            .filter(|(uid, e)| e.on && !self.gone.contains(*uid))
            .filter_map(|(uid, _)| {
                let file = now.members.get(uid).or_else(|| self.members.get(uid))?;
                Some((uid.clone(), file.clone()))
            })
            .collect();
        let back = self
            .gone
            .iter()
            .filter(|uid| self.left.get(*uid).is_some_and(|e| !e.on))
            .cloned()
            .collect();
        Due { leave, back }
    }
}

/// Every shared collection's, by its identity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Leaving {
    pub collections: BTreeMap<String, Shared>,
    /// The files that stayed, by track. Apart from the collections: one that
    /// is not shared any more does not take it along.
    pub kept: BTreeMap<String, Kept>,
    /// Tracks that left and are not here: not fetched again from a device
    /// that does not know yet.
    pub aside: BTreeSet<String>,
}

impl Leaving {
    /// What was kept in `file`; nothing when it is missing or cannot be
    /// read (the next look only notes what is there).
    pub fn read(file: &Path) -> Self {
        std::fs::read(file)
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, file: &Path) -> crate::error::Result<()> {
        let text = serde_json::to_string(self).unwrap_or_default();
        crate::scope_file::replace(file, &text).map(|_| ())
    }

    /// The same with the files that moved on this device at their new
    /// places (`place`: where a file is now, when it moved). Nothing else
    /// changes: a file that moved did not leave anything.
    #[must_use]
    pub fn with_files_moved(&self, place: impl Fn(&str) -> Option<String>) -> Self {
        let mut next = self.clone();
        let follow = |file: &mut String| {
            if let Some(now) = place(file) {
                *file = now;
            }
        };
        for shared in next.collections.values_mut() {
            shared.members.values_mut().for_each(follow);
            for (home, left) in shared.moved.values_mut() {
                follow(home);
                follow(left);
            }
        }
        next.kept.values_mut().for_each(|k| follow(&mut k.file));
        next
    }

    /// The removals that wait for an answer, by collection.
    pub fn asks(&self) -> BTreeMap<String, Removal> {
        let asked = |(id, s): (&String, &Shared)| Some((id.clone(), s.asks.clone()?));
        self.collections.iter().filter_map(asked).collect()
    }

    /// The tracks to come back here, by collection.
    pub fn back(&self) -> BTreeMap<String, BTreeSet<String>> {
        self.collections
            .iter()
            .filter(|(_, s)| !s.back.is_empty())
            .map(|(id, s)| (id.clone(), s.back.clone()))
            .collect()
    }

    /// What this device says left each collection.
    pub fn said(&self) -> BTreeMap<String, Left> {
        self.collections
            .iter()
            .filter(|(_, s)| !s.left.is_empty())
            .map(|(id, s)| (id.clone(), s.left.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: &str = "MAC";
    const PAD: &str = "PAD";

    fn look(uids: &[&str]) -> Look {
        Look {
            folders: ["/m/Ingrid".to_owned()].into(),
            members: uids
                .iter()
                .map(|u| ((*u).to_owned(), format!("/m/Ingrid/{u}.mp3")))
                .collect(),
            ..Look::default()
        }
    }

    fn leaves(s: &Shared, now: &Look) -> Vec<String> {
        s.due(now).leave.into_iter().map(|(uid, _)| uid).collect()
    }

    /// A file that moves on a device did not leave: what is kept says where
    /// it is now, and the look after it, in other folders, finds nothing
    /// gone.
    #[test]
    fn files_that_moved_are_followed_and_have_not_left() {
        let before = Leaving {
            collections: [(
                "i".to_owned(),
                Shared::default().looked(&look(&["a", "b"]), 1, MAC),
            )]
            .into(),
            kept: [(
                "k".to_owned(),
                Kept {
                    file: "/m/Ingrid/b.mp3".to_owned(),
                    ..Kept::default()
                },
            )]
            .into(),
            ..Leaving::default()
        };
        let place = |f: &str| f.strip_prefix("/m/").map(|rest| format!("/new/{rest}"));
        let after = before.with_files_moved(place);
        assert_eq!(after.kept["k"].file, "/new/Ingrid/b.mp3");
        let now = Look {
            folders: ["/new/Ingrid".to_owned()].into(),
            members: ["a", "b"]
                .map(|u| (u.to_owned(), format!("/new/Ingrid/{u}.mp3")))
                .into(),
            ..Look::default()
        };
        let shared = &after.collections["i"];
        assert_eq!(shared.members, now.members);
        let next = shared.looked(&now, 2, MAC);
        assert!(next.left.is_empty() && next.asks.is_none());
        assert_eq!(before.with_files_moved(|_| None), before);
    }

    #[test]
    fn a_track_taken_out_here_leaves_there_once_and_can_come_back() {
        let both = look(&["a", "b"]);
        let mac = Shared::default().looked(&both, 1, MAC);
        let pad = Shared::default().looked(&both, 1, PAD);
        assert!(mac.left.is_empty(), "the first look says nothing");
        let mac = mac.looked(&look(&["a"]), 2, MAC);
        let pad = pad.merged(&mac.left);
        assert_eq!(leaves(&pad, &both), ["b"]);
        // It waits (a deck has it): still due, nothing new is said.
        let waits = pad.looked(&both, 3, PAD);
        assert_eq!(
            (waits.left.clone(), leaves(&waits, &both)),
            (pad.left.clone(), vec!["b".to_owned()])
        );
        // Moved out: done, and no word of its own.
        let pad = waits.looked(&look(&["a"]), 4, PAD);
        assert_eq!(pad.left, mac.left);
        assert_eq!(leaves(&pad, &look(&["a"])), Vec::<String>::new());
        // Put back on the Mac: it comes back on the iPad.
        let mac = mac.looked(&both, 5, MAC);
        let pad = pad.merged(&mac.left);
        assert_eq!(pad.due(&look(&["a"])).back, ["b"]);
        let pad = pad.looked(&both, 6, PAD);
        assert_eq!(
            (pad.left.clone(), pad.due(&both)),
            (mac.left, Due::default())
        );
    }

    #[test]
    fn a_copy_that_comes_late_still_leaves() {
        let mac = Shared::default()
            .looked(&look(&["a"]), 1, MAC)
            .looked(&look(&[]), 2, MAC);
        let pad = Shared::default()
            .looked(&look(&[]), 1, PAD)
            .merged(&mac.left);
        let pad = pad.looked(&look(&["a"]), 3, PAD);
        assert_eq!(leaves(&pad, &look(&["a"])), ["a"]);
    }

    #[test]
    fn nothing_leaves_on_a_guess() {
        let uids: Vec<String> = (0..60).map(|n| format!("u{n}")).collect();
        let all: Vec<&str> = uids.iter().map(String::as_str).collect();
        let full = Shared::default().looked(&look(&all), 1, MAC);
        let mut other_folder = look(&["u0"]);
        other_folder.folders = ["/m/Elsewhere".to_owned()].into();
        assert!(
            full.looked(&other_folder, 2, MAC).left.is_empty(),
            "its folder was taken off"
        );
        // Sharing starts again: what left an earlier share stays here.
        let earlier = Shared::default()
            .looked(&look(&["a"]), 1, PAD)
            .looked(&look(&[]), 2, PAD);
        let again = Shared::default().merged(&earlier.left);
        assert_eq!(again.due(&look(&["a"])), Due::default());
        let again = again.looked(&look(&["a"]), 3, MAC);
        assert!(!again.left["a"].on && leaves(&again, &look(&["a"])).is_empty());
    }

    /// 60 tracks at the first look, the first `n` of them after.
    fn most_gone(n: usize) -> (Shared, Look) {
        let uids: Vec<String> = (0..60).map(|n| format!("u{n:02}")).collect();
        let all: Vec<&str> = uids.iter().map(String::as_str).collect();
        let full = Shared::default().looked(&look(&all), 1, MAC);
        (full, look(&all[..n]))
    }

    fn reply(s: &Shared, reply: Reply) -> Replied {
        let at = s.asks.as_ref().expect("asked").at;
        Replied { at, reply }
    }

    #[test]
    fn most_of_it_gone_at_once_is_asked_about_and_nothing_is_said() {
        let (full, few) = most_gone(10);
        let asked = full.looked(&few, 2, MAC);
        let removal = asked.asks.clone().expect("asked");
        assert_eq!((removal.tracks.len(), removal.of), (50, 60));
        assert!(asked.left.is_empty() && asked.gone.is_empty());
        // However long it takes, and the same question.
        let later = asked.looked(&few, 9, MAC);
        assert_eq!(later, asked);
        // Half of it, or few, is taken as removed.
        let (full, half) = most_gone(30);
        let next = full.looked(&half, 2, MAC);
        assert_eq!((next.asks, next.left.len()), (None, 30));
        let uids: Vec<String> = (0..20).map(|n| format!("u{n}")).collect();
        let all: Vec<&str> = uids.iter().map(String::as_str).collect();
        let small = Shared::default().looked(&look(&all), 1, MAC);
        let next = small.looked(&look(&[]), 2, MAC);
        assert_eq!((next.asks, next.left.len()), (None, 20));
    }

    /// A large removal seen in pieces (a look while files were still being
    /// deleted): the pieces of the last 10 minutes count together, and Keep
    /// brings the pieces already passed on back too.
    #[test]
    fn most_of_it_gone_in_pieces_within_ten_minutes_is_asked_about() {
        let uids: Vec<String> = (0..60).map(|n| format!("u{n:02}")).collect();
        let all: Vec<&str> = uids.iter().map(String::as_str).collect();
        let full = Shared::default().looked(&look(&all), 1, MAC);
        let first = full.looked(&look(&all[15..]), 2, MAC);
        assert_eq!(
            (first.asks.is_none(), first.left.len()),
            (true, 15),
            "few: passed on"
        );
        let minute = 60_000;
        let second = first.looked(&look(&all[35..]), 2 + 5 * minute, MAC);
        let removal = second
            .asks
            .clone()
            .expect("35 of 60 within 10 minutes: asked");
        assert_eq!((removal.tracks.len(), removal.of), (35, 60));
        assert_eq!(
            second.left.len(),
            15,
            "the second piece waits for the answer"
        );
        let (kept, back) = second.replied(&reply(&second, Reply::Keep), 3 + 5 * minute, MAC);
        assert_eq!(back.len(), 35, "all of it comes back here");
        assert!(
            kept.left.values().all(|e| !e.on),
            "and stays on the other devices"
        );
        // Pieces further apart are each a removal of their own.
        let later = first.looked(&look(&all[35..]), 2 + 11 * minute, MAC);
        assert_eq!((later.asks, later.left.len()), (None, 35));
    }

    #[test]
    fn remove_passes_the_removal_on_and_a_later_one_is_asked_again() {
        let (full, few) = most_gone(10);
        let asked = full.looked(&few, 2, MAC);
        let (next, back) = asked.replied(&reply(&asked, Reply::Remove), 3, MAC);
        let next = next.looked(&few, 4, MAC);
        assert!(back.is_empty() && next.asks.is_none());
        assert_eq!((next.left.len(), next.gone.len()), (50, 50));
        assert_eq!(next.members.len(), 10);
        // All of it back, then gone again: another question, and the old
        // answer is not one to it.
        let (_, all) = most_gone(60);
        let again = next.looked(&all, 5, MAC).looked(&few, 6, MAC);
        let old = reply(&asked, Reply::Remove);
        let (same, back) = again.replied(&old, 7, MAC);
        assert!(same == again && back.is_empty() && again.asks.is_some());
    }

    #[test]
    fn keep_says_nothing_and_asks_once() {
        let (full, few) = most_gone(10);
        let asked = full.looked(&few, 2, MAC);
        let (mut next, back) = asked.replied(&reply(&asked, Reply::Keep), 3, MAC);
        assert_eq!(back.len(), 50);
        next.back = back;
        let next = next.looked(&few, 4, MAC);
        assert!(next.asks.is_none() && next.left.is_empty(), "nothing left");
        assert_eq!(next.back.len(), 50, "until they are here");
        // Here again: as any other track, and taken out later, it leaves.
        let (_, all) = most_gone(60);
        let next = next.looked(&all, 5, MAC);
        assert!(next.back.is_empty() && next.left.is_empty());
        let (_, fewer) = most_gone(59);
        assert_eq!(next.looked(&fewer, 6, MAC).left.len(), 1);
    }

    #[test]
    fn what_is_asked_about_follows_what_is_gone() {
        let (full, few) = most_gone(10);
        let asked = full.looked(&few, 2, MAC);
        // Some put back: the question is about the rest, however few.
        let (_, most) = most_gone(55);
        let rest = asked.looked(&most, 3, MAC);
        assert_eq!(rest.asks.as_ref().map(|a| a.tracks.len()), Some(5));
        assert_ne!(
            rest.asks.as_ref().map(|a| a.at),
            asked.asks.as_ref().map(|a| a.at)
        );
        assert!(rest.left.is_empty(), "nothing before an answer");
        // All put back, or their drive not connected: nothing to ask.
        let (_, all) = most_gone(60);
        assert!(asked.looked(&all, 4, MAC).asks.is_none());
        let away = Look {
            in_place: asked.asks.as_ref().expect("asked").tracks.clone(),
            ..few
        };
        let waits = asked.looked(&away, 4, MAC);
        assert!(waits.asks.is_none() && waits.left.is_empty());
        assert_eq!(waits.members.len(), 60, "still of the collection");
        // The other device says they left: no question about that.
        let pad = Shared::default().looked(&all, 1, PAD);
        let (pad, _) = {
            let asked = pad.looked(&most_gone(10).1, 5, PAD);
            asked.replied(&reply(&asked, Reply::Remove), 6, PAD)
        };
        let told = asked.merged(&pad.left).looked(&most_gone(10).1, 7, MAC);
        assert!(told.asks.is_none() && told.gone.len() == 50);
    }

    #[test]
    fn a_file_whose_row_went_is_still_known_and_the_state_is_read_back() {
        let pad = Shared::default().looked(&look(&["a"]), 1, PAD);
        let mac = Shared::default()
            .looked(&look(&["a"]), 1, MAC)
            .looked(&look(&[]), 2, MAC);
        let pad = pad.merged(&mac.left);
        assert_eq!(
            pad.due(&look(&[])).leave,
            [("a".to_owned(), "/m/Ingrid/a.mp3".to_owned())]
        );
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("leaving.json");
        let state = Leaving {
            collections: [("c".to_owned(), pad)].into(),
            kept: [("u9".to_owned(), Kept::default())].into(),
            aside: ["u8".to_owned()].into(),
        };
        state.write(&file).expect("written");
        assert_eq!(Leaving::read(&file), state);
        std::fs::write(&file, "broken").expect("broken");
        assert_eq!(Leaving::read(&file), Leaving::default());
    }
}
