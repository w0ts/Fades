use std::path::PathBuf;

use fades_analysis::Analysis;
use fades_control::{Action, Trigger};
use fades_engine::{Command, DECKS, DeckCommand, DeckState, EngineState, Grid};
use fades_formats::tempo::TempoMap;

use crate::browser::{AnalysedGrid, BrowserAction};
use crate::deck_view::{DeckEvent, LayoutEdit, LoadRequest};
use crate::features::Feature;
use crate::grid_edit::{self, GridEdit};
use crate::load_resets::{self, LoadSource};
use crate::stems::{self, LoadAs};
use crate::{App, tap_tempo, track_store};

impl App {
    pub(super) fn may_load(&mut self, deck: usize) -> bool {
        use crate::deck_informer::{Key, Notice};
        if self.decks.get(deck).is_some_and(|d| d.live) {
            self.decks[deck].notify_for(Notice::deck_type(), Key::DeckType);
            return false;
        }
        let blocked = self.settings.load_only_stopped && self.playing.get(deck) == Some(&true);
        if blocked {
            let notice = Notice::deck_locked();
            crate::toast::warning(crate::deck_informer::toast_text(deck, &notice));
            self.decks[deck].notify_for(notice, Key::DeckLocked);
        }
        !blocked
    }

    pub(crate) fn open_file(&mut self, deck: usize, path: PathBuf) {
        if !self.may_load(deck) {
            return;
        }
        if let Some(&id) = self.browser.add_files(std::slice::from_ref(&path)).first() {
            self.load_from_library(deck, id);
        } else {
            let mut request = LoadRequest::file(path);
            request.analysis = self.settings.load_analysis();
            self.decks[deck].load(request);
            self.reset_on_load(deck, LoadSource::Other);
        }
    }

    /// Files a later start of Fades handed over go to the decks that are not
    /// playing, in order; a playing deck is never loaded over.
    pub(crate) fn open_handed_files(&mut self) {
        let handed = self
            .wakes
            .as_ref()
            .map_or_default(crate::single_instance::Wakes::take);
        let free: Vec<usize> = (0..self.decks.len())
            .filter(|&d| !self.playing[d])
            .collect();
        for (deck, path) in free.into_iter().zip(handed) {
            self.open_file(deck, path);
        }
    }

    pub(crate) fn output_rate(&self) -> u32 {
        self.engine
            .as_ref()
            .map_or(44_100, |e| e.info().sample_rate)
    }

    /// Loads a track and nothing more: no AUTO step, no key shift (the
    /// deck's goes back to none).
    pub(crate) fn load_from_library(&mut self, deck: usize, id: i64) {
        self.load_track(deck, id, None, LoadAs::Primary, LoadSource::Other);
    }

    pub(crate) fn load_from_library_as(&mut self, deck: usize, id: i64, how: LoadAs) {
        self.load_track(deck, id, None, how, LoadSource::Other);
    }

    /// Loads a track from the matches ("Next", Auto DJ): the AUTO mode
    /// acts on it, and the deck takes the key shift Key-T found (none
    /// otherwise, so the deck never keeps an old one).
    pub(crate) fn load_match(&mut self, deck: usize, id: i64, how: LoadAs) {
        let semitones = self.browser.match_shift(id);
        let source = LoadSource::Next { shift: semitones };
        let Some(generation) = self.load_track(deck, id, None, how, source) else {
            return;
        };
        if semitones != 0 {
            self.outbox
                .push(Command::Deck(deck, DeckCommand::SetKeylock(true)));
        }
        self.automation_on_load(deck, generation);
    }

    /// A controller or keyboard load of the selected track: from the
    /// matches while the list shows them.
    pub(crate) fn load_selected(&mut self, deck: usize, id: i64, how: LoadAs) {
        if self.browser.matching() {
            self.load_match(deck, id, how);
        } else {
            self.load_track(deck, id, None, how, LoadSource::Other);
        }
    }

