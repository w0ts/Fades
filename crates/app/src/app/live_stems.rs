//! Realtime stems on the decks: separation starts when a track without
//! stems is loaded, follows the playheads, and stops when the deck loads
//! something else.

use std::sync::Arc;

use eframe::egui;
use fades_engine::{Command, DECKS, DeckCommand, EngineState};

use crate::App;
use crate::features::Feature;
use crate::realtime_stems::{Keep, Refresh, Start};
use crate::stem_jobs::LiveRequest;

/// Gigabytes, in bytes.
const GB: u64 = 1_000_000_000;

impl App {
    pub(crate) fn update_live_stems(&mut self, ctx: &egui::Context, state: &EngineState) {
        for deck in 0..DECKS {
            self.follow_live_stems(deck, state);
            if self.live_stems_start(deck, state).starts() && !self.stem_hash_waits(deck, ctx) {
                self.start_live_stems(deck, ctx);
            }
        }
    }

    /// Whether the stem hash of the track on `deck` is still being worked
    /// out from its file, on a thread of its own (it reads the whole file,
    /// which would hold the screen still): the separation starts once it
    /// is there.
    fn stem_hash_waits(&mut self, deck: usize, ctx: &egui::Context) -> bool {
        let Some(track) = self.decks[deck].track_id() else {
            return false;
        };
        let waits = self.browser.stem_hash_waits(track);
        if waits {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        waits
    }

    /// Gives the worker the deck's playhead, or stops its job when the deck
    /// no longer shows those stems.
    fn follow_live_stems(&self, deck: usize, state: &EngineState) {
        let jobs = self.browser.stem_jobs();
        let Some(growing) = jobs.live_growing(deck) else {
            return;
        };
        let shown = self.decks[deck]
            .growing()
            .is_some_and(|g| Arc::ptr_eq(g, &growing));
        if !shown {
            jobs.stop_live(deck);
            return;
        }
        let d = &state.decks[deck];
        let speed = if d.playing { d.tempo } else { 0.0 };
        jobs.set_playhead(deck, d.position_s, speed);
    }

    fn live_stems_start(&self, deck: usize, state: &EngineState) -> Start {
        let view = &self.decks[deck];
        let playing = &state.decks[deck];
        let whole = view.plain_audio().is_some() && playing.loaded && !playing.stems;
        let guest = view.guest().is_some();
        self.separation(
            deck,
            view.track_id().or_else(|| self.guest_job(deck, guest)),
            whole,
        )
    }

    /// The separation job's track of the guest's track on `deck`, when
    /// `guest`.
    fn guest_job(&self, deck: usize, guest: bool) -> Option<i64> {
        guest
            .then(|| self.guest_stem_place(deck))
            .flatten()
            .map(|(job, _, _)| job)
    }

    /// Whether every track a deck loads gets stems: live separation can run
    /// and tracks load as stems. The decks then keep the stems' room.
    pub(crate) fn stems_always(&self) -> bool {
        self.settings.realtime_stems
            && self.settings.features.on(Feature::Stems)
            && self.settings.stems_default_load == crate::stems::DefaultLoad::Stems
            && self.browser.stem_jobs().has_model()
            && fades_separate::supported()
    }

    /// Whether stems will come for the track deck `deck` loads or plays
    /// (`realtime_stems::stems_coming`): the same rule as the start of a
    /// separation, without waiting for the deck to play the whole track.
    pub(crate) fn stems_coming(&self, deck: usize) -> bool {
        let view = &self.decks[deck];
        let stem_file = view.loads_stem_file();
        let track = view
            .coming_track()
            .or_else(|| self.guest_job(deck, view.coming_guest().is_some()));
        let separation = self.separation(deck, track, !stem_file);
        crate::realtime_stems::stems_coming(stem_file, separation)
    }

    /// What decides a separation of `track` on `deck`; `whole`: the deck
    /// plays the whole plain track (or, ahead of it, will).
    fn separation(&self, deck: usize, track: Option<i64>, whole: bool) -> Start {
        let view = &self.decks[deck];
        let enabled = self.settings.realtime_stems && self.settings.features.on(Feature::Stems);
        let mix = view.plain_audio();
        let plain_track = enabled && whole && track.is_some() && !view.live && view.stems_wanted;
        let jobs = self.browser.stem_jobs();
        Start {
            enabled,
            can_separate: plain_track && jobs.has_model() && fades_separate::supported(),
            plain_track,
            has_stems: plain_track
                && match track {
                    Some(id) if id < 0 => self
                        .guest_stem_place(deck)
                        .is_some_and(|(_, _, target)| target.is_file()),
                    Some(id) => self.browser.generated_stems(id).is_some(),
                    None => false,
                },
            tried: mix.is_some_and(|m| jobs.tried(deck, m)),
        }
    }

    /// A deck loads the stems Fades made for `track` (`file`): when an
    /// earlier separation made them (`stems::stale`), the deck plays them
    /// while the track is separated again in the background, under the
    /// realtime stems' setting (`realtime_stems::Refresh`). The deck keeps
    /// the stems it loaded; the next load plays the new ones.
    pub(crate) fn refresh_stems(&mut self, track: i64, file: &std::path::Path) {
        let jobs = self.browser.stem_jobs();
        let can_separate = self.settings.realtime_stems
            && self.settings.features.on(Feature::Stems)
            && jobs.has_model()
            && fades_separate::supported();
        let refresh = Refresh {
            can_separate,
            stale: can_separate && crate::stems::stale(file),
            separating: jobs.has_track(track),
        };
        if refresh.starts() {
            self.browser.refresh_stems(track, file);
        }
    }

    /// Starts separating the track on `deck` (whether or not the model is
    /// there: without it the job ends and the deck keeps the mix).
    pub(crate) fn start_live_stems(&mut self, deck: usize, ctx: &egui::Context) {
        let Some(mix) = self.decks[deck].plain_audio().cloned() else {
            return;
        };
        let keep = self.settings.realtime_stems_keep;
        let place = match self.decks[deck].track_id() {
            Some(track) => {
                self.browser.stem_jobs_mut().mark_tried(deck, &mix);
                self.browser
                    .live_stem_place(track, keep)
                    .map(|(file, targets, cache)| (track, file, targets, cache))
            }
            // A guest's track: its stems go to the scratch folder only.
            None => self.guest_stem_place(deck).map(|(track, file, target)| {
                self.browser.stem_jobs_mut().mark_tried(deck, &mix);
                (track, file, vec![target], None)
            }),
        };
        let Some((track, file, targets, cache)) = place else {
            return;
        };
        let limit = u64::from(self.settings.stem_cache_gb) * GB;
        let request = LiveRequest {
            deck,
            track,
            file,
            mix,
            targets,
            trim: cache
                .filter(|_| keep == Keep::Cache)
                .map(|dir| (dir, limit)),
        };
        let Some(growing) = self.browser.stem_jobs_mut().start_live(request, ctx) else {
            return;
        };
        self.outbox
            .push(Command::Deck(deck, DeckCommand::Grow(Arc::clone(&growing))));
        if !self.decks[deck].attach_growing(growing, &mut self.outbox) {
            self.browser.stem_jobs().stop_live(deck);
        }
    }
}
