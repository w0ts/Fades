use std::path::PathBuf;

use fades_analysis::Analysis;
use fades_control::{Action, Trigger};
use fades_engine::{Command, DECKS, DeckCommand, DeckState, EngineState, Grid};
use fades_formats::tempo::{Beats as _, TempoMap};

use crate::browser::{AnalysedGrid, BrowserAction};
use crate::deck_view::{DeckEvent, DeckPlay, LayoutEdit, LoadRequest, Tapped};
use crate::features::Feature;
use crate::grid_edit::{self, GridEdit};
use crate::load_resets::{self, LoadSource};
use crate::stems::{self, LoadAs};
use crate::{App, tap_tempo, track_store};

/// A grid whose beats move by more than this share of a beat makes a synced
/// deck jump.
const BEAT_MOVES: f64 = 0.02;

/// A channel fader at or under this is down: the deck is not heard (-80 dB),
/// and some controllers' faders rest a hair above zero.
const FADER_DOWN: f32 = 0.01;

/// Whether a load must not replace what a deck plays: it plays, and its
/// channel's fader is up. A deck nobody hears is as free as a stopped one.
fn in_use(playing: bool, fader: f32) -> bool {
    playing && fader > FADER_DOWN
}

impl App {
    /// The decks a load must not replace the track of now (`in_use`).
    pub(crate) fn decks_in_use(&self) -> [bool; DECKS] {
        let faders = self.mixer.status().fader;
        std::array::from_fn(|d| in_use(self.playing[d], faders[d]))
    }

    /// Whether a load onto `deck` over a playing track is refused now.
    pub(super) fn load_locked(&self, deck: usize) -> bool {
        self.settings.load_only_stopped && self.decks_in_use().get(deck) == Some(&true)
    }