    pub(crate) fn duplicate_deck(&mut self, deck: usize, from: usize) {
        if deck == from || from >= DECKS {
            return;
        }
        let how = if self.engine_state().decks[from].stems {
            LoadAs::Stems
        } else {
            LoadAs::Track
        };
        if let Some(id) = self.decks[from].track_id() {
            self.load_track(deck, id, Some(from), how, LoadSource::Other);
        } else {
            self.duplicate_guest(deck, from, how);
        }
    }

    /// Loads `id` on `deck`, from `source`; the deck's generation before
    /// the load when it starts.
    fn load_track(
        &mut self,
        deck: usize,
        id: i64,
        duplicate_of: Option<usize>,
        how: LoadAs,
        source: LoadSource,
    ) -> Option<u64> {
        if !self.may_load(deck) {
            return None;
        }
        let generation = if let Some(guest) = self.browser.guest_load(id) {
            self.load_guest(deck, guest, duplicate_of, how)
        } else {
            self.load_library_track(deck, id, duplicate_of, how)?
        };
        self.reset_on_load(deck, source);
        Some(generation)
    }

    /// What a load sets back on `deck` (`load_resets`): its key shift (the
    /// matches' from Next, none otherwise), its stems' controls, and its
    /// channel's EQ unless a controller is connected.
    pub(crate) fn reset_on_load(&mut self, deck: usize, source: LoadSource) {
        let shift = load_resets::key_on_load(source);
        self.outbox
            .push(Command::Deck(deck, DeckCommand::SetKeyAdjust(shift)));
        let connected = self
            .controls
            .as_ref()
            .is_some_and(crate::controls::Controls::controller_connected);
        let resets = load_resets::reset_mixer_on_load(connected);
        if resets.stems {
            // Sent with the stems when they reach the deck.
            self.decks[deck].stem_controls =
                [fades_engine::StemControls::default(); fades_engine::STEMS];
        }
        if resets.eq {
            self.mixer.reset_eq(deck, &mut self.outbox);
        }
    }

    /// Loads library track `id` on `deck`; the deck's generation before the
    /// load when it starts.
    fn load_library_track(
        &mut self,
        deck: usize,
        id: i64,
        duplicate_of: Option<usize>,
        how: LoadAs,
    ) -> Option<u64> {
        let (id, mut request) = self.library_request(id)?;
        request.duplicate_of = duplicate_of;
        if duplicate_of.is_none() && self.settings.duplicate_same_track {
            request.duplicate_of = track_store::duplicate_source(
                deck,
                (0..DECKS).map(|d| (self.decks[d].track_id(), self.playing[d])),
                id,
            );
        }
        request.analysis = self.settings.load_analysis();
        let generated = self.browser.generated_stems(id);
        request.stems = stems::stems_to_play(
            &request.path,
            generated.as_deref(),
            self.settings.stems_default_load,
            how,
        );
        if let Some(file) = &request.stems {
            crate::realtime_stems::touch(file);
        }
        let loads_generated = request
            .stems
            .clone()
            .filter(|f| generated.as_ref() == Some(f));
        request.output_rate = self.output_rate();
        let generation = self.engine_state().decks[deck].generation;
        self.watch[deck] = Some(track_store::Watch::new(id, generation));
        self.decks[deck].load(request);
        if let Some(file) = loads_generated {
            self.refresh_stems(id, &file);
        }
        if self.settings.fill_hotcues {
            self.browser.fill_section_cues(id);
        }
        self.browser.measure_loaded(id);
        self.decks[deck].stems_wanted = stems::wants_stems(self.settings.stems_default_load, how);
        // From the load on, so that the stems' controls have their place
        // on the first frame that shows the track.
        self.decks[deck].stems_coming = self.stems_coming(deck);
        Some(generation)
    }

    /// How library track `id` loads (its id resolved), unless it cannot:
    /// unknown, or on a drive that is away (said in a toast).
    pub(crate) fn library_request(&mut self, id: i64) -> Option<(i64, LoadRequest)> {
        let id = self.browser.resolve(id)?;
        let lib = self.browser.library()?;
        let (Ok(Some(track)), Ok(cues)) = (lib.track(id), lib.cues(id)) else {
            return None;
        };
        if let Some(name) = self.browser.drive_away(&track.path) {
            crate::toast::warning(crate::browser::Browser::away_text(&name));
            return None;
        }
        let request = track_store::load_request(&track, &cues, self.settings.cue_to_marker);
        Some((id, request))
    }

