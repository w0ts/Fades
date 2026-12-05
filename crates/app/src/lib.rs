//! The Fades application. `main.rs` starts it with [`run`]; an edition that carries an
//! add-on starts it the same way, with the add-on ([`addon`]).

mod activity;
pub mod addon;
mod analysis_queue;
mod app;
mod arrangement;
mod auto_cue;
mod auto_fade;
mod auto_gain;
mod automatic_cues;
mod automation;
mod browser;
mod carry_over;
mod columns;
mod controls;
mod covers;
mod cue_list;
mod cue_look;
mod deck_informer;
mod deck_view;
mod deck_watch;
mod density;
mod device_scan;
mod dialog;
mod dirs;
mod drive_watch;
mod favorites;
mod features;
mod frame_gap;
mod fx_menu;
mod fx_view;
mod grid_edit;
mod grid_fix;
mod guests;
mod history_replay;
mod i18n;
mod icon;
mod jog;
mod key_shift;
mod key_view;
mod keys;
mod kits;
mod layout_plan;
mod layouts;
mod library_check;
mod live_input;
mod live_key;
mod load_resets;
mod matching;
mod measure_queue;
#[cfg(target_os = "macos")]
mod menu;
mod menu_columns;
mod midi_clock;
mod mixer_cards;
mod mixer_layout;
mod mixer_menu;
mod mixer_view;
mod modal;
mod moves;
#[cfg(target_os = "macos")]
mod music_api;
mod music_folders;
mod next_cue;
mod platter;
mod played;
mod prefs;
mod preview;
mod realtime_stems;
mod recorder;
mod repeat;
mod rescan_queue;
mod retag;
mod sample_capture;
mod sample_view;
mod screen;
mod scroll_clock;
mod search_combo;
mod section_cues;
mod select;
mod selection;
mod set_folder;
mod single_instance;
mod slip_roll;
mod smartlist_editor;
mod snapshot;
mod sound_model;
mod star_rating;
mod status;
mod stem_jobs;
mod stems;
mod stop_signal;
mod suggest_panel;
mod support;
mod tag_writer;
mod tap_tempo;
mod tempo_bend;
mod theme;
mod toast;
mod toolkit;
mod track_edit;
mod track_editor;
mod track_end;
mod track_store;
mod undo;
mod watchdog;
mod waveform;
mod wheel;
mod widgets;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, CentralPanel, Panel, Ui};
use fades_engine::{Command, DECKS, Engine, EngineState, FX_UNITS};

use app::{BROWSER_MIN, GAP, History};
use browser::Browser;
use controls::Controls;
use deck_view::DeckView;
use fx_view::FxView;
use jog::Jog;
use mixer_view::MixerView;
use prefs::{Prefs, Settings};

/// The app's encrypted keys file, for an edition's own tools that run while the app does
/// not (an add-on gets the same keys through [`addon::Services`]).
pub use retag::secrets;

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "mp4", "flac", "wav", "aif", "aiff", "ogg",
];

