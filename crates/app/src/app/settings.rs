use eframe::egui;
use fades_engine::loop_recorder::{Command as LoopRecorderCommand, Source};
use fades_engine::{
    Command, DECKS, DeckCommand, Engine, FX_UNITS, KeylockEngine, KeylockRange, MixerCommand,
    SLOTS, SyncCommand,
};

use crate::audio_watch::{Done, Origin, Started};
use crate::deck_view::{
    DeckView, ZoomKind, big_view_deck, by_row, row_lead, split_all, with_own_lanes,
};
#[cfg(target_os = "macos")]
use crate::menu;
use crate::prefs::Settings;
use crate::status::DeckType;
use crate::{App, theme};

impl App {
    /// Applies the decks' − / + clicks to the shared zooms (deck close-up,
    /// strips above the decks), then shows both on every deck. True when a
    /// click changed one, so the next frame draws it.
    pub(crate) fn share_zooms(&mut self) -> bool {
        let mut changed = false;
        for deck in &mut self.decks {
            if let Some((kind, factor)) = deck.take_zoom_click() {
                let zoom = match kind {
                    ZoomKind::Deck => &mut self.settings.wave_zoom_s,
                    ZoomKind::Strip => &mut self.settings.strip_zoom_s,
                };
                *zoom = crate::deck_view::zoom_step(*zoom, factor);
                changed = true;
            }
        }
        for deck in &mut self.decks {
            deck.set_zoom(self.settings.wave_zoom_s);
            deck.set_strip_zoom(self.settings.strip_zoom_s);
        }
        changed
    }

    /// Every deck's close-up and strip, a − / + step out or in (the
    /// Waveform Zoom action); `share_zooms` shows it on the decks.
    pub(crate) fn zoom_waveforms(&mut self, zoom_in: bool) {
        let factor = crate::deck_view::zoom_factor(zoom_in);
        let s = &mut self.settings;
        s.wave_zoom_s = crate::deck_view::zoom_step(s.wave_zoom_s, factor);
        s.strip_zoom_s = crate::deck_view::zoom_step(s.strip_zoom_s, factor);
    }

    /// The Big View position action: each row's big view in the deck or
    /// above the decks (in the strip last picked), as a click on the deck
    /// of the row whose big view the row shows. The sizes stay.
    pub(crate) fn toggle_big_view_position(&mut self) {
        for deck in self.row_big_view_decks() {
            self.decks[deck].toggle_big_view_position();
        }
        self.share_deck_layout();
    }

    /// The stem lanes action: a click on "Stem lanes when available" on
    /// each row's deck that shows the row's big view.
    pub(crate) fn toggle_stem_lanes(&mut self) {
        for deck in self.row_big_view_decks() {
            self.decks[deck].toggle_stem_lanes();
        }
        self.share_deck_layout();
    }

    /// The interleave action: a click on its entry on each row's deck that
    /// shows the row's big view.
    pub(crate) fn toggle_interleaved(&mut self) {
        for deck in self.row_big_view_decks() {
            self.decks[deck].toggle_interleaved();
        }
        self.share_deck_layout();
    }

    /// For each row of decks (A/B, C/D), the deck whose big view the row
    /// shows: the first of the two that has one.
    fn row_big_view_decks(&self) -> Vec<usize> {
        let sizes = self.decks.each_ref().map(DeckView::size);
        (0..DECKS)
            .step_by(2)
            .map(|lead| lead + big_view_deck(&sizes[lead..lead + 2]))
            .collect()
    }

    /// Cmd+F (Ctrl+F off macOS): the library's search box takes the
    /// keyboard, the compact hub's library opening for it. Not under an open
    /// dialog or menu, nor in learn mode.
    pub(crate) fn find_key(&mut self, ctx: &egui::Context, learning: bool) {
        // Exactly: Ctrl+Cmd+F is full screen.
        let find = |e: &egui::Event| {
            matches!(e, egui::Event::Key { key: egui::Key::F, pressed: true, modifiers, .. }
                if modifiers.matches_exact(egui::Modifiers::COMMAND))
        };
        let pressed = ctx.input_mut(|i| {
            let events = i.events.len();
            i.events.retain(|e| !find(e));
            i.events.len() < events
        });
        if !pressed || learning || crate::escape::popup_open(ctx) {
            return;
        }
        if self.compact_hub() && !self.library_open() {
            self.toggle_library();
        }
        self.browser.find();
    }

