//! What this library can share, for the page's tick lists: the playlists
//! for someone else's device, and for an own one the smart lists and
//! collections too, as this device's last round counted them: names, places, counts and sizes, worked out from the library
//! (not from another device's catalog) and kept for a few seconds.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use fades_syncdata::{ListKind, Summary, SummaryList, scope_db};

use super::SyncHost;

/// How long the list is kept before it is worked out again.
const FRESH: Duration = Duration::from_secs(10);

/// This library's own playlists and folders as a summary. Smart lists (rules,
/// not tracks) and collections are not shareable, so they are left out.
fn summary_of(lib: &mut fades_library::Library) -> Result<Summary, String> {
    let catalog = scope_db::catalog(lib).map_err(|e| e.to_string())?;
    let sizes: BTreeMap<String, u64> = scope_db::audio_files(lib.sync_connection())
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(uid, _, bytes)| (uid, bytes))
        .collect();
    let mut summary = Summary::of(&catalog, &sizes);
    summary.lists.retain(|l| l.kind != Some(ListKind::Smart));
    summary.collections.clear();
    Ok(summary)
}

/// The playlists of `lists` with the smart lists and collections of
/// `counted`, and the collections it found to bring each playlist along.
fn with_counted(lists: &Summary, counted: Summary) -> Summary {
    let (smart, others): (Vec<SummaryList>, Vec<SummaryList>) = counted
        .lists
        .into_iter()
        .partition(|l| l.kind == Some(ListKind::Smart));
    let brought: BTreeMap<String, Vec<String>> =
        others.into_iter().map(|l| (l.key, l.brought_by)).collect();
    let playlists = lists.lists.iter().map(|l| SummaryList {
        brought_by: brought.get(&l.key).cloned().unwrap_or_default(),
        ..l.clone()
    });
    Summary {
        lists: playlists.chain(smart).collect(),
        collections: counted.collections,
        ..lists.clone()
    }
}

impl SyncHost {
    /// The playlists that can be shared, or `None` while a round holds the
    /// library and none was worked out yet.
    pub fn own_lists(&mut self, now: Instant) -> Option<&Summary> {
        let stale = self
            .own_lists
            .as_ref()
            .is_none_or(|(at, _)| now.saturating_duration_since(*at) >= FRESH);
        if stale
            && !self.schedule.running()
            && let Ok(lib) = self.library()
            && let Ok(mut lib) = lib.try_lock()
        {
            match summary_of(&mut lib) {
                Ok(summary) => self.own_lists = Some((now, summary)),
                Err(e) => log::warn!("fades sync: the playlists to share: {e}"),
            }
        }
        self.own_lists.as_ref().map(|(_, s)| s)
    }

    /// What can be shared with an own device: the playlists as they are, and
    /// the smart lists and collections of the last round (filling those in
    /// takes the library too long for the page).
    pub fn own_library(&mut self, now: Instant) -> Option<&Summary> {
        let read = self.own_lists.as_ref().map(|(at, _)| *at);
        self.own_lists(now)?;
        let (at, lists) = self.own_lists.as_ref()?;
        if read != Some(*at) || self.own_library.is_none() {
            let counted = self
                .device_id()
                .and_then(|id| self.peer_summary(&id.to_string()).ok().flatten())
                .unwrap_or_default();
            self.own_library = Some(with_counted(lists, counted));
        }
        self.own_library.as_ref()
    }
}
