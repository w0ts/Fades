use std::time::{Duration, Instant};

use eframe::egui::{RichText, Ui};
use fades_library::{NodeKind, smart};

use super::Browser;
use crate::i18n::tr;
use crate::suggest_panel::Master;

const NO_MASTER: &str = "This list follows the master deck: no master deck yet";
/// Shortest time between two rebuilds of a list following the master deck.
const FOLLOW_GAP: Duration = Duration::from_millis(500);

impl Browser {
    /// Keeps the master deck the smartlists compare with, and rebuilds the
    /// list shown when it follows the master deck and the master changed:
    /// at most every `FOLLOW_GAP` (a tempo fader moving would rebuild it
    /// every frame), the latest master once the gap is over.
    pub(super) fn follow_master(&mut self, master: Option<Master>) {
        let next = master.map(|m| self.list_master(m));
        if next == self.master {
            return;
        }
        let now = Instant::now();
        if self.follows_master && !follow_due(self.master_followed, now) {
            return;
        }
        self.master = next;
        if self.follows_master {
            self.master_followed = Some(now);
            self.recompute();
        }
    }

    /// The master deck as the rules see it: the tempo it plays at (the
    /// track's own tempo when the deck has none) and the track's key.
    fn list_master(&self, master: Master) -> smart::Master {
        let track = self.row(master.track_id);
        smart::Master {
            bpm: master.bpm.or_else(|| track.and_then(|t| t.bpm)),
            key: track.and_then(|t| t.musical_key),
        }
        .settled()
    }

    /// Whether one of these lists compares with the master deck.
    pub(super) fn lists_follow_master(&self, lists: &[i64]) -> bool {
        self.nodes.iter().any(|n| {
            n.kind == NodeKind::Smartlist
                && lists.contains(&n.id)
                && n.query.as_deref().is_some_and(smart::query_follows_master)
        })
    }

    /// A note when the list shown follows the master deck and there is none.
    pub(super) fn master_hint(&self, ui: &mut Ui) {
        if self.follows_master && self.master.is_none() {
            ui.label(RichText::new(tr(NO_MASTER)).weak());
        }
    }

    #[cfg(test)]
    pub(crate) fn show_node(&mut self, node: i64) {
        self.refresh();
        self.show(super::Source::Node(node));
    }

    #[cfg(test)]
    pub(crate) fn view_ids(&self) -> &[i64] {
        &self.view
    }
}

/// Whether a list following the master deck may be rebuilt at `now`, the
/// last rebuild being at `last`.
fn follow_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= FOLLOW_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_following_the_master_is_rebuilt_at_most_twice_a_second() {
        let t = Instant::now();
        assert!(follow_due(None, t));
        assert!(!follow_due(Some(t), t + Duration::from_millis(100)));
        assert!(!follow_due(Some(t), t + Duration::from_millis(499)));
        assert!(follow_due(Some(t), t + FOLLOW_GAP));
    }
}