    fn sync_browser_settings(&mut self) {
        let matching = &mut self.browser.suggestions.matching.settings;
        matching.take_rules(&self.settings.matching);
        if self.settings.matching != *matching {
            self.settings
                .matching
                .clone_from(&self.browser.suggestions.matching.settings);
        }
        if self.settings.favorites != self.browser.favorites {
            self.settings.favorites.clone_from(&self.browser.favorites);
        }
        if self.settings.browser_left_width.to_bits() != self.browser.kept_left_width().to_bits() {
            self.settings.browser_left_width = self.browser.kept_left_width();
        }
        if self.settings.browser_sources_hidden != self.browser.kept_sources_hidden() {
            self.settings.browser_sources_hidden = self.browser.kept_sources_hidden();
        }
        if self.settings.browser_columns != self.browser.columns {
            self.settings
                .browser_columns
                .clone_from(&self.browser.columns);
        }
        self.browser.panes.favorites = self.settings.show_favorites;
        if let Some(order) = self.browser.take_moved_tree_order() {
            self.settings.tree_order = order;
        }
        self.browser.set_tree_order(&self.settings.tree_order);
        self.browser.set_hidden_nodes(&self.settings.hidden_nodes());
        self.browser.features.clone_from(&self.settings.features);
        self.browser.panes.preview_player = self.settings.show_preview_player;
        self.browser.row_height = self.settings.row_height;
        self.browser.inplace_edit = self.settings.list_inplace_edit;
        self.browser.lately.window = self.settings.played_window;
        self.browser.retag.settings.clone_from(&self.settings.retag);
        self.browser.set_tag_writing(
            self.settings.tags_serialization == 2,
            fades_formats::nml::KeyNotation::from_value(self.settings.key_notation_exported),
        );
    }

