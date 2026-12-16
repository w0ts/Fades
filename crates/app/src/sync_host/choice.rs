//! The name a listed device is shown by, and whether the Fades Sync page
//! shows now.

use fades_bep::DeviceId;

use super::{SyncHost, texts};

/// How long after the page last drew it counts as gone (its questions and
/// requests then show anywhere in the app).
const PAGE_GONE: std::time::Duration = std::time::Duration::from_millis(500);

impl SyncHost {
    /// The name to show for listed device `id` (`given`: the settings').
    pub(crate) fn name_of(&self, id: &str, given: &str) -> String {
        let announced = DeviceId::parse(id)
            .ok()
            .and_then(|d| self.peers.announced(d))
            .unwrap_or_default();
        let name = if given.is_empty() { announced } else { given };
        texts::shown_name(name, id)
    }

    /// The Fades Sync page drew lately: its questions and the requests to
    /// connect show there, not anywhere in the app.
    pub fn page_shows(&self) -> bool {
        self.scope
            .page_seen
            .is_some_and(|at| at.elapsed() < PAGE_GONE)
    }
}