    pub(crate) fn handle_browser_actions(&mut self, actions: Vec<BrowserAction>) {
        for action in actions {
            match action {
                BrowserAction::Load { deck, track } => self.load_from_library(deck, track),
                BrowserAction::LoadAs { deck, track, mode } => {
                    self.load_from_library_as(deck, track, mode.into());
                }
                BrowserAction::LoadSet { deck, set } => self.load_sample_set(deck, set),
                BrowserAction::ExportSet(set) => self.export_set(set),
                BrowserAction::ImportSet => self.import_set(),
                BrowserAction::FoldersChanged(folders) => self.set_music_folders(folders),
                BrowserAction::FoldersScanned(folders) => self.folders_scanned(&folders),
                BrowserAction::LibraryXmlChanged(path) => self.settings.library_xml = path,
                BrowserAction::Preview(commands) => {
                    self.outbox
                        .extend(commands.into_iter().map(Command::Preview));
                }
                BrowserAction::SaveLoop(from) => self.save_loop_from(from),
                BrowserAction::LoadMatch { deck, track, mode } => {
                    let how = mode.map_or(LoadAs::Primary, Into::into);
                    self.load_match(deck, track, how);
                }
                BrowserAction::GuestDrive { name, guest } => self.switch_guest_drive(&name, guest),
                BrowserAction::EditInTrackEditor(track) => self.edit_in_track_editor(track),
                BrowserAction::EditDeckInTrackEditor(deck) => self.edit_deck_in_track_editor(deck),
            }
        }
    }

    pub(crate) fn handle_deck_events(&mut self, events: Vec<DeckEvent>) {
        for event in events {
            match event {
                DeckEvent::Analyzed {
                    track_id,
                    analysis,
                    keep_grid,
                } => {
                    self.save_analysis(track_id, &analysis, keep_grid);
                    if !(self.settings.fill_hotcues && self.browser.fill_section_cues(track_id)) {
                        self.browser.find_automatic_cues(track_id);
                    }
                }
                DeckEvent::ShowInBrowser(track) => self.browser.jump_to_track(track),
                DeckEvent::Overview { track_id, overview } => {
                    self.browser.store_overview(track_id, &overview);
                }
                DeckEvent::Bend {
                    deck,
                    direction,
                    down,
                } => {
                    let trigger = if down {
                        Trigger::Press
                    } else {
                        Trigger::Release
                    };
                    let state = self.engine_state();
                    self.execute(Action::TempoBend { deck, direction }, trigger, &state);
                }
                DeckEvent::Action(action) => {
                    let state = self.engine_state();
                    self.execute(action, Trigger::Press, &state);
                }
                DeckEvent::Grid { deck, edit } => self.edit_grid(deck, edit),
                DeckEvent::Lock { deck, locked } => self.lock_track(deck, locked),
                DeckEvent::Reanalyse { deck, grid } => {
                    if let Some(track) = self.decks[deck]
                        .track_id()
                        .filter(|_| !self.decks[deck].locked())
                    {
                        self.browser.reanalyse_grid(track, grid);
                    }
                }
                DeckEvent::CuePick { deck, index } => self.pick_cue(deck, index),
                DeckEvent::CueRename { deck, name } => self.rename_cue(deck, &name),
                DeckEvent::Layout(edit) => self.apply_layout_edit(edit),
                DeckEvent::Duplicate { deck, from } => {
                    let source = self.engine_state().decks[from];
                    if source.loaded {
                        self.outbox
                            .push(Command::Deck(deck, DeckCommand::SetTempo(source.tempo)));
                        self.outbox
                            .push(Command::Deck(deck, DeckCommand::SetKeylock(source.keylock)));
                        self.outbox.push(Command::Deck(
                            deck,
                            DeckCommand::SetKeyAdjust(source.key_adjust),
                        ));
                        self.outbox.push(Command::Deck(
                            deck,
                            DeckCommand::Seek {
                                seconds: source.position_s,
                            },
                        ));
                        if source.playing {
                            self.outbox.push(Command::Deck(deck, DeckCommand::Play));
                        }
                    }
                }
            }
        }
    }