    /// The FX units' state the settings keep, as the User last set it: each
    /// change (a unit's right-click panel, a mapped control) is saved with
    /// the settings in the same frame.
    pub(crate) fn sync_fx_settings(&mut self) {
        self.settings.fx_panel_mode = self.fx.modes();
        self.settings.fx_pattern_kits = self.fx.kit_ids();
        if self.settings.fx_snapshots != self.fx.snapshots {
            self.settings.fx_snapshots.clone_from(&self.fx.snapshots);
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn preferences(&mut self, ctx: &egui::Context) {
        // Over the Digitone II's editor, Cmd+, opens the editor's settings.
        if !crate::dn2::editor_rules::has_keys(ctx)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma))
        {
            self.prefs.toggle();
        }
        self.settings.deck_tempo_ranges = std::array::from_fn(|d| self.decks[d].tempo_range());
        self.share_deck_layout();
        self.settings.beat_jump_pages = std::array::from_fn(|d| self.pad_pages[d].beat_jump);
        self.settings.pad_modes = std::array::from_fn(|d| self.decks[d].pad_mode.kept());
        self.settings.xfader_curve = self.mixer.curve();
        self.sync_fx_settings();
        self.sync_browser_settings();
        let before = self.settings.clone();
        #[cfg(target_os = "macos")]
        let mut reset = false;
        #[cfg(target_os = "macos")]
        let mut history = None;
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.menu {
            for command in menu.commands() {
                match command {
                    menu::MenuCommand::About => self.about.open = true,
                    menu::MenuCommand::Preferences => self.prefs.toggle(),
                    menu::MenuCommand::Undo => history = Some(crate::undo::Direction::Undo),
                    menu::MenuCommand::Redo => history = Some(crate::undo::Direction::Redo),
                    menu::MenuCommand::ImportNml => self.browser.import_nml(),
                    menu::MenuCommand::ImportLibraryXml => self.browser.import_library_xml(),
                    menu::MenuCommand::ImportCollection => self.browser.import_collection(),
                    menu::MenuCommand::ExportCollection => self.browser.export_collection(),
                    menu::MenuCommand::ToggleFx => self.settings.show_fx = !self.settings.show_fx,
                    menu::MenuCommand::Decks(count) => self.settings.deck_count = count,
                    menu::MenuCommand::ReportProblem => Self::report_problem(),
                    menu::MenuCommand::ShowLogFile => Self::show_log_file(),
                    menu::MenuCommand::ResetSettings => reset = true,
                    menu::MenuCommand::ToggleFullScreen => self.full_screen.switch("the menu"),
                }
            }
            menu.sync(
                self.settings.show_fx,
                self.settings.deck_count,
                self.undo.undo_label(),
                self.undo.redo_label(),
            );
        }
        // Asked after the menu is let go: the question borrows the app.
        #[cfg(target_os = "macos")]
        if reset {
            self.ask_reset();
        }
        #[cfg(target_os = "macos")]
        match history {
            Some(crate::undo::Direction::Undo) => self.undo(),
            Some(crate::undo::Direction::Redo) => self.redo(),
            None => {}
        }
        let mut restart = false;
        if self.browser.take_tagging_prefs() {
            self.prefs.open_section(ctx, crate::prefs::Section::Tagging);
        }
        // Drawn anew by the hub each frame it shows the column.
        self.prefs.beside = self.hub_column_left.take();
        self.prefs.input_pairs_open = false;
        if self.prefs.open {
            self.prefs.deck_setup = self.deck_setup();
        }
        if self.prefs.open
            && let Some(controls) = &mut self.controls
        {
            let info = self.engine.as_ref().ok().map(|e| e.info().clone());
            if let Ok(engine) = &mut self.engine {
                let stats = engine.controller().stats();
                self.prefs.output_latency = stats.output_latency;
                self.prefs.meters.set_audio_load(Some(stats.load_permille));
            } else {
                self.prefs.meters.set_audio_load(None);
            }
            self.prefs.trash = self.browser.trash_held();
            if self.prefs.shows(crate::prefs::Section::Dvs) {
                self.prefs.dvs = std::array::from_fn(|d| self.timecode.deck_monitor(d));
            }
            let args = (
                ctx,
                &mut self.settings,
                info.as_ref(),
                controls,
                &mut self.fx.kits,
            );
            let changes = if cfg!(target_os = "ios") || args.1.compact_hub {
                let changes = self.prefs.screen(args.0, args.1, args.2, args.3, args.4);
                if self.back_requested(ctx, false) {
                    self.prefs.open = false;
                }
                changes
            } else {
                self.prefs.window(args.0, args.1, args.2, args.3, args.4)
            };
            restart = changes.restart_audio;
            self.apply_deck_types(changes.deck_types);
            // The loop recorder switched off is no source to capture from.
            self.validate_capture_sources();
            if let Some(i) = changes.load_layout {
                self.switch_layout(i);
            }
            match changes.global {
                Some(crate::prefs::Global::About) => self.about.open = true,
                Some(crate::prefs::Global::ShowLogFile) => Self::show_log_file(),
                Some(crate::prefs::Global::ShowDvsLogFolder) => self.show_dvs_log_folder(),
                Some(crate::prefs::Global::ResetSettings) => self.ask_reset(),
                Some(crate::prefs::Global::RunSetup) => self.open_setup(crate::setup::Who::Again),
                Some(crate::prefs::Global::AskAddon(place)) => self.addon_switched_on(place),
                Some(crate::prefs::Global::MusicFolder) => self.change_music_folder(),
                Some(crate::prefs::Global::Move(action)) => self.move_pressed(action),
                Some(crate::prefs::Global::ClearStemCache) => {
                    crate::realtime_stems::clear_cache_later();
                }
                Some(crate::prefs::Global::EmptyTrash) => self.browser.ask_empty_trash(),
                Some(crate::prefs::Global::KeepDeletedFor(keep)) => {
                    self.browser.keep_deleted_for(keep);
                }
                None => {}
            }
            self.apply_kit_edits();
        }
        self.apply_wifi_things();
        self.apply_fades_sync();
        let s = self.settings.clone();
        if (s.music_use_xml, &s.music_xml) != (before.music_use_xml, &before.music_xml) {
            self.browser.set_music_source(crate::browser::music_source(
                s.music_use_xml,
                s.music_xml.clone(),
            ));
        }
        if (s.xfader_curve - before.xfader_curve).abs() > f32::EPSILON {
            self.mixer.set_curve(s.xfader_curve, &mut self.outbox);
        }
        self.mixer
            .set_mixer_fx_slots(s.mixer_fx_slots, &mut self.outbox);
        for u in 0..FX_UNITS {
            self.fx.set_routing(u, s.fx_routing[u], &mut self.outbox);
        }
        if s.browser_columns != before.browser_columns {
            self.browser.set_columns(&s.browser_columns);
        }
        if s.fx_selection != before.fx_selection {
            self.fx.selection.clone_from(&s.fx_selection);
        }
        self.fx.restore = s.fx_restore_params;
        self.apply_deck_views(&before, &s);
        if s.jog_turntable != before.jog_turntable {
            for jog in &mut self.jog {
                jog.turntable = s.jog_turntable;
            }
        }
        if deck_settings_changed(&before, &s) {
            self.send_deck_settings();
        }
        if (s.loop_recorder_decay - before.loop_recorder_decay).abs() > f32::EPSILON
            || (s.loop_recorder_latency_ms - before.loop_recorder_latency_ms).abs() > f32::EPSILON
        {
            self.send_loop_recorder_settings();
        }
        if s.input_routing != before.input_routing {
            self.send_inputs();
        }
        if sample_settings_changed(&before, &s) {
            self.send_sample_settings();
        }
        if mixer_settings_changed(&before, &s) {
            self.send_mixer_settings();
        }
        if midi_clock_changed(&before, &s) {
            self.apply_midi_clock(false);
        }
        if s.collections != before.collections {
            self.browser.set_collections(s.collections.clone());
        }
        let listed: Vec<&str> = s.fades_sync.devices.iter().map(|d| d.id.as_str()).collect();
        self.browser.set_sync_devices(&listed);
        if s.folder_scans != before.folder_scans {
            self.browser.set_folder_scans(s.folder_scans.clone());
        }
        if s.recording_gain.to_bits() != before.recording_gain.to_bits() {
            self.recorder.set_gain(s.recording_gain);
        }
        if s.show_tooltips != before.show_tooltips {
            theme::set_tooltips(ctx, s.show_tooltips);
        }
        if (s.wave_zoom_s - before.wave_zoom_s).abs() > f64::EPSILON {
            for deck in &mut self.decks {
                deck.set_zoom(s.wave_zoom_s);
            }
        }
        if restart {
            self.change_audio();
        }
        let s = self.with_real_deck_sizes(s);
        if self.persist && s != self.saved_settings() {
            if let Err(e) = s.save() {
                crate::toast::error(format!("Cannot save the settings: {e}"));
            }
            self.last_saved = Some(s);
        }
    }

