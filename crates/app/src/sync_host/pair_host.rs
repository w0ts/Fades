//! The pairs, the host's side (the rules are `given` and
//! `fades_syncdata::pair`): each device's copy folded in from its summary,
//! what a name conflict holds back and what its answer does, and what this
//! device's summary says besides its lists (its pairs, whether it syncs,
//! what waits for space), so both devices' cards say the same thing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use fades_library::Library;
use fades_library::backup::KEEPS_BACKUPS;
use fades_syncdata::leaving::Left;
use fades_syncdata::list_merge::{is_due, merge_list_into};
use fades_syncdata::pair::{self, Conflict, ConflictKind, Pair};
use fades_syncdata::shard::device_dir;
use fades_syncdata::{Short, Summary};

use super::SyncHost;
use super::given::{self, Held};
use super::leaving;
use super::pair_line::{On, PairFacts, on};
use super::schedule::Why;
use super::settings::{SyncDevice, SyncSettings};
use crate::collections::Collections;
use crate::i18n::tr;

/// What a round went by of the other devices' summaries: when it changes,
/// the next round does what it says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Seen {
    held: Held,
    left: BTreeMap<String, BTreeMap<String, Left>>,
    wants: BTreeMap<String, super::scope::WantedBack>,
    settled: BTreeSet<String>,
}

/// What following the pairs changes (`None`: nothing).
#[derive(Debug, Default)]
pub(crate) struct Followed {
    pub settings: Option<SyncSettings>,
    pub collections: Option<Collections>,
    /// The library's lists changed.
    pub lists_merged: bool,
}

/// Where following the pairs stands.
#[derive(Debug, Clone, Default)]
pub(super) struct Following {
    /// What the last round went by of the other devices' summaries.
    pub saw: Seen,
    /// Another device's summary came since the last look at them.
    pub came: bool,
    /// The lists to merge are looked at (see `merge_lists`).
    pub merge_due: bool,
    /// A list was renamed to settle a name conflict: the browser reads the
    /// library again.
    pub list_renamed: bool,
    /// Files that left a shared collection and wait for a deck to let go.
    pub left_waiting: usize,
}

impl SyncHost {
    /// This device's ID as text (empty before it has one).
    pub(crate) fn own_text(&self) -> String {
        self.device_id()
            .map_or_else(String::new, |id| id.to_string())
    }

    /// This device's summary and device `id`'s, as last published.
    fn both_summaries(&mut self, id: &str) -> (Option<&Summary>, Option<&Summary>) {
        let own = self.own_text();
        self.summary_of(&own);
        self.summary_of(id);
        let kept = |id: &str| self.shared.get(id).and_then(Option::as_ref);
        (kept(&own), kept(id))
    }

    /// What a name conflict holds back of each device's pair (a device
    /// whose summary or this one's is not here yet: missing, no music).
    pub(crate) fn held_now(&mut self, settings: &SyncSettings) -> Held {
        let mut out = Held::new();
        for d in &settings.devices {
            let (own, theirs) = self.both_summaries(&d.id);
            if let Some(held) = given::held(&d.pair, own, theirs) {
                out.insert(d.id.clone(), held);
            }
        }
        out
    }

    /// The name conflicts with device `id` that wait for an answer.
    pub(crate) fn conflicts_with(&mut self, settings: &SyncSettings, id: &str) -> Vec<Conflict> {
        let Some(d) = settings.devices.iter().find(|d| d.id == id) else {
            return Vec::new();
        };
        match self.both_summaries(id) {
            (Some(own), Some(theirs)) => pair::conflicts(&d.pair, own, theirs),
            _ => Vec::new(),
        }
    }

    /// The lines of the pair with device `id`, for its card.
    pub(crate) fn pair_lines(
        &mut self,
        settings: &SyncSettings,
        id: &str,
        (collections, lists): (&Collections, &Summary),
    ) -> Vec<given::Line> {
        let Some(d) = settings.devices.iter().find(|d| d.id == id) else {
            return Vec::new();
        };
        let (own, theirs) = self.both_summaries(id);
        let held = given::held(&d.pair, own, theirs).unwrap_or_default();
        // The lists as they are now, the counts as the last round made them.
        let here = Summary {
            holds: own.map_or_default(|s| s.holds.clone()),
            ..lists.clone()
        };
        let none = Summary::default();
        given::lines(&d.pair, &held, collections, &here, theirs.unwrap_or(&none))
    }

