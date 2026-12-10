//! Choosing what to sync, the host's side: the other devices' lists merged
//! for the list of Some (and what it waits for instead), each device's
//! catalog for what a change of the Music choice leaves out, and whether
//! the Fades Sync page shows now. The rules are `scope_edit`.

use fades_bep::DeviceId;
use fades_syncdata::{Catalog, Parts, Scope, Summary};

use super::scope_edit::{self, MusicChange, ScopeEdit, Source};
use super::settings::{Music, SyncSettings};
use super::{SyncHost, library_root, peers, texts};
use crate::collections::Collections;
use crate::i18n::tr;

/// How long after the page last drew it counts as gone (its questions and
/// requests then show anywhere in the app).
const PAGE_GONE: std::time::Duration = std::time::Duration::from_millis(500);

impl SyncHost {
    /// The name to show for listed device `id` (`given`: the settings').
    fn name_of(&self, id: &str, given: &str) -> String {
        let announced = DeviceId::parse(id)
            .ok()
            .and_then(|d| self.peers.announced(d))
            .unwrap_or_default();
        let name = if given.is_empty() { announced } else { given };
        texts::shown_name(name, id)
    }

    /// The lists and collections of every listed device as one list: those
    /// whose list arrived; unreadable ones are passed over.
    pub fn peers_catalog(&self, settings: &SyncSettings, own: &Collections) -> Summary {
        let all: Vec<Summary> = self
            .holders(settings, own)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        Summary::merged(&all)
    }

    /// This device's own summary first, then each listed device's whose
    /// list arrived, each with the name to show. This device's stored
    /// summary is the picture of its last round: it lists only the
    /// collections `own` has now.
    fn holders(&self, settings: &SyncSettings, own: &Collections) -> Vec<(String, Summary)> {
        let names: Vec<&str> = own.list().iter().map(|c| c.name.as_str()).collect();
        let own = self
            .device_id()
            .and_then(|id| self.peer_summary(&id.to_string()).ok().flatten())
            .map(|s| (tr("This device").to_owned(), s.with_collections_in(&names)));
        let others = settings.devices.iter().filter_map(|d| {
            let s = self.peer_summary(&d.id).ok().flatten()?;
            Some((self.name_of(&d.id, &d.name), s))
        });
        own.into_iter().chain(others).collect()
    }

    /// The listed devices that are not paused, as the list of Some sees
    /// them (connected, list here).
    fn sources(&self, settings: &SyncSettings) -> Vec<Source> {
        settings
            .devices
            .iter()
            .filter(|d| !d.paused)
            .map(|d| Source {
                name: self.name_of(&d.id, &d.name),
                connected: DeviceId::parse(&d.id)
                    .is_ok_and(|id| self.peers.get(id).link != peers::Link::Offline),
                shared: self.peer_summary(&d.id).ok().flatten().is_some(),
            })
            .collect()
    }

    /// Opens (or fills in again) the list of Some, `picked` ticked; while
    /// no device's list is here it says why instead.
    pub fn open_list(&mut self, settings: &SyncSettings, own: &Collections, picked: Parts) {
        self.own_collections = own.clone();
        let edit = match scope_edit::catalog_wait(&self.sources(settings)).0 {
            Some(why) => ScopeEdit::waiting(why, picked),
            None => ScopeEdit::new(&self.peers_catalog(settings, own), picked)
                .with_holders(&self.holders(settings, own)),
        };
        self.scope.edit = Some(edit);
    }

    /// The line above the list of Some: devices whose list is still to come.
    pub fn list_note(&self, settings: &SyncSettings) -> Option<String> {
        scope_edit::catalog_wait(&self.sources(settings)).1
    }

    /// The list of Some fills in again when a list arrived, or when what it
    /// waits for changed (a device connected).
    pub(super) fn refresh_list(&mut self, settings: &SyncSettings) {
        let arrived = std::mem::take(&mut self.catalog_arrived);
        let Some(edit) = &self.scope.edit else {
            return;
        };
        let stale = edit.waiting.is_some()
            && scope_edit::catalog_wait(&self.sources(settings)).0 != edit.waiting;
        if arrived || stale {
            let picked = edit.picked.clone();
            let own = self.own_collections.clone();
            self.open_list(settings, &own, picked);
        }
    }

    /// Each listed device's catalog (`id`, name, catalog): its full one
    /// when here, else the lists of its small one; none known, left out.
    pub fn catalogs(&self, settings: &SyncSettings) -> Vec<(String, String, Catalog)> {
        settings
            .devices
            .iter()
            .filter_map(|d| {
                let full = self.config.dir.as_deref().and_then(|dir| {
                    let dir_name = fades_syncdata::shard::device_dir(&d.id);
                    fades_syncdata::scope_file::read(&library_root(dir), &dir_name)
                        .ok()
                        .flatten()
                        .map(|p| p.catalog)
                });
                let catalog = full.or_else(|| {
                    self.peer_summary(&d.id)
                        .ok()
                        .flatten()
                        .map(|s| scope_edit::catalog_of(&s))
                })?;
                Some((d.id.clone(), self.name_of(&d.id, &d.name), catalog))
            })
            .collect()
    }

    /// What changing the Music choice to `music` does with each device.
    pub fn plan_music(&self, settings: &SyncSettings, music: Music) -> MusicChange {
        let before = settings
            .music
            .as_ref()
            .map_or(Scope::Whole, |m| m.applied().0);
        scope_edit::plan_music(&self.catalogs(settings), &before, music)
    }

    /// The Fades Sync page drew lately: its questions and the requests to
    /// connect show there, not anywhere in the app.
    pub fn page_shows(&self) -> bool {
        self.scope
            .page_seen
            .is_some_and(|at| at.elapsed() < PAGE_GONE)
    }
}
