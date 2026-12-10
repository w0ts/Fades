//! The manager's side of shared mappings: the work the app does on its own
//! thread (`Work`): publish the copies under a live offer, put in a mapping
//! that was accepted, and tell its sender how it went.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use super::{Finish, Imported, Local, Phase, lock};
use crate::wifi_sync::WifiSync;
use crate::wifi_sync::send::answer_in_background;

/// The published snapshot is read again at least this often while it is
/// being used.
const REFRESH: Duration = Duration::from_secs(5);

/// What the app does this frame for shared mappings.
#[derive(Debug, Default)]
pub(crate) struct Work {
    /// Publish a fresh snapshot (with these mapping tables, under a live
    /// offer, as the ones fit to give another person).
    pub refresh: Option<BTreeSet<String>>,
    /// Mappings that arrived after Accept.
    pub imports: Vec<Imported>,
}

impl WifiSync {
    /// What became of the last mapping taken (tests).
    #[cfg(test)]
    pub fn things_phase(&self) -> Phase {
        lock(&self.things.state).phase.clone()
    }

    /// What `Work` the app has this frame. Cheap when there is none.
    pub fn things_poll(&mut self, now: Instant) -> Work {
        let due = self
            .things
            .refreshed
            .is_none_or(|at| now.saturating_duration_since(at) >= REFRESH);
        let refresh = (due && self.host.is_some()).then(|| self.offered_mappings());
        Work {
            refresh,
            imports: std::mem::take(&mut lock(&self.things.state).imports),
        }
    }

    /// The app published what this device shares.
    pub fn set_local(&mut self, local: Local, now: Instant) {
        *self
            .things
            .local
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = local;
        self.things.refreshed = Some(now);
    }

    /// The app put in (or refused) a mapping that was accepted: the sender
    /// is told how it went.
    pub fn import_finished(&mut self, result: Result<String, String>, finish: &Finish) {
        let token = finish.job.token.clone().unwrap_or_default();
        let (answer, why) = match &result {
            Ok(_) => ("done", String::new()),
            Err(why) => ("failed", why.clone()),
        };
        answer_in_background(&finish.job, finish.peer.clone(), token, answer, &why);
        lock(&self.things.state).phase = match result {
            Ok(name) => Phase::Imported(name),
            Err(why) => Phase::Failed(why),
        };
    }
}
