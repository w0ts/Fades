//! Realtime stems on the decks: separation starts when a track without
//! stems is loaded, follows the playheads, and stops when the deck loads
//! something else.

use std::sync::Arc;

use eframe::egui;
use fades_engine::{Command, DECKS, DeckCommand, EngineState, STEMS};

use crate::App;
use crate::deck_informer::{Level, Notice};
use crate::features::Feature;
use crate::realtime_stems::{Held, Keep, Refresh, Start, holds_start, memory_tight, plain_reason};
use crate::stem_jobs::LiveRequest;
use crate::stem_jobs::live::{MoveCandidate, hint_switch, pick_move, switch_ready};

/// Gigabytes, in bytes.
const GB: u64 = 1_000_000_000;

impl App {
    pub(crate) fn update_live_stems(&mut self, ctx: &egui::Context, state: &EngineState) {
        let limited = crate::memory::limited();
        let available = crate::memory::available();
        self.switch_moved_stems(state);
        if memory_tight(limited, available) {
            self.relieve_memory(state, available);
        }
        for deck in 0..DECKS {
            self.follow_live_stems(deck, state);
            let start = self.live_stems_start(deck, state);
            let held = holds_start(
                limited,
                state.decks[deck].playing,
                self.browser.stem_jobs().live_others(deck),
                available,
            );
            let hash_waits = start.starts() && !held && self.stem_hash_waits(deck, ctx);
            let reason = self.live_stems_reason(deck, start, held, hash_waits);
            self.note_live_stems(deck, reason);
            if start.starts() && !held && !hash_waits {
                self.start_live_stems(deck, ctx);
            }
        }
    }

    /// Why live stems do not start on `deck` now (`None`: they start).
    pub(crate) fn live_stems_reason(
        &self,
        deck: usize,
        start: Start,
        held: bool,
        hash_waits: bool,
    ) -> Option<String> {
        let view = &self.decks[deck];
        if start.enabled && start.within_limit && !start.plain_track {
            let held = if view.track_id().is_none() && view.guest().is_none() {
                Held::NoTrack
            } else if view.plain_audio().is_some() {
                Held::Whole
            } else {
                Held::NotWhole
            };
            return Some(plain_reason(view.live, view.stems_wanted, held).to_owned());
        }
        match start.why_not() {
            Some("outside the live stems decks limit") => Some(format!(
                "outside the live stems decks limit ({})",
                self.device_test.effective().live_stems_decks
            )),
            Some(reason) => Some(reason.to_owned()),
            None if held => Some("held for memory".to_owned()),
            None if hash_waits => Some("waiting for the file's fingerprint".to_owned()),
            None => None,
        }
    }

    /// Logs the reason once per load, again when it changes; a start says
    /// nothing here (`start_live_stems` logs its own outcome).
    pub(crate) fn note_live_stems(&mut self, deck: usize, reason: Option<String>) -> bool {
        let Some(reason) = reason else {
            return false;
        };
        let track = self.decks[deck].track_id();
        let mix = self.decks[deck].plain_audio().cloned();
        let new = self
            .browser
            .stem_jobs_mut()
            .note_start(deck, track, mix.as_ref(), &reason);
        if new {
            log::info!("realtime stems: not started on deck {deck}: {reason}");
        }
        new
    }

    /// The system allows little more: the live stems of one deck held in
    /// memory move to flash (`live::pick_move`; one deck at a time, the
    /// next once memory is still short after it). Only stems that cannot
    /// go there (no flash, a write failed) are given back, on decks that do
    /// not play, so the app is not stopped.
    pub(super) fn relieve_memory(&mut self, state: &EngineState, available: Option<u64>) {
        let jobs = self.browser.stem_jobs();
        if jobs.live_moving() {
            return;
        }
        let candidates: Vec<MoveCandidate> = (0..DECKS)
            .filter(|&deck| jobs.live_move_failed(deck).is_none())
            .filter_map(|deck| {
                let g = jobs.live_growing(deck).filter(|g| g.streams().is_none())?;
                Some(MoveCandidate {
                    deck,
                    playing: state.decks[deck].playing,
                    bytes: (g.ready_blocks() * fades_engine::STEM_BLOCK * 2 * 2 * STEMS) as u64,
                })
            })
            .collect();
        let dir = self.streaming.as_ref().map(|s| s.dir.clone());
        let no_flash = match (dir, pick_move(&candidates)) {
            (Some(dir), Some(deck)) => match crate::streaming::live_stems_path(&dir) {
                Some(path) => {
                    if jobs.ask_live_move(deck, path, available) {
                        return;
                    }
                    None
                }
                None => Some("no folder for them on flash"),
            },
            (None, Some(_)) => Some("they cannot go to flash here"),
            (_, None) => None,
        };
        self.give_back_idle_stems(state, available, no_flash);
    }