    fn apply_kit_edits(&mut self) {
        if let Some(track) = self.prefs.preview.take() {
            self.outbox.extend(
                [
                    DeckCommand::Load(std::sync::Arc::new(track)),
                    DeckCommand::Play,
                ]
                .map(Command::Preview),
            );
        }
        for (file, what) in std::mem::take(&mut self.prefs.kits_to_trash) {
            self.browser.trash_of_kit(file, what);
        }
        self.fx.refresh_kits(&mut self.outbox);
    }

    fn saved_settings(&self) -> Settings {
        self.last_saved.clone().unwrap_or_else(Settings::load)
    }

    /// On the iPad: reads the audio route now and then; a plugged or
    /// unplugged interface moves the audio to it (the inputs are opened
    /// with the channel count the route had when they opened). Switching
    /// the session between play only and play and record (`set_inputs`)
    /// changes the route too, and so reopens the audio here.
    #[cfg(target_os = "ios")]
    pub(crate) fn watch_route(&mut self, ctx: &eframe::egui::Context) {
        ctx.request_repaint_after(crate::route_watch::CHECK);
        // Let go of, the session has no route of its own: the one it gets
        // with the next stream is the starting point.
        if self.engine.as_ref().is_ok_and(Engine::resting) {
            self.route_watch.forget();
            return;
        }
        if self.audio_device.worker.busy() || !self.route_watch.due() {
            return;
        }
        let now = crate::ios_audio::route();
        if !self.route_watch.changed(&now) {
            return;
        }
        log::info!("audio route changed: {now}");
        crate::ios_audio::prefer_usb_input();
        self.change_audio();
    }

    /// Every frame: takes what the audio device's worker brought back, and
    /// while the audio is lost asks it, every `AUDIO_CHECK`, whether the
    /// device is back. Nothing here waits on the device: every call that can
    /// goes to the worker, and the audio shows as lost until it answers.
    pub(crate) fn watch_audio(&mut self, ctx: &eframe::egui::Context) {
        self.follow_audio_gap();
        self.poll_audio_device();
        if let Ok(engine) = &mut self.engine {
            engine.watch_callbacks(std::time::Instant::now());
        }
        self.send_kept_later();
        self.run_waiting_audio();
        if self.audio_device.worker.busy() {
            ctx.request_repaint_after(AUDIO_POLL);
        }
        let waiting = match &self.engine {
            Ok(engine) => engine.lost(),
            Err(_) => self.audio_missing,
        };
        if !waiting {
            self.watch_low_rate(ctx);
            return;
        }
        ctx.request_repaint_after(AUDIO_CHECK);
        if !self.audio_device.check_due(AUDIO_CHECK) {
            return;
        }
        self.audio_device.checked = std::time::Instant::now();
        let wanted = self.settings.audio_config().device;
        let list = self.audio_device.list;
        self.audio_device
            .worker
            .submit("listing the audio devices", move || {
                Done::Present(fades_engine::device_present(wanted.as_deref(), &list()))
            });
    }

    /// The decks play on when the audio comes back, unless it was gone for
    /// too long (`audio_watch::gap`): then they are paused where they stood.
    fn follow_audio_gap(&mut self) {
        let gone = self.engine.as_ref().map_or(true, Engine::gone);
        if !self.audio_device.gap.follow(self.idle.now(), gone) {
            return;
        }
        log::info!("no audio for too long: what played is paused");
        let state = self.engine_state();
        let decks = state.decks.iter().enumerate().filter(|(_, d)| d.playing);
        self.outbox
            .extend(decks.map(|(d, _)| Command::Deck(d, DeckCommand::Pause)));
        if state.preview.playing {
            self.outbox.push(Command::Preview(DeckCommand::Pause));
        }
        let kept = &mut self.audio_device.kept;
        kept.later
            .retain(|c| !matches!(c, Command::Deck(_, DeckCommand::Play)));
        if let Some(states) = &mut kept.states {
            *states = states.map(|d| fades_engine::DeckState {
                playing: false,
                ..d
            });
        }
    }

    /// While the output is converted for a device in a call, looks whether
    /// the call is over: nothing tells. The stream then opens again.
    fn watch_low_rate(&mut self, ctx: &eframe::egui::Context) {
        let low = |e: &Engine| e.info().low_rate.is_some() && !e.resting();
        if !self.engine.as_ref().is_ok_and(low) {
            return;
        }
        ctx.request_repaint_after(AUDIO_CHECK);
        if !self.audio_device.check_due(AUDIO_CHECK) {
            return;
        }
        self.audio_device.checked = std::time::Instant::now();
        let wanted = self.settings.audio_config().device;
        self.audio_device
            .worker
            .submit("reading the audio device's rate", move || {
                Done::Present(fades_engine::full_rate_again(wanted.as_deref()))
            });
    }

    /// A few frames after the decks were handed to the new engine: what had
    /// to wait for the load to settle.
    fn send_kept_later(&mut self) {
        self.give_own_tempo_start_back();
        let kept = &mut self.audio_device.kept;
        if kept.later.is_empty() {
            return;
        }
        kept.wait_frames = kept.wait_frames.saturating_sub(1);
        if kept.wait_frames == 0 {
            self.outbox.append(&mut kept.later);
        }
    }

