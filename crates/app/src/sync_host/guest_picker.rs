//! The playlists this library can share with someone else, for the page's
//! tick list: names, places, counts and sizes, worked out from the library
//! (not from another device's catalog) and kept for a few seconds.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use fades_syncdata::{ListKind, Summary, scope_db};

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
}