    /// The merges answered with any device (kind, what goes, what it goes
    /// into), each once.
    fn merges(settings: &SyncSettings) -> Vec<(ConflictKind, String, String)> {
        let mut out = Vec::new();
        for m in settings.devices.iter().flat_map(|d| d.pair.merges()) {
            if !out.contains(&m) {
                out.push(m);
            }
        }
        out
    }

    /// Follows the pairs: what another own device ticked, unticked or
    /// answered counts here too, this device does its part of a merge, and
    /// the shared collections are marked.
    pub(crate) fn follow_pairs(
        &mut self,
        settings: &SyncSettings,
        collections: &Collections,
    ) -> Followed {
        let next = self.followed_pairs(settings);
        let pairs = next.as_ref().unwrap_or(settings);
        let merged = Self::merged_collections(pairs, collections);
        let now = merged.as_ref().unwrap_or(collections);
        let shared = given::ticked_collections(pairs);
        Followed {
            collections: now.with_shares_marked(&shared).or(merged),
            lists_merged: self.merge_lists(pairs),
            settings: next,
        }
    }

    /// The settings with each device's copy of the pair folded in, as its
    /// summary says it; `None` when nothing changes.
    pub(super) fn followed_pairs(&mut self, settings: &SyncSettings) -> Option<SyncSettings> {
        let own_dir = device_dir(&self.own_text());
        let mut theirs: BTreeMap<String, Pair> = BTreeMap::new();
        for d in &settings.devices {
            let said = self.summary_of(&d.id).and_then(|s| s.pairs.get(&own_dir));
            // Nothing to fold in: the usual case, every frame.
            if let Some(pair) = said.filter(|p| **p != d.pair) {
                theirs.insert(d.id.clone(), pair.clone());
            }
        }
        settings.with_pairs_followed(&theirs)
    }

    /// The collections after this device's part of a Merge answered (here
    /// or on the other device): a collection that goes takes the identity
    /// of the one that stays, its folders kept. `None` when nothing is due.
    pub(super) fn merged_collections(
        settings: &SyncSettings,
        collections: &Collections,
    ) -> Option<Collections> {
        let mut next = None;
        for (kind, from, into) in Self::merges(settings) {
            let now = next.as_ref().unwrap_or(collections);
            if kind == ConflictKind::Collection
                && let Some(changed) = now.with_id_changed(&from, &into)
            {
                next = Some(changed);
            }
        }
        next
    }

    /// This device's part of a Merge of two lists: the list that goes is
    /// added to the one that stays once both are here (see `list_merge`),
    /// after a copy of the library is kept. Returns whether the library
    /// changed.
    fn merge_lists(&mut self, settings: &SyncSettings) -> bool {
        let renamed = std::mem::take(&mut self.pairs.list_renamed);
        self.merged_lists(settings) || renamed
    }

    /// Gives the list with the sync key `key` on this device another name,
    /// with the checks of any rename; why not, when it cannot.
    pub(crate) fn rename_list(&mut self, key: &str, name: &str) -> Result<(), String> {
        let lib = self.library()?;
        let mut lib = lib
            .try_lock()
            .map_err(|_| tr("The library is busy. Try again in a moment.").to_owned())?;
        let lists = fades_syncdata::scope_db::catalog(&mut lib)
            .map_err(|e| e.to_string())?
            .lists;
        let list = lists
            .get(key)
            .ok_or_else(|| tr("The list is not here any more.").to_owned())?;
        lib.rename_node_checked(list.id, name.trim())
            .map_err(|e| e.to_string())?;
        drop(lib);
        self.pairs.list_renamed = true;
        Ok(())
    }