    /// "Start at own tempo" as it is set, once the decks that played on run.
    fn give_own_tempo_start_back(&mut self) {
        let waits = self.audio_device.kept.own_tempo_waits;
        if waits == 0 {
            return;
        }
        let run = self.engine.as_ref().is_ok_and(|e| !e.gone())
            && self.engine_state().decks.iter().any(|d| d.playing);
        let left = if run { 0 } else { waits - 1 };
        self.audio_device.kept.own_tempo_waits = left;
        if left == 0 {
            self.outbox
                .push(Command::Sync(SyncCommand::SetOwnTempoStart(
                    self.settings.own_tempo_start,
                )));
        }
    }

    /// Takes what the audio device's worker brought back, or that its call
    /// failed without an answer.
    pub(crate) fn poll_audio_device(&mut self) {
        if let Some(done) = self.audio_device.worker.poll() {
            self.audio_answer(done);
        }
        if self.audio_device.worker.take_failure() {
            self.audio_call_failed();
        }
    }

    /// A call to the device ended in a panic: what it was opening is gone,
    /// so the audio counts as lost and is tried again at the next check.
    fn audio_call_failed(&mut self) {
        self.audio_device.failures = self.audio_device.failures.saturating_add(1);
        match &mut self.engine {
            Ok(engine) => engine.call_failed(),
            Err(trouble) => {
                self.audio_missing = true;
                if trouble == RESTARTING {
                    *trouble = crate::i18n::tr("The audio device failed. See the log.").into();
                }
            }
        }
    }

    pub(crate) fn audio_answer(&mut self, done: Done) {
        match done {
            // The device is there: reopen the stream (or start again).
            Done::Present(true) => self.reopen_audio(Origin::Watch),
            // After a close nothing follows: what needs the device asks for
            // the reopen (`follow_audio_use`).
            Done::Present(false) | Done::Closed => {}
            Done::Reopened(result) => self.audio_reopened(*result),
            Done::Started(started) => self.finish_restart(*started),
            Done::Inputs(done) => self.inputs_done(*done),
        }
    }

    /// Opens the stream again on the worker; a start that failed starts again.
    pub(crate) fn reopen_audio(&mut self, origin: Origin) {
        let config = self.settings.audio_config();
        let Ok(engine) = &mut self.engine else {
            self.restart_audio(origin);
            return;
        };
        if self.audio_device.worker.busy() {
            return;
        }
        match engine.begin_reopen(&config) {
            Ok(None) => {}
            Ok(Some(job)) => {
                self.audio_device.origin = origin;
                let sent =
                    self.audio_device
                        .worker
                        .submit("reopening the audio stream", move || {
                            #[cfg(target_os = "ios")]
                            crate::ios_audio::activate();
                            Done::Reopened(Box::new(job.run()))
                        });
                if !sent {
                    log::error!("cannot hand the reopen to the audio device's thread");
                }
            }
            Err(e) => self.reopen_failed(&e, origin),
        }
    }

    fn audio_reopened(&mut self, result: Result<fades_engine::Reopened, fades_engine::Error>) {
        let origin = self.audio_device.origin;
        let Ok(engine) = &mut self.engine else {
            return;
        };
        match engine.finish_reopen(result) {
            Ok(()) => self.audio_device.failures = 0,
            Err(e) => self.reopen_failed(&e, origin),
        }
    }

    fn reopen_failed(&mut self, e: &fades_engine::Error, origin: Origin) {
        match origin {
            // Most likely still waking up: tried again at the next check,
            // without unloading the decks.
            Origin::Watch | Origin::Rest if !e.needs_restart() => {
                log::warn!("audio device back, cannot reopen it yet: {e}");
                self.audio_device.failures = self.audio_device.failures.saturating_add(1);
            }
            Origin::Watch | Origin::Rest => {
                log::warn!("audio device back, restarting the audio: {e}");
                self.restart_audio(origin);
            }
            // The engine is only given up (and its decks handed to a new
            // one) when no reopen can do; a device that is still changing
            // is looked at again later, with a longer wait each time.
            Origin::Change if !e.needs_restart() => {
                log::warn!("cannot move the audio to the new device yet: {e}");
                self.audio_device.failures = self.audio_device.failures.saturating_add(1);
            }
            Origin::Change => {
                log::warn!("cannot move the audio to the new device: {e}");
                self.restart_audio(origin);
            }
        }
    }

    /// What was asked while a call was out, now that the worker is free.
    fn run_waiting_audio(&mut self) {
        if self.audio_device.worker.busy() {
            return;
        }
        if let Some(origin) = self.audio_device.restart_waits.take() {
            self.restart_audio(origin);
        } else if std::mem::take(&mut self.audio_device.change_waits) {
            self.change_audio();
        }
    }

    pub(crate) fn change_audio(&mut self) {
        let config = self.settings.audio_config();
        if let Ok(engine) = &self.engine
            && config
                .sample_rate
                .is_none_or(|r| r == engine.info().sample_rate)
        {
            if self.audio_device.worker.busy() {
                self.audio_device.change_waits = true;
            } else if !engine.resting() {
                // Let go of, the next stream opens on the device as it is
                // then.
                self.reopen_audio(Origin::Change);
            }
            return;
        }
        self.restart_audio(Origin::Change);
    }