    /// A change asked for from a deck's right-click menu.
    fn apply_layout_edit(&mut self, edit: LayoutEdit) {
        if edit.apply_to(&mut self.settings) {
            return;
        }
        if let LayoutEdit::DeckType { deck, deck_type } = edit
            && deck < DECKS
        {
            let mut picked = [None; DECKS];
            picked[deck] = Some(deck_type);
            self.apply_deck_types(picked);
        }
    }

    pub(crate) fn beat_tap(&mut self, deck: usize, state: &DeckState) {
        if !state.loaded {
            return;
        }
        let Some(seed) =
            tap_tempo::deck_tap(&mut self.beat_taps[deck], state.position_s, state.tempo)
        else {
            return;
        };
        let Some(track_id) = self.decks[deck].track_id() else {
            return;
        };
        let transients = self
            .browser
            .library()
            .and_then(|lib| lib.transients(track_id).ok())
            .unwrap_or_default();
        if transients.is_empty() {
            crate::toast::warning(
                "Analyze the track first: detecting its BPM needs its transients.",
            );
            return;
        }
        let transients: Vec<_> = transients.iter().map(track_store::onset).collect();
        let taps: Vec<f32> = self.beat_taps[deck]
            .taps()
            .iter()
            .map(|&t| t as f32)
            .collect();
        let (bpm, anchor_s) = fades_analysis::tap::tapped_grid(&transients, seed as f32, &taps);
        let bpm = f64::from(bpm);
        if let Some(old) = self.decks[deck].grid(state).and_then(Grid::to_map) {
            // The tapped tempo and anchor; later markers stay.
            if let Some(map) = old.retimed(bpm, f64::from(anchor_s)) {
                self.set_deck_grid(deck, &map);
                self.store_grid(deck, &map);
            }
        } else if let Some(lib) = self.browser.library()
            && let Err(e) = lib.save_analysis(
                track_id,
                &fades_library::AnalysisUpdate {
                    bpm: Some(bpm),
                    ..Default::default()
                },
            )
        {
            log::warn!("cannot store tempo: {e}");
        } else {
            self.browser.refresh_track(track_id);
        }
    }

    pub(crate) fn edit_grid(&mut self, deck: usize, edit: GridEdit) {
        let position_s = self.engine_state().decks[deck].position_s;
        self.edit_grid_at(deck, edit, position_s);
    }

    /// `edit` of deck `deck`'s grid at `at_s` (the playhead, or in the
    /// Track Editor the place pointed at): stored, one undo step.
    pub(crate) fn edit_grid_at(&mut self, deck: usize, edit: GridEdit, at_s: f64) {
        let state = self.engine_state().decks[deck];
        if self.view(deck).locked() {
            return;
        }
        if let Some(map) = self
            .view(deck)
            .grid(&state)
            .and_then(Grid::to_map)
            .and_then(|m| grid_edit::apply(&m, edit, at_s))
        {
            self.set_deck_grid(deck, &map);
            self.store_grid(deck, &map);
            if matches!(edit, GridEdit::FixPhase(_)) {
                self.grid_phase_fixed(deck);
            }
        }
    }