    fn merged_lists(&mut self, settings: &SyncSettings) -> bool {
        // Looked at after something came or was answered, not every frame.
        if !self.pairs.merge_due || self.schedule.running() {
            return false;
        }
        let asked: Vec<(String, String)> = Self::merges(settings)
            .into_iter()
            .filter(|(kind, ..)| *kind == ConflictKind::List)
            .map(|(_, from, into)| (from, into))
            .collect();
        if asked.is_empty() {
            self.pairs.merge_due = false;
            return false;
        }
        let Some(dir) = self.config.dir.clone() else {
            return false;
        };
        let (device, name) = (self.own_text(), self.config.device_name.clone());
        let Ok(lib) = self.library() else {
            return false;
        };
        let Ok(mut lib) = lib.try_lock() else {
            return false;
        };
        let copies = super::safety_copies_dir(&dir);
        let changed = merge_all(&mut lib, &asked, (&copies, &device, &name));
        drop(lib);
        self.pairs.merge_due = false;
        match changed {
            Ok(changed) => {
                if changed {
                    self.shared.clear();
                    self.schedule.note(Why::Asked, Instant::now());
                }
                changed
            }
            Err(e) => {
                log::warn!("fades sync: merging a list: {e}");
                false
            }
        }
    }

    /// What this device's summary says besides its lists: what it shares
    /// with each own device, whether it syncs, whom it paused, the audio
    /// that does not fit here. Every listed device has its pair there, an
    /// empty one too: this version's word that nothing is shared.
    pub(crate) fn summary_extras(&self, settings: &SyncSettings) -> Summary {
        Summary {
            pairs: settings
                .devices
                .iter()
                .map(|d| (device_dir(&d.id), d.pair.clone()))
                .collect(),
            off: !settings.flowing(),
            paused: settings
                .devices
                .iter()
                .filter(|d| d.paused)
                .map(|d| device_dir(&d.id))
                .collect::<BTreeSet<String>>(),
            waiting: self.waiting(),
            ..Summary::default()
        }
    }

    /// The audio that does not fit here, by its sender's directory name.
    fn waiting(&self) -> BTreeMap<String, Short> {
        self.audio
            .receive
            .iter()
            .filter_map(|r| Some((device_dir(&r.peer.to_string()), r.short?)))
            .collect()
    }

    /// Whose audio does not fit here, and how much it is.
    pub(super) fn waits_for(&self) -> BTreeMap<String, u64> {
        let waiting = self.waiting().into_iter();
        waiting.map(|(dir, short)| (dir, short.need)).collect()
    }

    /// What both devices know of the pair with device `id`, for its line.
    pub(crate) fn pair_facts(&mut self, settings: &SyncSettings, id: &str) -> PairFacts {
        let own_dir = device_dir(&self.own_text());
        let short_here = self.waiting().get(&device_dir(id)).copied();
        let conflicts = self.conflicts_with(settings, id).len();
        let d = settings.devices.iter().find(|d| d.id == id);
        let asks_here = d.is_some_and(|d| self.asks_removal(d));
        let theirs = self.summary_of(id);
        let short_there = theirs.and_then(|s| s.waiting.get(&own_dir).copied());
        let shared = |id: &String| d.is_some_and(|d| d.pair.on(&pair::collection_item(id)));
        let asks_there = theirs.is_some_and(|s| s.asks.keys().any(shared));
        PairFacts {
            removal: on(asks_here, asks_there),
            off: on(!settings.flowing(), theirs.is_some_and(|s| s.off)),
            paused: d.is_some_and(|d| d.paused)
                || theirs.is_some_and(|s| s.paused.contains(&own_dir)),
            empty: d.is_none_or(|d| d.pair.is_empty()),
            conflicts,
            short: short_here
                .map(|s| (On::Here, s))
                .or(short_there.map(|s| (On::There, s))),
        }
    }

    /// Whether what this device and `d` share is known the same on both:
    /// its summary has this pair as it is here, and no conflict waits.
    /// Never for a device whose Fades does not say its pairs.
    pub(super) fn settled(&mut self, d: &SyncDevice, held: &Held) -> bool {
        let own_dir = device_dir(&self.own_text());
        held.get(&d.id).is_some_and(BTreeSet::is_empty)
            && self
                .summary_of(&d.id)
                .and_then(|s| s.pairs.get(&own_dir))
                .is_some_and(|p| *p == d.pair)
    }