    /// Starts the audio again on the worker, which also lets go of the old
    /// engine. The audio is "restarting" (lost) until it answers.
    pub(crate) fn restart_audio(&mut self, origin: Origin) {
        if self.audio_device.worker.busy() {
            self.audio_device.restart_waits = Some(origin);
            return;
        }
        // A recording whose writing already failed is not started again.
        self.audio_device.kept.record_again |= self.recorder.recording() && !self.recorder.ended();
        self.finish_recording();
        self.live_key.forget();
        self.timecode.forget();
        self.keep_deck_states();
        // Tried again by itself: what is wrong stays in view meanwhile.
        let meanwhile = match &self.engine {
            Err(trouble) if origin != Origin::Change => trouble.clone(),
            _ => RESTARTING.into(),
        };
        let old = std::mem::replace(&mut self.engine, Err(meanwhile));
        let config = fades_engine::Config {
            inputs: self.audio_device.inputs_wanted,
            ..self.settings.audio_config()
        };
        let start = self.audio_device.start;
        self.audio_device.origin = origin;
        let with = config.clone();
        let sent = self
            .audio_device
            .worker
            .submit("restarting the audio", move || {
                drop(old);
                #[cfg(target_os = "ios")]
                crate::ios_audio::activate();
                Done::Started(Box::new(start(&with)))
            });
        if !sent {
            log::error!("cannot hand the restart to the audio device's thread");
            self.finish_restart(start(&config));
        }
    }

    /// Remembers what the decks hold on the engine about to be given up, for
    /// the next one. An engine that is already gone has nothing newer: what
    /// was kept before stays.
    fn keep_deck_states(&mut self) {
        let Ok(engine) = &mut self.engine else {
            return;
        };
        // What was pressed while the stream was opening counts too.
        engine.serve_while_lost();
        let state = engine.controller().state();
        self.audio_device.kept.states = Some(state.decks);
        self.audio_device.kept.sync = state.sync;
    }

    /// The rest of a restart, once the new engine (or its failure) is there.
    fn finish_restart(&mut self, started: Started) {
        (self.engine, self.audio_missing) = started;
        // The device is there: a start that failed is tried again too.
        if self.audio_device.origin != Origin::Change {
            self.audio_missing |= self.engine.is_err();
        }
        if self.engine.is_err() {
            // No engine to give the decks to: they stay as they are, with
            // what they held (`kept`), for the engine that comes.
            self.audio_device.failures = self.audio_device.failures.saturating_add(1);
            return;
        }
        self.audio_device.failures = 0;
        let old = std::mem::replace(&mut self.decks, std::array::from_fn(DeckView::new));
        for deck in &mut self.decks {
            deck.set_zoom(self.settings.wave_zoom_s);
        }
        for (deck, &range) in self.decks.iter_mut().zip(&self.settings.deck_tempo_ranges) {
            deck.set_tempo_range(range);
        }
        self.restore_deck_layouts();
        self.watch = std::array::from_fn(|_| None);
        self.bend_base = [None; DECKS];
        self.bend_held = [None; DECKS];
        self.external_sent = None;
        self.pad_fx = Default::default();
        self.outbox = self.mixer.all_commands();
        self.outbox.extend(self.fx.all_commands());
        self.send_deck_settings();
        self.send_mixer_settings();
        self.apply_midi_clock(true);
        self.send_inputs();
        self.send_loop_recorder_settings();
        self.hand_decks_over(old);
        if std::mem::take(&mut self.audio_device.kept.record_again) {
            self.toggle_recording();
            if self.recorder.recording() {
                crate::toast::info(crate::i18n::tr(
                    "The audio restarted: the recording goes on in a new file.",
                ));
            }
        }
    }

    /// Loads the tracks the old decks held on the new engine, each where it
    /// was; those that played go on. What cannot be handed over stays
    /// unloaded, said in a toast.
    fn hand_decks_over(&mut self, mut old: [DeckView; DECKS]) {
        let (Some(states), rate) = (self.audio_device.kept.states.take(), self.output_rate())
        else {
            return;
        };
        let mut lost = 0;
        let mut playing = Vec::new();
        for (d, (old, state)) in old.iter_mut().zip(&states).enumerate() {
            if !old.has_track() && !old.is_busy() {
                continue;
            }
            match old.keep(state) {
                Some(kept) => {
                    // A track still decoding loads again from its start: only
                    // the press that asked for the device starts it there.
                    let whole = kept.whole();
                    if state.playing && (whole || self.audio_device.origin == Origin::Rest) {
                        playing.push(d);
                    }
                    let later = &mut self.audio_device.kept.later;
                    self.decks[d].adopt(kept, rate, &mut self.outbox, later);
                }
                None => lost += 1,
            }
        }
        let kept = &mut self.audio_device.kept;
        // A start the person asked for is a start like any other.
        if !playing.is_empty() && self.audio_device.origin != Origin::Rest {
            kept.later
                .push(Command::Sync(SyncCommand::SetOwnTempoStart(false)));
            kept.own_tempo_waits = OWN_TEMPO_FRAMES;
        }
        kept.later.extend(crate::audio_watch::gap::resume_commands(
            &kept.sync, &playing,
        ));
        kept.wait_frames = 3;
        if lost > 0 {
            crate::toast::warning(crate::i18n::tr(
                "A deck could not keep its track while the audio restarted.",
            ));
        }
    }