    pub(crate) fn background_work(&mut self, ctx: &eframe::egui::Context, state: &EngineState) {
        if self.share_zooms() {
            ctx.request_repaint();
        }
        self.persist_hotcues(state);
        self.watch_audio(ctx);
        self.midi_clock.watch(
            (
                self.settings.midi_clock_send,
                self.settings.midi_clock_all_ports,
            ),
            &self.settings.midi_clock_outputs,
            &mut self.outbox,
        );
        self.update_bends(state);
        self.update_key_resets();
        self.update_auto_gain();
        self.sync_status(state);
        self.update_auto_fade(ctx, self.last_frame.elapsed().as_secs_f64());
        self.update_automation(ctx, state);
        self.update_housekeeping(state);
        self.update_drives(ctx);
        for (d, (view, &tick)) in self.decks.iter_mut().zip(&state.ticks).enumerate() {
            view.tick = tick;
            view.focused = d == self.focus.deck;
        }
        let features = &self.settings.features;
        self.fx
            .set_drum_machine(features.on(Feature::DrumMachine), &mut self.outbox);
        let coming: [bool; DECKS] = std::array::from_fn(|d| self.stems_coming(d));
        let always = self.stems_always();
        for (d, (view, deck)) in self.decks.iter_mut().zip(&state.decks).enumerate() {
            view.show_stems = features.on(Feature::Stems);
            view.stems_coming = coming[d];
            view.stems_always = always;
            view.sample_decks = features.on(Feature::SampleDecks);
            view.deck_count = self.settings.deck_count;
            view.end_warning_s = self.settings.end_warning_s;
            view.auto_cue_db = self.settings.auto_cue[d].then_some(self.settings.auto_cue_level_db);
            view.track_end_warning(deck);
        }
        self.browser.set_context(ctx);
        let grids = self.browser.collect_analysis();
        self.browser.collect_stems();
        self.update_live_stems(ctx, state);
        self.browser.collect_retag();
        self.apply_analysed_grids(&grids, state);
        let cues = self.browser.collect_section_cues();
        self.apply_section_cues(&cues);
        self.update_automatic_cues();
        self.tap.expire(self.epoch.elapsed().as_secs_f64());
    }

    pub(crate) fn apply_analysed_grids(&mut self, grids: &[AnalysedGrid], state: &EngineState) {
        for g in grids {
            for deck in Self::slots() {
                if self.view(deck).track_id() != Some(g.track) || self.view(deck).locked() {
                    continue;
                }
                let old = self
                    .view(deck)
                    .grid(&state.decks[deck])
                    .and_then(Grid::to_map);
                if let Some(map) = track_store::analysed_grid(g, old.as_ref()) {
                    self.set_deck_grid(deck, &map);
                }
            }
        }
    }

    /// Gives the decks holding a track its newly stored cues.
    pub(crate) fn apply_section_cues(&mut self, changed: &[(i64, Vec<fades_library::CuePoint>)]) {
        for (track, cues) in changed {
            self.give_cues(*track, cues);
        }
    }

    /// Gives the decks holding `track` these cue points; the decks it went
    /// to.
    pub(crate) fn give_cues(&mut self, track: i64, cues: &[fades_library::CuePoint]) -> Vec<usize> {
        let mut given = Vec::new();
        for deck in Self::slots() {
            if self.view(deck).track_id() != Some(track) {
                continue;
            }
            if let Some(list) = self.view_mut(deck).cues_mut() {
                *list = crate::cue_list::CueList::new(cues);
                let hotcues = list.hotcues();
                self.send_hotcues(deck, hotcues);
                given.push(deck);
            }
        }
        given
    }

    pub(crate) fn lock_track(&mut self, deck: usize, locked: bool) {
        let Some(track_id) = self.view(deck).track_id() else {
            return;
        };
        if let Some(lib) = self.browser.library() {
            if let Err(e) = lib.set_locked(&[track_id], locked) {
                log::warn!("cannot lock the track: {e}");
                return;
            }
            for d in Self::slots() {
                if self.view(d).track_id() == Some(track_id) {
                    self.view_mut(d).set_locked(locked);
                }
            }
            self.browser.refresh_track(track_id);
        }
    }

    /// Gives deck `deck` the grid of `map`, shared with its view.
    pub(crate) fn set_deck_grid(&mut self, deck: usize, map: &TempoMap) {
        let command = self
            .view_mut(deck)
            .set_grid(Some(Grid::shared(map.clone())));
        self.outbox.push(command);
    }

    pub(crate) fn store_grid(&mut self, deck: usize, map: &TempoMap) {
        let Some(track_id) = self.view(deck).track_id() else {
            return;
        };
        let before = self.editable_grid(track_id);
        if self.write_grid(track_id, map) {
            self.record_grid(track_id, before, map);
            self.share_grid(deck, track_id, map);
        }
    }