    /// The decks that do not play and whose stems in memory cannot go to
    /// flash (`no_flash`, or their move failed) give them back (they play
    /// the plain track again, and are not separated again for this load).
    fn give_back_idle_stems(
        &mut self,
        state: &EngineState,
        available: Option<u64>,
        no_flash: Option<&str>,
    ) {
        for deck in 0..DECKS {
            let jobs = self.browser.stem_jobs();
            let in_memory = jobs
                .live_growing(deck)
                .is_some_and(|g| g.streams().is_none());
            if state.decks[deck].playing || !in_memory {
                continue;
            }
            let Some(why) = jobs.live_move_failed(deck).or(no_flash.map(str::to_owned)) else {
                continue;
            };
            jobs.stop_live(deck);
            if self.decks[deck].detach_growing(&mut self.outbox) {
                log::warn!(
                    "memory: only {} MiB left: deck {deck} gives its realtime stems back ({why})",
                    available.unwrap_or(0) >> 20
                );
                self.decks[deck].notify(Notice::auto(
                    Level::Warning,
                    "Low memory",
                    "Stems were dropped on a deck that is not playing",
                ));
            }
        }
    }

    /// Decks whose live stems were written to flash switch to them once the
    /// file holds where the deck plays (`live::switch_ready`): the engine
    /// takes them in place of the ones in memory between two callbacks
    /// (the same bits), and the ones in memory go back through its garbage.
    fn switch_moved_stems(&mut self, state: &EngineState) {
        for deck in 0..DECKS {
            let Some(written) = self.browser.stem_jobs().live_written(deck) else {
                continue;
            };
            let shown = self.decks[deck]
                .growing()
                .is_some_and(|g| Arc::ptr_eq(g, &written.from));
            if !shown {
                continue;
            }
            let d = &state.decks[deck];
            let speed = if d.playing { d.tempo } else { 0.0 };
            if !switch_ready(&written.from, &written.to, d.position_s, speed) {
                hint_switch(&written.to, d.position_s, speed);
                continue;
            }
            self.outbox.push(Command::Deck(
                deck,
                DeckCommand::Grow(Arc::clone(&written.to)),
            ));
            self.decks[deck].swap_growing(Arc::clone(&written.to));
            self.browser.stem_jobs().settle_live_move(deck);
            log::info!(
                "streaming: memory is short ({} MiB left): the live stems of deck {deck} move \
                 to flash ({} MiB written)",
                written
                    .left
                    .map_or_else(|| "?".to_owned(), |a| (a >> 20).to_string()),
                written.bytes >> 20
            );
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

    /// Whether a realtime separation or a Performance test runs: the
    /// screen then draws less often (`repaint`).
    pub(crate) fn separating(&self) -> bool {
        self.browser.stem_jobs().live_running() || self.device_test.running()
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

    /// A track loaded from the library while realtime stems are on and the
    /// model is not there: asks to download it (nothing else would say why
    /// the stems do not come).
    pub(crate) fn ask_for_stem_model(&mut self, id: i64) {
        let wanted = self.settings.realtime_stems && self.settings.features.on(Feature::Stems);
        if wanted && !self.browser.stem_jobs().has_model() && fades_separate::supported() {
            self.browser.ask_stem_model(id);
        }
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
    pub(super) fn separation(&self, deck: usize, track: Option<i64>, whole: bool) -> Start {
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
            within_limit: self
                .device_test
                .effective()
                .stems_fit(jobs.live_others_count(deck)),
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
            let id = self.decks[deck]
                .track_id()
                .or_else(|| self.guest_job(deck, true));
            log::warn!(
                "realtime stems: no place for the stems of track {} on deck {deck} (no local \
                 file, a stem file, no fingerprint, or the music folder is away)",
                id.map_or_else(|| "?".to_owned(), |id| id.to_string())
            );
            return;
        };
        let limit = u64::from(self.settings.stem_cache_gb) * GB;
        let stream = self.live_stems_file(deck, &mix);
        let request = LiveRequest {
            deck,
            track,
            file,
            mix,
            targets,
            trim: cache
                .filter(|_| keep == Keep::Cache)
                .map(|dir| (dir, limit)),
            stream,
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
