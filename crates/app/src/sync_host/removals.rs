//! Most of a shared collection gone at once on this device: the person is
//! asked whether the tracks leave the other devices too (the rules are
//! `fades_syncdata::leaving`). Until the answer nothing is removed anywhere
//! and nothing that went is fetched again. An answer is written down at once
//! and done by the next round, so it counts after a restart too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use fades_syncdata::leaving::{Leaving, Removal, Replied, Replies, Reply};
use fades_syncdata::pair;

use super::SyncHost;
use super::schedule::Why;
use super::settings::{SyncDevice, SyncSettings};
use crate::collections::Collections;

/// A removal as it is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Question {
    /// The collection's identity and name.
    pub id: String,
    pub name: String,
    /// The removal asked about (its `Removal::at`).
    pub at: u64,
    /// How many tracks went, of how many.
    pub gone: usize,
    pub of: usize,
}

/// What the audio to fetch must know of the removals.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Apart {
    /// Gone here and asked about: not fetched meanwhile. And what left a
    /// shared collection: not fetched from a device that does not know yet.
    pub aside: BTreeSet<String>,
    /// Kept by the person: fetched again, though they came once already.
    pub back: BTreeSet<String>,
}

/// The removals that wait, and the answers no round went by yet.
#[derive(Debug, Default)]
pub(super) struct Removals {
    asks: BTreeMap<String, Removal>,
    replies: Replies,
    /// The tracks to come back here.
    back: BTreeSet<String>,
    /// The tracks that left and are not here.
    left: BTreeSet<String>,
    /// What was kept on the disk was read.
    read: bool,
}

/// Where what was seen of the shared collections is kept.
pub(super) fn state_file(dir: &Path) -> PathBuf {
    dir.join("leaving.json")
}

/// Where the answers are kept until a round went by them.
fn replies_file(dir: &Path) -> PathBuf {
    dir.join("leaving-answers.json")
}

impl Removals {
    /// What an earlier run of the app left: once.
    fn read_from(&mut self, dir: &Path) {
        if std::mem::replace(&mut self.read, true) {
            return;
        }
        let state = Leaving::read(&state_file(dir));
        self.asks = state.asks();
        self.back = state.back().into_values().flatten().collect();
        self.left = state.aside;
        self.replies = std::fs::read(replies_file(dir))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
    }

    /// The removal of collection `id` that waits for an answer.
    fn open(&self, id: &str) -> Option<&Removal> {
        let answered = |a: &Removal| self.replies.get(id).is_some_and(|r| r.at == a.at);
        self.asks.get(id).filter(|a| !answered(a))
    }

    fn apart(&self) -> Apart {
        let asked = self.asks.values().flat_map(|a| a.tracks.iter());
        Apart {
            aside: asked.chain(&self.left).cloned().collect(),
            back: self.back.clone(),
        }
    }

    /// How it stands after a round: the answers it went by are done.
    fn looked(&mut self, asks: BTreeMap<String, Removal>) {
        self.replies
            .retain(|id, r| asks.get(id).is_some_and(|a| a.at == r.at));
        self.asks = asks;
    }

    fn write(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_string(&self.replies).map_err(|e| e.to_string())?;
        fades_syncdata::scope_file::replace(&replies_file(dir), &text)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

impl SyncHost {
    fn removals(&mut self) -> &mut Removals {
        if let Some(dir) = &self.config.dir {
            self.removals.read_from(dir);
        }
        &mut self.removals
    }

    /// The answers the next round goes by.
    pub(super) fn removal_replies(&mut self) -> Replies {
        self.removals().replies.clone()
    }

    /// The tracks not to fetch while the person is asked about them, and
    /// those to fetch again.
    pub(super) fn apart(&mut self) -> Apart {
        let apart = self.removals().apart();
        // A file being put in its place is here, though no row has it yet.
        if self.placing.running.is_some() {
            return Apart {
                back: BTreeSet::new(),
                ..apart
            };
        }
        apart
    }

    /// The questions about the collections shared with `d`.
    pub(crate) fn removals_with(
        &mut self,
        d: &SyncDevice,
        collections: &Collections,
    ) -> Vec<Question> {
        let removals = self.removals();
        collections
            .list()
            .iter()
            .filter(|c| d.pair.on(&pair::collection_item(&c.id)))
            .filter_map(|c| {
                let asked = removals.open(&c.id)?;
                Some(Question {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    at: asked.at,
                    gone: asked.tracks.len(),
                    of: asked.of,
                })
            })
            .collect()
    }

    /// Whether this device asks about a collection shared with `d`.
    pub(super) fn asks_removal(&mut self, d: &SyncDevice) -> bool {
        let removals = self.removals();
        let ticked = |id: &&String| d.pair.on(&pair::collection_item(id));
        let mut ids = removals.asks.keys().filter(ticked);
        ids.any(|id| removals.open(id).is_some())
    }

    /// The person's answer to the question `q`: kept now, done by the next
    /// round.
    pub(crate) fn reply_removal(&mut self, q: &Question, reply: Reply) {
        let dir = self.config.dir.clone();
        let removals = self.removals();
        removals
            .replies
            .insert(q.id.clone(), Replied { at: q.at, reply });
        if let Some(Err(e)) = dir.map(|dir| removals.write(&dir)) {
            // It still counts for as long as the app runs.
            log::warn!("fades sync: the answer was not kept: {e}");
        }
        self.schedule.note(Why::Asked, Instant::now());
    }

    /// What a round's look at the shared collections found (nothing when it
    /// did not look).
    pub(super) fn removals_looked(&mut self, done: &super::leaving::Done) {
        if !done.looked {
            return;
        }
        let dir = self.config.dir.clone();
        let removals = self.removals();
        let before = removals.replies.len();
        removals.looked(done.asks.clone());
        removals.back = done.wants.values().flatten().cloned().collect();
        removals.left.clone_from(&done.aside);
        if removals.replies.len() == before {
            return;
        }
        if let Some(Err(e)) = dir.map(|dir| removals.write(&dir)) {
            log::warn!("fades sync: the answers were not kept: {e}");
        }
    }

    /// The own devices (their IDs) collection `id` is shared with.
    pub(crate) fn shared_with(settings: &SyncSettings, id: &str) -> Vec<String> {
        let item = pair::collection_item(id);
        let with = settings.devices.iter().filter(|d| d.pair.on(&item));
        with.map(|d| d.id.clone()).collect()
    }

    /// A removal as if a round had found it (tests).
    #[cfg(test)]
    pub fn hear_removal(&mut self, id: &str, removal: Removal) {
        self.removals().asks.insert(id.to_owned(), removal);
    }

    /// The answer to the removal of collection `id` no round went by yet.
    #[cfg(test)]
    pub fn reply_of(&mut self, id: &str) -> Option<Reply> {
        self.removals().replies.get(id).map(|r| r.reply)
    }
}

#[cfg(test)]
#[path = "removals_tests.rs"]
mod tests;