    pub(crate) fn apply_midi_clock(&mut self, fresh: bool) {
        let s = &self.settings;
        self.midi_clock.configure(
            (s.midi_clock_send, s.midi_clock_all_ports),
            &s.midi_clock_outputs,
            crate::midi_clock::Offsets::of(s),
            fresh,
            &mut self.outbox,
        );
    }

    pub(crate) fn send_mixer_settings(&mut self) {
        self.mixer.four_band = self.settings.eq_model == fades_engine::EqModel::FourBand;
        let headroom_db = self.settings.headroom_db();
        let external = self.settings.external_mixer;
        self.mixer.set_lock(external.lock(), &mut self.outbox);
        self.outbox.push(Command::Outputs(external.outputs()));
        if self.external_sent != Some(external.on) {
            self.external_sent = Some(external.on);
            let source = if external.on {
                Source::Ext
            } else {
                Source::Main
            };
            self.outbox
                .push(Command::LoopRecorder(LoopRecorderCommand::Source(source)));
        }
        let s = &self.settings;
        self.outbox.extend(
            [
                MixerCommand::FilterModel(s.filter_model),
                MixerCommand::FilterResonance(s.filter_resonance),
                MixerCommand::MasterMono(s.master_mono),
                MixerCommand::MonitorMono(s.monitor_mono),
                MixerCommand::Headroom(headroom_db),
                MixerCommand::EqModel(s.eq_model),
                MixerCommand::LimiterModel(s.limiter_model),
            ]
            .map(Command::Mixer),
        );
    }

    pub(crate) fn apply_deck_types(&mut self, picked: [Option<DeckType>; DECKS]) {
        if picked.iter().all(Option::is_none) {
            return;
        }
        let state = self.engine_state();
        for (d, deck_type) in picked.into_iter().enumerate() {
            if let Some(deck_type) = deck_type {
                self.set_deck_type(d, deck_type, &state);
            }
        }
        self.settings.status = self.current_status(&state);
    }

    /// Every deck takes the size and parts the settings keep for its row
    /// (its row's first deck's, for settings saved with one per deck).
    pub(crate) fn restore_deck_layouts(&mut self) {
        // A deck's own lanes switch is kept in a row with an Overbridge
        // deck (one that comes back later takes its own then: `live`).
        let own = self.settings.deck_parts;
        let parts = by_row(own);
        let boxed = |d: usize| self.decks[d].plays_a_box();
        let rows = (
            by_row(self.settings.deck_sizes),
            std::array::from_fn(|d| {
                let lead = row_lead(d);
                if boxed(lead) || boxed(lead + 1) {
                    with_own_lanes(parts[d], own[d])
                } else {
                    parts[d]
                }
            }),
        );
        // The sizes alone and the position in the parts (settings saved
        // with it in the sizes read the picture they showed). Each row
        // keeps its own big view (the User, 2026-12-23): settings saved
        // with one for the four decks read as the same for both rows.
        (self.settings.deck_sizes, self.settings.deck_parts) = split_all(rows);
        for (d, deck) in self.decks.iter_mut().enumerate() {
            deck.set_layout(self.settings.deck_sizes[d], self.settings.deck_parts[d]);
        }
    }

    /// The two decks of a row share one layout, big view included (each
    /// row its own, the User, 2026-12-23): a deck whose size or parts
    /// changed (a click on it) sets them for its row, in the settings and
    /// on the decks. A size changes no position.
    pub(crate) fn share_deck_layout(&mut self) {
        let stored = (self.settings.deck_sizes, self.settings.deck_parts);
        let layouts: [_; DECKS] =
            std::array::from_fn(|d| (self.decks[d].size(), self.decks[d].parts()));
        let changed = (0..DECKS).filter(|&d| layouts[d] != (stored.0[d], stored.1[d]));
        let mut rows_done = Vec::new();
        for d in changed {
            // A row's change once: its first deck's when both changed.
            let lead = row_lead(d);
            if rows_done.contains(&lead) {
                continue;
            }
            rows_done.push(lead);
            let layout = layouts[d];
            // A row with an Overbridge deck: each deck keeps its own lanes
            // switch (the User, 2026-12-23).
            let own_lanes = self.decks[lead].plays_a_box() || self.decks[lead + 1].plays_a_box();
            for deck in [lead, lead + 1] {
                self.settings.deck_sizes[deck] = layout.0;
                self.settings.deck_parts[deck] = if own_lanes && deck != d {
                    with_own_lanes(layout.1, layouts[deck].1)
                } else {
                    layout.1
                };
            }
        }
        if rows_done.is_empty() {
            return;
        }
        for (d, deck) in self.decks.iter_mut().enumerate() {
            let shared = (self.settings.deck_sizes[d], self.settings.deck_parts[d]);
            if layouts[d] != shared {
                deck.set_layout(shared.0, shared.1);
            }
        }
    }