    /// Why `deck`'s type takes no track (`DeckType::refuses_tracks`): an
    /// Overbridge, sample or live input deck.
    pub(crate) fn refuses_tracks(&self, deck: usize) -> Option<&'static str> {
        (deck < self.decks.len())
            .then(|| self.deck_type(deck).refuses_tracks())
            .flatten()
    }

    /// Whether the app refuses a load onto `deck` now: a deck whose type
    /// takes no track, or one playing with its fader up, with loads only
    /// on stopped decks.
    pub(super) fn load_refused(&self, deck: usize) -> bool {
        self.refuses_tracks(deck).is_some() || self.load_locked(deck)
    }

    pub(super) fn may_load(&mut self, deck: usize) -> bool {
        use crate::deck_informer::{Key, Notice};
        if let Some(why) = self.refuses_tracks(deck) {
            let notice = Notice::deck_type(crate::i18n::tr(why));
            self.decks[deck].notify_for(notice, Key::DeckType);
            return false;
        }
        let blocked = self.load_locked(deck);
        if blocked {
            let notice = Notice::deck_locked();
            crate::toast::warning(crate::deck_informer::toast_text(deck, &notice));
            self.decks[deck].notify_for(notice, Key::DeckLocked);
        }
        !blocked
    }

    /// `deck` turned into a type that takes no track (an Overbridge,
    /// sample or live input deck): the track it held goes, from the engine
    /// and from the panel, so nothing of it (waveform, sections, cues,
    /// grid, title) shows in the deck, its overview or its strip above the
    /// decks. A dropped file stays known to the session.
    pub(crate) fn unload_for_type(&mut self, deck: usize) {
        if deck >= DECKS {
            return;
        }
        self.keep_dropped(deck);
        self.outbox.push(Command::Deck(deck, DeckCommand::Pause));
        self.outbox.push(Command::Deck(deck, DeckCommand::Unload));
        self.decks[deck].show_empty();
        self.watch[deck] = None;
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
            request.stream = self.stream_setup(deck);
            self.decks[deck].load(request);
            self.reset_on_load(deck, LoadSource::Other);
        }
    }

    /// A file dropped on a deck: it loads there and stays out of the
    /// collection (`session_files`). A file the library already holds loads
    /// as its track.
    pub(crate) fn load_dropped_file(&mut self, deck: usize, path: PathBuf) {
        if !self.may_load(deck) {
            return;
        }
        let known = self
            .browser
            .with_lib_value(|lib| lib.track_by_path(&path.to_string_lossy()))
            .ok()
            .flatten();
        if let Some(track) = known {
            self.load_from_library(deck, track.id);
        } else {
            self.load_outside_file(deck, path);
        }
    }

    /// Files a later start of Fades handed over go to the shown decks that
    /// are not playing, in order, then to those playing with their fader
    /// down; a deck that is heard is never loaded over.
    pub(crate) fn open_handed_files(&mut self) {
        let mut handed = self.idle.take_handed();
        handed.extend(
            self.wakes
                .as_ref()
                .map_or_default(crate::single_instance::Wakes::take),
        );
        let in_use = self.decks_in_use();
        let mut free: Vec<usize> = (0..self.settings.deck_count.min(self.decks.len()))
            .filter(|&d| !in_use[d] && self.deck_type(d).takes_tracks())
            .collect();
        free.sort_by_key(|&d| self.playing[d]);
        for path in handed.iter().skip(free.len()) {
            log::info!("no free deck for {}", path.display());
        }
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

    /// Deck `from`'s header dropped on `deck`: its track loads there. A
    /// file outside the library loads as a dropped file does.
    pub(crate) fn load_from_deck(&mut self, deck: usize, from: usize) {
        if deck == from || from >= DECKS {
            return;
        }
        if let Some(path) = self.decks[from].plain_file() {
            self.load_dropped_file(deck, path);
        } else {
            self.duplicate_deck(deck, from);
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
        self.load_track_now(deck, id, duplicate_of, how, source)
    }

    /// [`Self::load_track`] without asking whether the deck takes a load:
    /// for a load the person already said yes to.
    pub(super) fn load_track_now(
        &mut self,
        deck: usize,
        id: i64,
        duplicate_of: Option<usize>,
        how: LoadAs,
        source: LoadSource,
    ) -> Option<u64> {
        let generation = if let Some(guest) = self.browser.guest_load(id) {
            self.load_guest(deck, guest, duplicate_of, how)
        } else {
            self.ask_for_stem_model(id);
            self.load_library_track(deck, id, duplicate_of, how)?
        };
        self.reset_on_load(deck, source);
        Some(generation)
    }

    /// What a load sets back on `deck` (`load_resets`): its key shift (the
    /// matches' from Next, none otherwise), its stems' controls, and its
    /// channel's EQ unless a controller is connected; on STEM knobs also
    /// its EQ and filter.
    pub(crate) fn reset_on_load(&mut self, deck: usize, source: LoadSource) {
        let shift = load_resets::key_on_load(source);
        self.outbox
            .push(Command::Deck(deck, DeckCommand::SetKeyAdjust(shift)));
        let connected = self
            .controls
            .as_ref()
            .is_some_and(crate::controls::Controls::controller_connected);
        let stem_knobs = self.mixer.stem_knobs(deck)
            || self.controls.as_ref().is_some_and(|c| c.stem_knobs(deck));
        let resets = load_resets::reset_mixer_on_load(connected, stem_knobs);
        if resets.stems {
            // Sent with the stems when they reach the deck.
            self.decks[deck].stem_controls =
                [fades_engine::StemControls::default(); fades_engine::STEMS];
        }
        if resets.eq {
            self.mixer.reset_eq(deck, &mut self.outbox);
        }
        if resets.filter {
            self.mixer.reset_filter(deck, &mut self.outbox);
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
        request.stream = self.stream_setup(deck);
        let generation = self.engine_state().decks[deck].generation;
        self.watch[deck] = Some(track_store::Watch::new(id, generation));
        self.decks[deck].load(request);
        if let Some(file) = loads_generated {
            log::info!("realtime stems: deck {deck} loads the stems made earlier for track {id}");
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
        // A row of a computer's library (Wi-Fi sync) loads the local file of
        // the same audio, with the computer's cues when the local one has
        // none; without the audio here it cannot load.
        let (id, remote_cues) = match self.browser.load_target(id) {
            crate::browser::LoadOf::Elsewhere => (self.browser.resolve(id)?, Vec::new()),
            crate::browser::LoadOf::Here { local, cues } => (local, cues),
            crate::browser::LoadOf::NotHere => {
                crate::toast::warning(crate::i18n::tr(
                    "The audio of this track is not on this device.",
                ));
                return None;
            }
        };
        let lib = self.browser.library()?;
        let (Ok(Some(track)), Ok(mut cues)) = (lib.track(id), lib.cues(id)) else {
            return None;
        };
        if !remote_cues.is_empty() {
            // The local beat grid stays; the computer's cues are added to it.
            cues.retain(fades_library::CuePoint::is_beatgrid);
            cues.extend(remote_cues);
        }
        if let Some(why) = self.browser.unavailable(&track.path) {
            crate::toast::warning(why);
            return None;
        }
        let request = track_store::load_request(&track, &cues, self.settings.cue_to_marker);
        Some((id, request))
    }

    pub(crate) fn handle_browser_actions(&mut self, actions: Vec<BrowserAction>) {
        for action in actions {
            match action {
                BrowserAction::Load { deck, track } => {
                    if !self.hold_load_over(deck, track, LoadAs::Primary) {
                        self.load_from_library(deck, track);
                        self.show_deck_after_load(deck);
                    }
                }
                BrowserAction::LoadAs { deck, track, mode } => {
                    if !self.hold_load_over(deck, track, mode.into()) {
                        self.load_from_library_as(deck, track, mode.into());
                        self.show_deck_after_load(deck);
                    }
                }
                BrowserAction::LoadSet { deck, set } => self.load_sample_set(deck, set),
                BrowserAction::LoadSnapshot { deck, path } => {
                    self.ask_box_snapshot_load(deck, path);
                }
                BrowserAction::ExportSet(set) => self.export_set(set),
                BrowserAction::ImportSet => self.import_set(),
                BrowserAction::FoldersChanged(folders) => self.set_music_folders(&folders),
                BrowserAction::Collection(action) => self.apply_collection_action(action),
                BrowserAction::FoldersScanned(folders) => self.folders_scanned(&folders),
                BrowserAction::LibraryXmlChanged(path) => self.settings.library_xml = path,
                BrowserAction::Preview(commands) => {
                    self.outbox
                        .extend(commands.into_iter().map(Command::Preview));
                }
                BrowserAction::SaveLoop(from) => self.save_loop_from(from),
                BrowserAction::ToggleCards => self.settings.toggle_cards(),
                BrowserAction::ToggleFavorites => {
                    self.settings.show_favorites = !self.settings.show_favorites;
                }
                BrowserAction::LoadMatch { deck, track, mode } => {
                    let how = mode.map_or(LoadAs::Primary, Into::into);
                    self.load_match(deck, track, how);
                    self.show_deck_after_load(deck);
                }
                BrowserAction::GuestDrive { name, guest } => self.switch_guest_drive(&name, guest),
                BrowserAction::GuestCollection { name, on } => {
                    self.switch_guest_collection(&name, on);
                }
                BrowserAction::EditInTrackEditor(track) => self.edit_in_track_editor(track),
                BrowserAction::EditDeckInTrackEditor(deck) => self.edit_deck_in_track_editor(deck),
                BrowserAction::AddDeckToPlaylist { deck, playlist } => {
                    if let Some(track) = self
                        .decks
                        .get(deck)
                        .and_then(crate::deck_view::DeckView::track_id)
                    {
                        self.browser.add_tracks_to_playlist(playlist, &[track]);
                    }
                }
                BrowserAction::OpenPerformanceSet(path) => self.ask_play_set(path),
                BrowserAction::DeletePerformanceSet(path) => self.ask_delete_set(path),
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
                    if !keep_grid {
                        self.browser.find_bar_one(track_id);
                    }
                }
                DeckEvent::DroppedAnalyzed(deck) => self.keep_dropped(deck),
                DeckEvent::ShowInBrowser(track) => self.browser.jump_to_track(track),
                DeckEvent::OverbridgeBox { deck, id } => {
                    let commands = self.dn2.choose(deck, Some(id));
                    self.outbox.extend(commands);
                }
                DeckEvent::OverbridgeSnapshotSave { deck, name } => {
                    self.save_box_snapshot(deck, &name);
                }
                DeckEvent::OverbridgeSnapshotLoad { deck, path } => {
                    self.ask_box_snapshot_load(deck, path);
                }
                DeckEvent::OverbridgeSnapshotDismiss(deck) => self.dn2.dismiss_snapshot_note(deck),
                DeckEvent::OverbridgeEditor(deck) => self.open_dn2_editor(deck),
                DeckEvent::OverbridgeSettings { deck, settings } => {
                    self.set_overbridge_settings(deck, settings);
                }
                DeckEvent::TapGrid {
                    deck,
                    tapped,
                    onsets,
                } => self.apply_tapped_grid(deck, &tapped, &onsets),
                DeckEvent::OpenDeck(deck) => self.hub_slide = Some(crate::hub::Slide::Deck(deck)),
                DeckEvent::TakeDeck(deck) => self.take_deck(deck),
                DeckEvent::OpenLibrary(deck) => self.open_library_for(deck),
                DeckEvent::LoadFrom { deck, from } => self.load_from_deck(deck, from),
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
                DeckEvent::Dvs { deck, setup } => self.apply_dvs_setup(deck, *setup),
                DeckEvent::DvsCalibrate { deck, action } => self.calibrate_dvs(deck, action),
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
        if edit == LayoutEdit::Palette(crate::waveform::WavePalette::Custom) {
            self.palette_editor.open = true;
        }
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
        if self.decks[deck].track_id().is_none() {
            return;
        }
        let taps = self.beat_taps[deck]
            .taps()
            .iter()
            .map(|&t| t as f32)
            .collect();
        self.decks[deck].tap_grid(Tapped {
            seed: seed as f32,
            taps,
        });
    }

    /// The grid of the track on `deck` from `tapped` and its onsets.
    fn apply_tapped_grid(
        &mut self,
        deck: usize,
        tapped: &Tapped,
        onsets: &[fades_analysis::Transient],
    ) {
        let Some(track_id) = self.decks[deck].track_id() else {
            return;
        };
        let state = self.engine_state().decks[deck];
        let (bpm, anchor_s) = fades_analysis::tap::tapped_grid(onsets, tapped.seed, &tapped.taps);
        let bpm = f64::from(bpm);
        if let Some(old) = self.decks[deck].grid(&state).and_then(Grid::to_map) {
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
        self.follow_input_readers(state);
        #[cfg(target_os = "ios")]
        self.watch_route(ctx);
        self.midi_clock.watch(
            (
                self.settings.midi_clock_send,
                self.settings.midi_clock_all_ports,
            ),
            &self.settings.midi_clock_outputs,
            crate::midi_clock::Offsets::of(&self.settings),
            &mut self.outbox,
        );
        // The four decks as the app counts them playing: a timecode deck
        // whose record stands still does not start the clock, nor does the
        // Track Editor's deck.
        self.midi_clock.follow_decks(
            (
                self.settings.midi_clock_send,
                self.playing.contains(&true),
                state.silent_start.count,
            ),
            std::time::Duration::from_secs(u64::from(self.settings.midi_clock_stop_after_s)),
            &mut self.outbox,
        );
        self.update_bends(state);
        self.update_key_resets();
        self.sync_status(state);
        self.update_automation(ctx, state);
        self.update_housekeeping(state);
        self.update_drives(ctx);
        let plays: [DeckPlay; DECKS] = std::array::from_fn(|d| self.deck_play(d));
        self.mixer.set_plays = self.set_takeover();
        for (d, (view, &tick)) in self.decks.iter_mut().zip(&state.ticks).enumerate() {
            view.tick = tick;
            view.standing.focused = d == self.focus.deck;
            view.standing.set_play = plays.get(d).copied().unwrap_or_default();
        }
        let features = &self.settings.features;
        self.fx
            .set_drum_machine(features.on(Feature::DrumMachine), &mut self.outbox);
        let coming: [bool; DECKS] = std::array::from_fn(|d| self.stems_coming(d));
        let always = self.stems_always();
        let master_dvs = state
            .sync
            .master
            .is_some_and(|m| m < DECKS && self.deck_type(m) == crate::status::DeckType::Timecode);
        for (d, (view, deck)) in self.decks.iter_mut().zip(&state.decks).enumerate() {
            view.master_dvs = master_dvs;
            view.show_stems = features.on(Feature::Stems);
            view.stems_coming = coming[d];
            view.stems_always = always;
            view.features.clone_from(features);
            view.deck_count = self.settings.deck_count;
            view.warnings = crate::deck_view::Warnings {
                end_s: self.settings.end_warning_s,
                section_bars: self.settings.section_warning_bars,
            };
            view.auto_cue_db = self.settings.auto_cue[d].then_some(self.settings.auto_cue_level_db);
            view.track_end_warning(deck);
        }
        self.browser.set_context(ctx);
        self.browser.take_in_files(ctx);
        let grids = self.browser.collect_analysis();
        self.browser.collect_stems();
        self.update_live_stems(ctx, state);
        self.browser.collect_retag();
        self.apply_analysed_grids(&grids, state);
        let cues = self.browser.collect_section_cues();
        self.apply_section_cues(&cues);
        self.update_automatic_cues();
        self.update_loaded_facts();
        self.tap.expire(self.epoch.elapsed().as_secs_f64());
    }

    pub(crate) fn apply_analysed_grids(&mut self, grids: &[AnalysedGrid], state: &EngineState) {
        let held = std::mem::take(&mut self.held_grids);
        let still = |g: &AnalysedGrid| {
            let row = self.browser.library_track(g.track);
            row.is_some_and(|r| r.grid_map == g.map)
        };
        let held: Vec<AnalysedGrid> = held.into_iter().filter(still).collect();
        for g in held.iter().chain(grids) {
            if self.would_jump(g, state) {
                self.held_grids.push(g.clone());
                continue;
            }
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
                // A stored map: a cue edit keeps it as it is instead of
                // building the grid again from its tempo and first beat.
                if g.map.is_some() {
                    self.view_mut(deck).set_grid_stored();
                }
            }
            // The stored map took the grid-marker cues in (as `write_grid`):
            // the decks drop them from their cues.
            let marked = Self::slots().any(|d| {
                self.view(d).track_id() == Some(g.track)
                    && self
                        .view(d)
                        .cues()
                        .is_some_and(|c| c.cues().any(|c| c.kind == fades_library::CuePoint::GRID))
            });
            if g.map.is_some()
                && marked
                && let Some(cues) = self.browser.library().and_then(|l| l.cues(g.track).ok())
            {
                self.give_cues(g.track, &cues);
            }
        }
    }

    /// Whether giving the decks `g`, which nobody asked for, would move the
    /// beats under a playing one: synced, it would jump. Such a grid waits
    /// until the deck stops.
    fn would_jump(&self, g: &AnalysedGrid, state: &EngineState) -> bool {
        let Some(map) = g.map.as_ref().filter(|_| g.unasked) else {
            return false;
        };
        Self::slots().any(|d| {
            let deck = &state.decks[d];
            let here = self.view(d).track_id() == Some(g.track) && deck.playing;
            here && self.view(d).grid(deck).is_some_and(|old| {
                let Some(old) = old.to_map() else {
                    return false;
                };
                let moved = map.beat_at(deck.position_s) - old.beat_at(deck.position_s);
                (moved - moved.round()).abs() > BEAT_MOVES
            })
        })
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
            self.keep_dropped(deck);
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
            .inspect_err(|e| {
                log::warn!("cannot store grid: {e}");
                crate::toast::error(crate::i18n::tr("The beatgrid could not be saved."));
            })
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
            // A guest's hotcues follow in memory and are never stored
            // (a dropped file's stay for the session).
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
            {
                self.save_cues(deck);
            }
        }
    }

    pub(crate) fn save_cues(&mut self, deck: usize) {
        let view = self.view(deck);
        let (Some(track_id), Some(cues)) = (view.track_id(), view.cues()) else {
            self.keep_dropped(deck);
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
                .inspect_err(|e| {
                    log::warn!("cannot store cue points: {e}");
                    crate::toast::error(crate::i18n::tr("The cue points could not be saved."));
                })
                .is_ok()
        });
        self.browser.refresh_track(track_id);
        stored
    }
}

#[cfg(test)]
mod tests {
    use super::in_use;

    #[test]
    fn a_deck_is_in_use_while_it_plays_with_its_fader_up() {
        assert!(in_use(true, 1.0));
        assert!(in_use(true, 0.05), "barely open still sounds");
        assert!(!in_use(true, 0.0));
        assert!(!in_use(true, 0.004), "a fader that rests above zero");
        assert!(!in_use(false, 1.0));
    }
}
