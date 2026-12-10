//! Mappings shared with other people (Fades Share): the copies of the tables
//! under a live offer, made fit to share, that the server gives the person
//! who accepted; and, on the other side, the worker that takes an accepted
//! mapping and leaves it for the app to put in as a new table that is not in
//! use (`app/wifi_things.rs`, on the screen's thread, where the mappings
//! live). This person's own devices sync their mappings, kits and
//! preferences through Fades Sync (`crate::sync_host`), not here.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use fades_wifisync::{ItemInfo, ItemSource, Items, Peer, StopFlag};

use super::rules;
use super::tablet::Job;
use crate::controls::Controls;
use crate::controls::sync::{TableItem, for_sharing};

pub(crate) mod backup;
mod manager;
mod worker;

/// What this device gives other people, as the app last published it: the
/// tables under a live offer, made fit to share.
#[derive(Debug, Clone, Default)]
pub(crate) struct Local {
    pub shared: Vec<TableItem>,
}

impl Local {
    /// Reads the tables named by `keys` (those under a live offer to another
    /// person) from the app's state, each made fit to share.
    pub fn build(controls: &Controls, keys: &BTreeSet<String>) -> Self {
        let shared = controls
            .sync_items()
            .into_iter()
            .filter(|i| keys.contains(&i.key))
            .filter_map(|i| {
                Some(TableItem {
                    text: for_sharing(&i.text).ok()?,
                    key: i.key,
                })
            })
            .collect();
        Self { shared }
    }
}

/// The server's way to what this device shares: the published snapshot.
/// Nothing is given by category: only what is under an offer.
pub(super) struct DeviceItems {
    pub local: Arc<Mutex<Local>>,
}

impl DeviceItems {
    fn local(&self) -> MutexGuard<'_, Local> {
        self.local.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ItemSource for DeviceItems {
    fn list(&self, _cat: &str) -> Vec<ItemInfo> {
        Vec::new()
    }

    fn read(&self, _cat: &str, _name: &str) -> Option<Vec<u8>> {
        None
    }

    fn list_shared(&self) -> Vec<ItemInfo> {
        self.local()
            .shared
            .iter()
            .map(|i| ItemInfo::of(&i.key, i.text.as_bytes(), 0))
            .collect()
    }

    fn read_shared(&self, name: &str) -> Option<Vec<u8>> {
        self.local()
            .shared
            .iter()
            .find(|i| i.key == name)
            .map(|i| i.text.clone().into_bytes())
    }
}

/// What the Fades Share page says about the last mapping taken.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Failed(String),
    /// Taking the mapping a person sent and this one accepted.
    Importing(String),
    /// The mapping that was sent was put in (its new name).
    Imported(String),
}

/// Who is to be told how an accepted mapping went: the sender.
#[derive(Debug, Clone)]
pub(crate) struct Finish {
    pub job: Job,
    pub peer: Peer,
}

/// A mapping that arrived after Accept, to be put in by the app as a new
/// table that is not in use.
#[derive(Debug, Clone)]
pub(crate) struct Imported {
    pub giver_name: String,
    pub name: String,
    pub bytes: Vec<u8>,
    pub finish: Finish,
}

#[derive(Debug, Default)]
pub(super) struct State {
    pub phase: Phase,
    pub imports: Vec<Imported>,
}

pub(super) type Shared = Arc<Mutex<State>>;

pub(super) fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What taking an accepted mapping needs (its job presents the offer's token).
#[derive(Debug, Clone)]
pub(crate) struct ReceiveJob {
    pub base: Job,
    pub peer: Peer,
    pub giver_name: String,
}

/// The job thread's slot and the state it writes.
#[derive(Debug)]
pub(crate) struct Things {
    pub(super) local: Arc<Mutex<Local>>,
    pub(super) state: Shared,
    job: Option<(JoinHandle<()>, StopFlag)>,
    pub(super) refreshed: Option<Instant>,
}

impl Default for Things {
    fn default() -> Self {
        Self {
            local: Arc::new(Mutex::new(Local::default())),
            state: Shared::default(),
            job: None,
            refreshed: None,
        }
    }
}

impl Things {
    /// The server's source of items.
    pub fn items(&self) -> Items {
        Items::new(DeviceItems {
            local: Arc::clone(&self.local),
        })
    }

    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|(t, _)| !t.is_finished())
    }

    pub fn shutdown(&mut self) {
        if let Some((thread, stop)) = self.job.take() {
            stop.stop();
            let _ = thread.join();
        }
    }

    /// Starts taking an accepted mapping.
    pub(super) fn spawn(&mut self, job: ReceiveJob) -> Result<(), String> {
        if self.busy() {
            return Err("A sync is running already.".to_owned());
        }
        if let Some((thread, _)) = self.job.take() {
            let _ = thread.join();
        }
        let stop = StopFlag::new();
        let (shared, flag) = (Arc::clone(&self.state), stop.clone());
        lock(&self.state).phase = Phase::Importing(job.giver_name.clone());
        let thread = std::thread::Builder::new()
            .name("wifisync-items".into())
            .spawn(move || worker::receive(&shared, &job, &flag))
            .map_err(|e| e.to_string())?;
        self.job = Some((thread, stop));
        Ok(())
    }
}

impl Drop for Things {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The text of a failure for the screen.
pub(super) fn failure_text(error: &fades_wifisync::Error, ios: bool) -> String {
    rules::describe(error, ios).message
}