    fn apply_deck_views(&mut self, before: &Settings, s: &Settings) {
        if s.deck_sizes != before.deck_sizes || s.deck_parts != before.deck_parts {
            for (d, deck) in self.decks.iter_mut().enumerate() {
                deck.set_layout(s.deck_sizes[d], s.deck_parts[d]);
            }
        }
        if (s.tempo_range - before.tempo_range).abs() > f32::EPSILON {
            for deck in &mut self.decks {
                deck.set_tempo_range(s.tempo_range);
            }
        }
    }

    /// The keylock engine in force on every deck: the person's choice, else
    /// the test's pick, else Light. Sent again whenever it changes.
    pub(crate) fn send_keylock(&mut self) {
        let tested = self.device_test.tested.as_ref().map(|(_, l)| l);
        let effective = crate::device_test::apply::effective(&self.settings, tested);
        let quality = crate::device_test::apply::built(
            fades_capability::effective_keylock(effective),
            fades_engine::FINE,
        );
        self.device_test.keylock_sent = quality;
        let engine = match quality {
            fades_capability::KeylockQuality::Fine => KeylockEngine::Fine,
            fades_capability::KeylockQuality::Light => KeylockEngine::Light,
        };
        if let Ok(audio) = &mut self.engine {
            let controller = audio.controller();
            self.outbox
                .extend((0..SLOTS).filter_map(|deck| controller.keylock_command(deck, engine)));
        }
    }

    pub(crate) fn send_deck_settings(&mut self) {
        self.outbox.extend([
            Command::Sync(SyncCommand::SetAutoMaster(self.settings.auto_master)),
            Command::Sync(SyncCommand::SetOnAirOnly(self.settings.on_air_master)),
            Command::Sync(SyncCommand::SetSampleDecksLead(
                self.settings.sample_decks_master,
            )),
            Command::Sync(SyncCommand::SetOwnTempoStart(self.settings.own_tempo_start)),
        ]);
        let (snap, quantize) = (self.settings.snap, self.settings.quantize);
        let range = if self.settings.keylock_scratch_range {
            KeylockRange::Scratch
        } else {
            KeylockRange::Normal
        };
        self.send_keylock();
        for deck in 0..SLOTS {
            self.outbox
                .push(Command::Deck(deck, DeckCommand::SetSnap(snap)));
            self.outbox
                .push(Command::Deck(deck, DeckCommand::SetQuantize(quantize)));
            self.outbox
                .push(Command::Deck(deck, DeckCommand::SetKeylockRange(range)));
        }
    }
}

fn sample_settings_changed(before: &Settings, now: &Settings) -> bool {
    now.sample_auto_play != before.sample_auto_play
        || now.sample_one_shot_ignores_punch != before.sample_one_shot_ignores_punch
        || now.sample_one_shot_ignores_quantize != before.sample_one_shot_ignores_quantize
}

fn deck_settings_changed(before: &Settings, now: &Settings) -> bool {
    now.snap != before.snap
        || now.quantize != before.quantize
        || now.keylock_scratch_range != before.keylock_scratch_range
        || now.auto_master != before.auto_master
        || now.on_air_master != before.on_air_master
        || now.sample_decks_master != before.sample_decks_master
        || now.own_tempo_start != before.own_tempo_start
}

fn midi_clock_changed(before: &Settings, now: &Settings) -> bool {
    now.midi_clock_send != before.midi_clock_send
        || now.midi_clock_outputs != before.midi_clock_outputs
        || now.midi_clock_offset_ms != before.midi_clock_offset_ms
        || now.midi_clock_offsets != before.midi_clock_offsets
}

fn mixer_settings_changed(before: &Settings, s: &Settings) -> bool {
    s.filter_model != before.filter_model
        || (s.filter_resonance - before.filter_resonance).abs() > f32::EPSILON
        || s.master_mono != before.master_mono
        || s.monitor_mono != before.monitor_mono
        || s.external_mixer != before.external_mixer
        || s.eq_model != before.eq_model
        || s.limiter_model != before.limiter_model
}

const AUDIO_CHECK: std::time::Duration = std::time::Duration::from_secs(2);
/// How often the UI looks for the worker's answer while a call is out.
const AUDIO_POLL: std::time::Duration = std::time::Duration::from_millis(100);
/// The engine's "error" while the worker starts the audio again.
pub(crate) const RESTARTING: &str = "restarting";

/// The most frames "start at own tempo" waits for the decks that play on.
const OWN_TEMPO_FRAMES: u8 = 120;

pub(crate) fn start_engine(config: &fades_engine::Config) -> (Result<Engine, String>, bool) {
    match Engine::start(config) {
        Ok(mut engine) => {
            let (rate, period) = (
                engine.info().sample_rate,
                crate::device_test::period_of(engine.info().buffer_frames),
            );
            let controller = engine.controller();
            crate::audio_bench::maybe_start(
                controller.command_sender(),
                controller.stats_reader(),
                rate,
                period,
            );
            (Ok(engine), false)
        }
        Err(e) => {
            log::error!("audio engine failed to start: {e}");
            let text = crate::audio_trouble::no_start(&e, config.device.as_deref());
            (Err(text), e.device_missing())
        }
    }
}