    /// What the other devices' summaries ask of a round now.
    pub(super) fn seen_now(&mut self, settings: &SyncSettings) -> Seen {
        let held = self.held_now(settings);
        let mut out = Seen::default();
        for d in &settings.devices {
            if self.settled(d, &held) {
                out.settled.insert(d.id.clone());
            }
            let Some(s) = self.summary_of(&d.id) else {
                continue;
            };
            if !s.left.is_empty() {
                out.left.insert(d.id.clone(), s.left.clone());
            }
            if !s.wants.is_empty() {
                out.wants.insert(d.id.clone(), s.wants.clone());
            }
        }
        Seen { held, ..out }
    }

    /// After another device's summary came: a round, when it says something
    /// the last one did not go by.
    pub(super) fn follow_summaries(&mut self, settings: &SyncSettings, now: Instant) {
        if !std::mem::take(&mut self.pairs.came) {
            return;
        }
        self.pairs.merge_due = true;
        if self.seen_now(settings) != self.pairs.saw {
            self.schedule.note(Why::Arrived, now);
        }
    }

    /// The uids whose audio came to this device and whose row may not have
    /// it yet.
    pub(super) fn audio_here(&self) -> BTreeSet<String> {
        let staged = self
            .audio
            .receive
            .iter()
            .flat_map(|r| super::audio::present(&r.path));
        staged
            .filter_map(|name| name.split('/').next().map(str::to_owned))
            .chain(self.audio_arrived.iter().map(|(_, uid)| uid.clone()))
            .collect()
    }

    /// What the own devices want back of each collection shared with them.
    pub(super) fn wanted_back(
        &mut self,
        settings: &SyncSettings,
        held: &Held,
    ) -> super::scope::WantedBack {
        let mut out = super::scope::WantedBack::new();
        for d in settings.devices.iter().filter(|d| settings.takes_part(d)) {
            let (Some(held), Some(s)) = (held.get(&d.id), self.summary_of(&d.id)) else {
                continue;
            };
            for id in d.pair.parts(held).collection_ids {
                if let Some(uids) = s.wants.get(&id) {
                    out.entry(id).or_default().extend(uids.iter().cloned());
                }
            }
        }
        out
    }

    /// What a round needs to follow the tracks that left a shared
    /// collection on another device.
    pub(super) fn leave_job(
        &mut self,
        settings: &SyncSettings,
        held: &Held,
        dir: &Path,
    ) -> leaving::Job {
        let mut shared: BTreeMap<String, Vec<Left>> = BTreeMap::new();
        for d in settings.devices.iter().filter(|d| settings.takes_part(d)) {
            let Some(held) = held.get(&d.id) else {
                continue;
            };
            let theirs = self.summary_of(&d.id);
            for id in d.pair.parts(held).collection_ids {
                let left = theirs.and_then(|s| s.left.get(&id)).cloned();
                shared.entry(id).or_default().extend(left);
            }
        }
        let ticked = settings
            .devices
            .iter()
            .flat_map(|d| d.pair.ticked())
            .filter_map(|item| item.strip_prefix(pair::COLLECTION))
            .map(str::to_owned)
            .collect();
        leaving::Job {
            state: super::removals::state_file(dir),
            replies: self.removal_replies(),
            log: dir.join("left-moves.jsonl"),
            device: self.own_text(),
            shared,
            ticked,
            loaded: self.placing.loaded.clone(),
            fallback: self.received_base().root().to_path_buf(),
            bin: self.config.bin.clone(),
            names: settings
                .devices
                .iter()
                .map(|d| (d.id.clone(), self.name_of(&d.id, &d.name)))
                .collect(),
            records: super::library_root(dir),
            takes: self.takes_now(settings),
        }
    }
}

/// Merges each `(goes, stays)` that is due, after a copy of the library is
/// kept in `copies` (where this platform keeps them: without it nothing is
/// merged). Returns whether the library changed.
fn merge_all(
    lib: &mut Library,
    asked: &[(String, String)],
    (copies, device, name): (&Path, &str, &str),
) -> fades_syncdata::Result<bool> {
    let mut due = Vec::new();
    for (from, into) in asked {
        if is_due(lib, from, into)? {
            due.push((from, into));
        }
    }
    if due.is_empty() {
        return Ok(false);
    }
    if KEEPS_BACKUPS {
        fades_syncdata::importer::write_backup(lib.sync_connection(), copies, device, name)?;
    }
    let mut changed = false;
    for (from, into) in due {
        changed |= merge_list_into(lib, from, into)?;
    }
    Ok(changed)
}