/// Runs the app until its window closes, with `addons` plugged in (none in the plain build).
pub fn run(addons: Vec<Box<dyn addon::Addon>>) -> eframe::Result {
    addon::register(addons);
    let carried = dirs::carry_over_earlier();
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // Before the log opens: a second start must leave the running copy's log alone.
    let lock = if fades_formats::env::var_os("FADES_SNAPSHOT").is_some() {
        None
    } else {
        match single_instance::claim(&browser::library_path(), &files) {
            single_instance::Start::Running => return Ok(()),
            single_instance::Start::First(lock) => Some(lock),
        }
    };
    let previous = support::log::init();
    match (&carried, carried.report()) {
        (carry_over::CarryOver::Failed { .. }, Some(line)) => log::warn!("{line}"),
        (_, Some(line)) => log::info!("{line}"),
        (_, None) => {}
    }
    support::crash::install();
    let crash = support::crash::take_pending(&previous);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Fades")
        .with_inner_size([1500.0, 860.0])
        .with_min_inner_size([1000.0, 600.0]);
    if cfg!(target_os = "macos") {
        // No system title bar: the window buttons sit in the app's own bar.
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    if fades_formats::env::var_os("FADES_SNAPSHOT").is_some() {
        // A snapshot window must not get in the way of whoever works on
        // the machine: no focus, and behind every other window.
        viewport = viewport
            .with_active(false)
            .with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    if let Some(icon) = icon::app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        persistence_path: Some(prefs::ui_state_path()),
        ..Default::default()
    };
    let result = support::crash::tell_fatal(|| {
        eframe::run_native(
            "Fades",
            options,
            Box::new(move |cc| {
                let mut app = App::new();
                app.start_addons();
                app.start_update_check();
                app.stop = stop_signal::StopSignal::listen(cc.egui_ctx.clone());
                app.wakes = lock.map(|lock| lock.watch(cc.egui_ctx.clone()));
                if let Some(pending) = crash {
                    app.offer_crash_report(pending);
                }
                cc.egui_ctx.set_fonts(theme::fonts());
                theme::apply(&cc.egui_ctx);
                theme::set_tooltips(&cc.egui_ctx, app.settings.show_tooltips);
                #[cfg(target_os = "macos")]
                match menu::AppMenu::install(&cc.egui_ctx) {
                    Ok(m) => app.menu = Some(m),
                    Err(e) => toast::error(format!("Cannot install the menu bar: {e}")),
                }
                #[cfg(not(target_os = "macos"))]
                let _ = cc;
                for (deck, path) in files.into_iter().take(DECKS).enumerate() {
                    app.open_file(deck, path);
                }
                Ok(Box::new(app))
            }),
        )
    });
    // Before the log closes, so the log tells whether the update started.
    support::update::install::finish();
    support::log::close();
    support::reset::finish();
    result
}

struct App {
    engine: Result<Engine, String>,
    decks: [DeckView; DECKS],
    /// The Track Editor and its deck (the engine's `EDITOR` slot).
    editor: track_editor::TrackEditor,
    mixer: MixerView,
    clock_bpm: f64,
    tap: tap_tempo::TapTempo,
    beat_taps: [tap_tempo::BeatTapIn; DECKS],
    epoch: Instant,
    outbox: Vec<Command>,
    /// The decks' tempo, key, sync and scratching as the screen sees them,
    /// for the log (`deck_watch`).
    deck_watch: deck_watch::DeckWatch,
    browser: Browser,
    set_import: Option<app::SetImport>,
    fx: FxView,
    controls: Option<Controls>,
    #[cfg(target_os = "macos")]
    menu: Option<menu::AppMenu>,
    settings: Settings,
    last_saved: Option<Settings>,
    prefs: Prefs,
    /// Logs dropouts, slow frames and a UI thread that hangs.
    watchdog: watchdog::Watch,
    bend_base: [Option<f64>; DECKS],
    auto_fade: Option<f32>,
    automation: app::Automation,
    housekeeping: app::Housekeeping,
    auto_gain_sent: [Option<f32>; DECKS],
    external_sent: Option<bool>,
    key_reset_held: [Option<Instant>; DECKS],
    bend_held: [Option<(f64, Instant, f64)>; DECKS],
    slip_rolls: [slip_roll::SlipRoll; DECKS],
    next_screen: Instant,
    jog: [Jog; DECKS],
    platters: [platter::Platter; DECKS],
    link: fades_link::Link,
    link_tempo: f64,
    link_peers: usize,
    link_join: app::LinkJoin,
    pad_pages: [app::PadPages; DECKS],
    pad_fx: [app::PadFxDeck; DECKS],
    loop_capture: Option<app::LoopCopyFor>,
    motor_decks: [bool; DECKS],
    playing: [bool; DECKS],
    watch: [Option<track_store::Watch>; DECKS],
    decks_bottom: f32,
    /// Where the decks' block started last frame (under the FX row).
    decks_top: f32,
    /// The height the decks' block may take and leave the browser its
    /// least, this frame.
    decks_room: f32,
    /// Where the browser started (tests).
    browser_top: f32,
    /// Where the last frame drew each row of decks and its mixer (tests).
    drawn_rows: Vec<app::DrawnRow>,
    /// Last frame: how wide the master section's left column wants to be.
    sync_width: f32,
    play_clock: played::PlayClock,
    browser_maximized: bool,
    /// The decks' own sizes while the maximized browser shows them as Micro.
    sizes_before_browser: Option<[deck_view::DeckSize; fades_engine::DECKS]>,
    /// The saved layout loaded last, as it came on screen.
    loaded_layout: Option<layouts::Loaded>,
    focus: fades_control::focus::Focus,
    browse_mode: app::BrowseMode,
    history: History,
    undo: app::Undo,
    last_frame: Instant,
    status_synced: Instant,
    audio_missing: bool,
    audio_checked: Instant,
    recorder: recorder::Recorder,
    midi_clock: midi_clock::MidiClock,
    persist: bool,
    snapshot: Option<snapshot::Snapshot>,
    stop: stop_signal::StopSignal,
    /// Files handed over by later starts of Fades (none in tests).
    wakes: Option<single_instance::Wakes>,
    quit: app::Quit,
    quit_ask: Option<modal::Ask<()>>,
    reset_ask: Option<modal::Ask<()>>,
    audio_offer: app::AudioOffer,
    crash: Option<support::crash::Pending>,
    crash_ask: Option<modal::Ask<app::CrashAnswer>>,
    update: support::update::Check,
    update_install: app::UpdateInstall,
    dialog: dialog::Then<App>,
    gallery: Option<toolkit::Gallery>,
    full_screen: app::FullScreen,
    /// The master section's width in the app's bar at the last frame, to
    /// centre it.
    master_row_width: f32,
    /// Follows the main output's key for the readout in the app's bar.
    live_key: live_key::Follower,
    /// How wide the app's bar was right of the master section at the last
    /// frame (the update notice and the right side), to know whether the
    /// live key readout fits.
    bar_others_width: f32,
}

impl App {
    fn new() -> Self {
        let first_run = !Settings::exists();
        let mut settings = Settings::load();
        let (engine, audio_missing) = app::start_engine(&settings.audio_config());
        let mut kits = kits::KitLibrary::open(kits::KitLibrary::default_dir());
        let seen = settings
            .factory_kits
            .max(u8::from(settings.factory_kits_installed));
        settings.factory_kits = kits.install_new_factory(seen);
        settings.factory_kits_installed = true;
        let mut browser = Browser::open(settings.music_folders.clone());
        browser.find_programs();
        browser.open_matching();
        if settings.import_folders_at_startup {
            browser.import_music_folders();
        }
        // Guests' stems of an earlier run go; this run's go at quit.
        let guest_stems = dirs::data().join(guests::stems::FOLDER);
        guests::stems::remove(&guest_stems);
        browser.set_guest_stems(Some(guest_stems));
        let mut app = Self::build(settings, engine, kits, browser, true);
        app.audio_missing = audio_missing;
        app.gallery = toolkit::Gallery::from_env();
        if first_run && let Err(e) = app.settings.save() {
            toast::error(format!("Cannot save the settings: {e}"));
        }
        app
    }

    #[cfg(test)]
    fn offline() -> (Self, fades_engine::Renderer) {
        let (engine, renderer) = Engine::offline(44_100);
        let mut app = Self::build(
            Settings::default(),
            Ok(engine),
            kits::KitLibrary::none(),
            Browser::in_memory(),
            false,
        );
        app.controls = Some(Controls::detached());
        // Loads in the wiring tests stay plain; the automation tests pick a mode.
        app.settings.automation.mode = automation::Mode::Off;
        (app, renderer)
    }

    #[allow(clippy::too_many_lines)]
    fn build(
        settings: Settings,
        engine: Result<Engine, String>,
        kits: kits::KitLibrary,
        mut browser: Browser,
        persist: bool,
    ) -> Self {
        let mut mixer = MixerView::new();
        let mut outbox = mixer.initial_commands();
        mixer.set_curve(settings.xfader_curve, &mut outbox);
        mixer.set_mixer_fx_slots(settings.mixer_fx_slots, &mut outbox);
        mixer.set_mixer_fx_fade(settings.mixer_fx_fade(), &mut outbox);
        let sample_rate = engine.as_ref().map_or(44_100, |e| e.info().sample_rate);
        let mut fx = FxView::new(sample_rate, kits);
        fx.selection.clone_from(&settings.fx_selection);
        fx.restore = settings.fx_restore_params;
        fx.snapshots.clone_from(&settings.fx_snapshots);
        fx.kit_choice.clone_from(&settings.fx_pattern_kits);
        for u in 0..FX_UNITS {
            fx.set_routing(u, settings.fx_routing[u], &mut outbox);
            fx.set_mode(u, settings.fx_panel_mode[u], &mut outbox);
        }
        let mut app = Self {
            engine,
            decks: std::array::from_fn(|i| {
                let mut deck = DeckView::new(i);
                deck.set_zoom(settings.wave_zoom_s);
                deck
            }),
            editor: track_editor::TrackEditor::default(),
            outbox,
            deck_watch: deck_watch::DeckWatch::default(),
            set_import: None,
            mixer,
            clock_bpm: fades_engine::DEFAULT_CLOCK_BPM,
            tap: tap_tempo::TapTempo::default(),
            beat_taps: std::array::from_fn(|_| tap_tempo::BeatTapIn::default()),
            epoch: Instant::now(),
            browser: {
                browser.columns.clone_from(&settings.browser_columns);
                browser.favorites.clone_from(&settings.favorites);
                browser.panes.favorites = settings.show_favorites;
                browser.panes.status_bar = settings.show_status_bar;
                browser
                    .set_hidden_nodes(&settings.features.tree_nodes(&settings.hidden_tree_nodes));
                browser.features.clone_from(&settings.features);
                browser.panes.preview_player = settings.show_preview_player;
                browser.row_height = settings.row_height;
                browser.inplace_edit = settings.list_inplace_edit;
                browser.suggestions.matching.settings = settings.matching.clone();
                browser.set_library_xml(settings.library_xml.clone());
                browser.set_music_source(browser::music_source(
                    settings.music_use_xml,
                    settings.music_xml.clone(),
                ));
                browser
            },
            fx,
            controls: None,
            bend_base: [None; DECKS],
            bend_held: [None; DECKS],
            slip_rolls: [slip_roll::SlipRoll::default(); DECKS],
            key_reset_held: [None; DECKS],
            auto_gain_sent: [None; DECKS],
            external_sent: None,
            auto_fade: None,
            automation: app::Automation::default(),
            housekeeping: app::Housekeeping::new(persist),
            next_screen: Instant::now(),
            jog: [Jog::new(settings.jog_turntable); DECKS],
            platters: [platter::Platter::default(); DECKS],
            link: fades_link::Link::new(fades_engine::DEFAULT_CLOCK_BPM),
            link_tempo: 0.0,
            link_peers: 0,
            link_join: app::LinkJoin::Shared,
            pad_pages: [app::PadPages::default(); DECKS],
            pad_fx: Default::default(),
            loop_capture: None,
            motor_decks: [false; DECKS],
            playing: [false; DECKS],
            watch: std::array::from_fn(|_| None),
            decks_bottom: 0.0,
            decks_top: 0.0,
            decks_room: f32::INFINITY,
            browser_top: 0.0,
            drawn_rows: Vec::new(),
            sync_width: 0.0,
            play_clock: played::PlayClock::default(),
            browser_maximized: false,
            sizes_before_browser: None,
            loaded_layout: None,
            focus: fades_control::focus::Focus::default(),
            browse_mode: app::BrowseMode::List,
            history: History::default(),
            undo: app::Undo::default(),
            last_frame: Instant::now(),
            status_synced: Instant::now(),
            audio_missing: false,
            audio_checked: Instant::now(),
            #[cfg(target_os = "macos")]
            menu: None,
            last_saved: Some(settings.clone()),
            recorder: {
                let r = recorder::Recorder::default();
                r.set_gain(settings.recording_gain);
                r
            },
            midi_clock: midi_clock::MidiClock::default(),
            settings,
            prefs: Prefs::new(),
            watchdog: watchdog::Watch::new(persist),
            persist,
            snapshot: snapshot::Snapshot::from_env(),
            stop: stop_signal::StopSignal::default(),
            wakes: None,
            quit: app::Quit::Free,
            quit_ask: None,
            reset_ask: None,
            audio_offer: app::AudioOffer::default(),
            crash: None,
            crash_ask: None,
            update: support::update::Check::none(),
            update_install: app::UpdateInstall::default(),
            gallery: None,
            full_screen: app::FullScreen::default(),
            master_row_width: 0.0,
            live_key: live_key::Follower::default(),
            bar_others_width: 0.0,
            dialog: dialog::Then::new("app"),
        };
        for (deck, &range) in app.decks.iter_mut().zip(&app.settings.deck_tempo_ranges) {
            deck.set_tempo_range(range);
        }
        app.restore_deck_layouts();
        for (pages, &page) in app.pad_pages.iter_mut().zip(&app.settings.beat_jump_pages) {
            pages.beat_jump = page.clamp(1, 9);
        }
        let fx_commands = app.fx.initial_commands();
        app.outbox.extend(fx_commands);
        app.restore_status();
        if app.snapshot.is_some() && snapshot::wants_prefs() {
            app.prefs.toggle();
        }
        if let Some(stats) = snapshot::wants_matches().filter(|_| app.snapshot.is_some()) {
            app.browser.toggle_matching();
            app.browser.suggestions.matching.stats.open = stats;
        }
        app.send_deck_settings();
        app.send_mixer_settings();
        app.apply_midi_clock(true);
        app
    }

    fn flush(&mut self) {
        let Ok(engine) = &mut self.engine else {
            self.outbox.clear();
            return;
        };
        self.deck_watch.note(&self.outbox, Instant::now());
        for command in self.outbox.drain(..) {
            if engine.controller().send(command).is_err() {
                log::warn!("command queue full, command dropped");
            }
        }
    }

    fn engine_state(&mut self) -> EngineState {
        match &mut self.engine {
            Ok(engine) => engine.controller().state(),
            Err(_) => EngineState::default(),
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        addon::quit();
        self.leave_screens();
        self.finish_recording();
        self.close_history();
        self.browser.clear_guest_stems();
        if self.persist {
            self.save_status();
            self.browser.backup();
            // Quitting from the macOS Dock ends the process right after this
            // drop, so `main` never gets to close the log.
            support::log::close();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        // A bug in one frame must not close the app mid-set: the audio plays
        // on and the next frame runs.
        if !support::crash::survive(|| self.frame(ui)) {
            toast::error(i18n::tr(
                "Something went wrong on screen; the audio plays on. See the log.",
            ));
        }
        self.full_screen.sync(ui.ctx(), frame);
    }

    /// Wheel scrolling without smoothing (`wheel`).
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let line = ctx.options(|o| o.input_options.line_scroll_speed);
        raw_input.events = wheel::unsmoothed(std::mem::take(&mut raw_input.events), line);
    }
}

impl App {
    fn browser_preferences(&mut self) {
        self.browser.set_analysis_defaults(
            self.settings.analysis_options().bpm_range,
            self.settings.auto_analyze_import,
        );
        self.browser.set_fill_hotcues(self.settings.fill_hotcues);
        self.browser.set_stem_dirs(crate::stems::StemDirs {
            own: self.settings.stems_dir.clone(),
            theirs: self.settings.foreign_stems_dir.clone(),
            beside_track: self.settings.stems_beside_track,
            cache: Some(crate::realtime_stems::cache_dir()),
        });
    }

    #[allow(clippy::too_many_lines)]
    fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.watchdog_begin();
        self.undo.begin_frame(&ctx);
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.tick(&ctx);
        }
        self.settings.wave_style(&theme::get(&ctx)).set(&ctx);
        waveform::WaveStyle::set_overview_mode(&ctx, self.settings.overview_wave_mode);
        let mut events = Vec::new();
        for deck in 0..DECKS {
            events.extend(self.decks[deck].poll(&mut self.outbox));
            if let Some(path) = self.decks[deck].pending_open.take() {
                self.open_file(deck, path);
            }
            if let Some(track) = self.decks[deck].pending_track.take() {
                self.load_from_library(deck, track);
            }
            if std::mem::take(&mut self.decks[deck].pending_save_loop) {
                self.save_loop_from(sample_view::LoopDrag::Deck(deck));
            }
            for (id, edit) in self.decks[deck].take_cue_edits() {
                self.edit_cue(deck, id, &edit);
            }
        }
        events.extend(self.editor.view.poll(&mut self.outbox));
        self.poll_sample_deck();
        self.handle_deck_events(events);
        self.watchdog_phase(watchdog::Phase::Input);
        self.handle_input(&ctx);
        self.flush();
        let mut loop_copy = None;
        if let Ok(engine) = &mut self.engine {
            engine.controller().collect_garbage();
            loop_copy = engine.controller().take_loop_copy();
        }
        if let Some(copy) = loop_copy {
            self.finish_loop_capture(&copy);
        }
        let state = self.engine_state();
        self.watchdog_audio(&state);
        for line in self.deck_watch.observe(&state, Instant::now()) {
            log::info!("{line}");
        }
        self.watchdog_phase(watchdog::Phase::Controls);
        self.playing = std::array::from_fn(|d| state.decks[d].playing);
        for (deck, playing) in self.decks.iter_mut().zip(self.playing) {
            if !playing {
                deck.clear_notice(deck_informer::Key::DeckLocked);
            }
        }
        let now = std::time::Instant::now();
        for (deck, deck_state) in self.decks.iter_mut().zip(&state.decks) {
            deck.follow_playhead(deck_state, now);
        }
        self.follow_hardware_main();
        self.handle_controls(&ctx, &state);
        self.update_undo(&ctx);
        self.show_pad_modes();
        self.watchdog_phase(watchdog::Phase::Dialogs);
        if self.stop.received() && self.quit != app::Quit::Confirmed {
            // Nobody may be at the screen to answer: close without asking.
            self.quit = app::Quit::Confirmed;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.open_handed_files();
        self.guard_quit(&ctx, &state);
        self.offer_audio(&ctx);
        self.sample_save_dialogs(&ctx);
        self.housekeeping_window(&ctx, &state);
        self.set_import_dialog(&ctx);
        self.poll_recorder();
        self.follow_live_key();
        dialog::set_repaint(&ctx);
        dialog::Then::finish(self, |app| &mut app.dialog);
        self.browser.finish_dialog();
        if let Some(controls) = &mut self.controls {
            controls.finish_dialog();
        }

        self.watchdog_phase(watchdog::Phase::Panels);
        let t = theme::get(&ctx);
        let bar = egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::symmetric(12, 6));
        Panel::top("top")
            .frame(bar)
            .show(ui, |ui| self.top_bar(ui, &state));
        let status_height = Panel::bottom("status")
            .frame(bar.inner_margin(egui::Margin::symmetric(12, 3)))
            .show(ui, |ui| self.status_row(ui))
            .response
            .rect
            .height();
        let room = ui.available_rect_before_wrap();
        let browser_height;
        // The decks' block ends where the plan puts it this frame: a deck
        // that changed moves the browser in the same frame.
        // The two decks of a row share one layout: a click on one shows on
        // both in the same frame.
        self.share_deck_layout();
        self.share_strips();
        if self.decks_top > 0.0 {
            self.prepare_mixer();
            self.decks_room = room.bottom() - self.decks_top - GAP - BROWSER_MIN;
            self.decks_bottom = self.decks_top + self.layout_plan(room.width()).height;
        }
        // The browser always shows.
        self.watchdog_phase(watchdog::Phase::Browser);
        {
            let playing = std::array::from_fn(|d| state.decks[d].playing);
            let browser = if self.decks_hidden() {
                room.height()
            } else {
                (room.bottom() - self.decks_bottom - GAP).max(BROWSER_MIN)
            };
            browser_height = browser;
            let master = self.suggestion_master(&state);
            self.browser
                .set_loaded(self.decks.iter().filter_map(DeckView::track_id).collect());
            let tracks = std::array::from_fn(|d| self.decks.get(d).and_then(DeckView::track_id));
            self.browser.set_decks(
                crate::matching::deck_facts(&state, tracks),
                self.settings.deck_count,
            );
            self.browser.set_sample_decks(std::array::from_fn(|d| {
                self.decks.get(d).is_some_and(|v| v.sample_deck.is_some())
            }));
            let keys = self.key_view(&state);
            for deck in &mut self.decks {
                deck.set_key_notation(keys.notation);
            }
            self.browser.set_key_view(keys);
            self.browser.set_preview_state(&state.preview);
            self.browser_preferences();
            let browser_panel = Panel::bottom("browser")
                .frame(
                    egui::Frame::new()
                        .fill(t.surface)
                        .inner_margin(egui::Margin::symmetric(10, 8)),
                )
                .resizable(false)
                .exact_size(browser)
                .show(ui, |ui| {
                    let actions = self
                        .browser
                        .ui(ui, (self.settings.deck_count, playing), master);
                    self.addon_page(ui);
                    self.track_editor_page(ui, &state);
                    actions
                });
            self.browser_top = browser_panel.response.rect.top();
            self.handle_browser_actions(browser_panel.inner);
        }
        self.watchdog_phase(watchdog::Phase::Centre);
        let maximized = self.decks_hidden();
        CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                if maximized {
                    return;
                }
                let visible = (room.bottom() - browser_height - GAP - ui.cursor().top()).max(80.0);
                let clip = egui::Rect::from_min_size(
                    ui.cursor().min,
                    egui::vec2(ui.available_width(), visible),
                );
                ui.scope(|ui| {
                    ui.set_clip_rect(clip.intersect(ui.clip_rect()));
                    if self.settings.show_fx {
                        self.global_row(ui, &state);
                        app::seam(ui);
                    }
                    self.decks_and_mixer(ui, &state);
                });
            });
        self.watchdog_phase(watchdog::Phase::Background);
        self.background_work(ui.ctx(), &state);
        self.track_played_state(&state);
        self.watchdog_phase(watchdog::Phase::Windows);
        self.preferences(&ctx);
        self.addon_frame(&ctx);
        self.crash_prompt(&ctx);
        self.reset_prompt(&ctx);
        self.update_prompts(&ctx);
        if let Some(gallery) = &mut self.gallery {
            gallery.show(&ctx);
        }
        if let Some(message) = self.browser.take_message() {
            toast::info(message);
        }
        toast::show(&ctx, status_height);
        self.flush();
        self.flush();

        let busy =
            state.decks.iter().any(|d| d.playing) || self.decks.iter().any(DeckView::is_busy);
        if busy {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.watchdog_end(&ctx, busy);
    }
}

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_audio_extensions() {
        assert!(is_audio(Path::new("a/b.FLAC")));
        assert!(!is_audio(Path::new("a/b.txt")));
        assert!(!is_audio(Path::new("noext")));
    }
}