    /// Stores `map` as the track's beatgrid; undo and redo write through
    /// here too. The first stored map takes the grid-marker cues in: the
    /// decks holding the track drop them from their cues.
    pub(crate) fn write_grid(&mut self, track_id: i64, map: &TempoMap) -> bool {
        let Some(lib) = self.browser.library() else {
            return false;
        };
        let stored = lib
            .save_grid_map(track_id, map)
            .inspect_err(|e| log::warn!("cannot store grid: {e}"))
            .unwrap_or(false);
        let cues = stored.then(|| lib.cues(track_id).ok()).flatten();
        self.browser.refresh_track(track_id);
        self.browser.tags_changed(&[track_id]);
        let mut marked = false;
        for view in self.decks.iter_mut().chain([&mut self.editor.view]) {
            if stored && view.track_id() == Some(track_id) {
                view.set_grid_stored();
                marked |= view
                    .cues()
                    .is_some_and(|c| c.cues().any(|c| c.kind == fades_library::CuePoint::GRID));
            }
        }
        if marked && let Some(cues) = &cues {
            self.give_cues(track_id, cues);
        }
        stored
    }

    fn save_analysis(&mut self, track_id: i64, analysis: &Analysis, keep_grid: bool) {
        let Some(lib) = self.browser.library() else {
            return;
        };
        let known_key = lib
            .track(track_id)
            .ok()
            .flatten()
            .is_some_and(|t| !t.key_text.is_empty());
        let update = track_store::analysis_update(analysis, keep_grid, known_key);
        let saved = lib
            .save_analysis(track_id, &update)
            .inspect_err(|e| log::warn!("cannot store analysis: {e}"))
            .is_ok();
        self.browser.refresh_track(track_id);
        self.browser.tags_changed(&[track_id]);
        // A track whose tempo changes: its map replaces the steady grid
        // (never a locked one), in the library and on the decks.
        if let Some(map) = analysis.tempo_map.as_ref().filter(|_| saved && !keep_grid)
            && self.write_grid(track_id, map)
        {
            for deck in Self::slots() {
                if self.view(deck).track_id() == Some(track_id) && !self.view(deck).locked() {
                    self.set_deck_grid(deck, map);
                }
            }
        }
    }

    pub(crate) fn persist_hotcues(&mut self, state: &EngineState) {
        for deck in 0..DECKS {
            if self.decks[deck].is_decoding() {
                continue;
            }
            let library = self.decks[deck].track_id();
            // A guest's hotcues follow in memory and are never stored.
            let guest = self.decks[deck].guest().map(|_| track_store::GUEST_TRACK);
            let Some(track_id) = library.or(guest) else {
                continue;
            };
            let d = &state.decks[deck];
            if d.hotcue_sets < self.decks[deck].hotcue_sets() {
                // The engine still shows an older set of the app's own: the
                // latest is on its way.
                continue;
            }
            let watch = self.watch[deck]
                .get_or_insert_with(|| track_store::Watch::new(track_id, d.generation));
            if let Some(changed) = watch.observe(track_id, d.generation, d.loaded, d.hotcues)
                && self.decks[deck]
                    .cues_mut()
                    .is_some_and(|cues| cues.sync_hotcues(&changed))
                && library.is_some()
            {
                self.save_cues(deck);
            }
        }
    }

    pub(crate) fn save_cues(&mut self, deck: usize) {
        let view = self.view(deck);
        let (Some(track_id), Some(cues)) = (view.track_id(), view.cues()) else {
            return;
        };
        let cues: Vec<_> = cues.cues().cloned().collect();
        let before = self.stored_cues(track_id);
        if self.write_cues(track_id, &cues) {
            self.share_cues(deck, track_id, &cues);
            self.record_cues(track_id, before, cues);
        }
    }

    /// Stores the track's cue points; undo and redo write through here too.
    pub(crate) fn write_cues(&mut self, track_id: i64, cues: &[fades_library::CuePoint]) -> bool {
        let stored = self.browser.library().is_some_and(|lib| {
            lib.save_cues(track_id, cues)
                .inspect_err(|e| log::warn!("cannot store cue points: {e}"))
                .is_ok()
        });
        self.browser.refresh_track(track_id);
        stored
    }
}
