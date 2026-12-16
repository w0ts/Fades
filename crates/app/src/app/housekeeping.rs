//! Work done every frame in the background: the phase readings of the decks
//! playing against the master (for the grid's FIX button) and, once at
//! start, the library's tidy-ups (`fades_library::date_lists`, the tempo
//! fold).

use fades_engine::{DECKS, EngineState};

use crate::App;
use crate::grid_fix::{self, PhaseTracker};

#[derive(Debug, Default)]
pub(crate) struct Housekeeping {
    tracker: PhaseTracker,
    next_sample_s: f64,
    /// Whether this run already removed the library's old date lists.
    dates_removed: bool,
    /// The library's slimming after an update.
    pub(super) compaction: super::library_compact::Compaction,
}

impl App {
    /// Every frame: the phase samples and, once,
    /// the removal of the date lists earlier versions kept.
    pub(crate) fn update_housekeeping(&mut self, state: &EngineState) {
        self.auto_save_layout_changes();
        self.update_compaction(state);
        self.browser.tick_trash();
        self.take_kit_changes();
        let now = self.epoch.elapsed().as_secs_f64();
        if now >= self.housekeeping.next_sample_s {
            self.housekeeping.next_sample_s = now + grid_fix::SAMPLE_SECONDS;
            for d in 0..self.settings.deck_count.min(DECKS) {
                let deck = &state.decks[d];
                if deck.loaded && deck.playing && state.sync.master.is_some_and(|m| m != d) {
                    self.housekeeping
                        .tracker
                        .add(d, f64::from(state.sync.phase[d]), now);
                } else {
                    self.housekeeping.tracker.clear(d);
                }
            }
        }
        let tracker = &self.housekeeping.tracker;
        for (d, view) in self.decks.iter_mut().enumerate() {
            view.phase_fix = tracker.settled(d, now).then(|| tracker.latest(d)).flatten();
        }
        if !self.housekeeping.dates_removed {
            self.remove_date_lists();
            self.merge_sent_lists();
            self.fold_fast_tempos();
        }
    }

    /// The drum kits follow what the trash did to their files.
    fn take_kit_changes(&mut self) {
        let changes = self.browser.take_kit_changes();
        if changes.is_empty() {
            return;
        }
        for change in changes {
            if let Err(e) = self.fx.kits.take_change(change) {
                crate::toast::error(e.to_string());
            }
        }
        self.fx.refresh_kits(&mut self.outbox);
    }

    /// Merges the "Sent tracks" lists earlier versions made one per share
    /// into the one "Sent" list, once the library is open.
    fn merge_sent_lists(&mut self) {
        let Some(lib) = self.browser.library() else {
            return;
        };
        match lib.merge_old_sent_lists() {
            Ok(0) => {}
            Ok(n) => {
                log::info!("sent lists: merged {n} lists into Sent");
                self.browser.refresh_changed(&[]);
            }
            Err(e) => log::warn!("sent lists: cannot merge the old lists: {e}"),
        }
    }

    /// Takes out the date lists earlier versions kept, once the library is open.
    fn remove_date_lists(&mut self) {
        let Some(lib) = self.browser.library() else {
            return;
        };
        self.housekeeping.dates_removed = true;
        match lib.remove_date_lists() {
            Ok(0) => {}
            Ok(n) => {
                log::info!("date lists: removed the {n} lists earlier versions kept");
                self.browser.refresh_changed(&[]);
            }
            Err(e) => log::warn!("date lists: cannot remove the old lists: {e}"),
        }
    }

    /// Halves, once, the stored tempos the automatic range now gives at
    /// half (155 BPM or more), when the tempo range is the automatic one.
    pub(crate) fn fold_fast_tempos(&mut self) {
        use fades_analysis::BpmRange;
        if BpmRange::from_mode(self.settings.bpm_range_mode) != BpmRange::AUTOMATIC {
            return;
        }
        let Some(lib) = self.browser.library() else {
            return;
        };
        match lib.fold_fast_tempos(BpmRange::AUTOMATIC_SHOWN.max) {
            Ok(0) => {}
            Ok(n) => {
                log::info!("tempos: {n} tracks at 155 BPM or more now given at half");
                self.browser.refresh_soon();
            }
            Err(e) => log::warn!("tempos: cannot halve the fast tempos: {e}"),
        }
    }

    /// The deck's grid was moved by its standing phase: the readings before
    /// the move no longer hold.
    pub(crate) fn grid_phase_fixed(&mut self, deck: usize) {
        self.housekeeping.tracker.clear(deck);
        if let Some(view) = self.decks.get_mut(deck) {
            view.phase_fix = None;
        }
    }
}
